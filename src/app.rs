//! The island window: Win32 window proc, animated state, frame loop.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc::Receiver;
use std::time::Instant;

use windows::core::{w, Result};
use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::Ime::{ImmAssociateContextEx, HIMC};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW,
    SetTimer, ShowWindow, TranslateMessage, HMENU, HTCLIENT, HTTRANSPARENT, IDC_ARROW,
    MA_NOACTIVATE, MSG, SM_CXSCREEN, SW_SHOWNOACTIVATE, WM_APP, WM_CLOSE, WM_COPYDATA, WM_DESTROY, WM_HOTKEY,
    WM_CAPTURECHANGED, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEHWHEEL, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCHITTEST, WM_ACTIVATE, WM_KEYDOWN, WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP,
    WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};

use crate::hover::{Hover, HoverLevel};
use crate::layout::{
    paused_since, resting_has_media, resting_state, target_size, with_hover, with_ime_hint, with_panel, IslandState, WINDOW_H,
    WINDOW_TALL_H, WINDOW_W,
};
use crate::media::{self, MediaSnapshot, WM_APP_MEDIA};
use crate::lyrics::WM_APP_LYRICS;
use crate::modules::media::{LyricsLink, MediaModule, MediaState};
use crate::modules::claude::ClaudeModule;
use crate::modules::notify::NotifyModule;
use crate::modules::hardware::{HardwareModule, WM_APP_HARDWARE};
use crate::modules::settings::{SettingsModule, SettingsView};
use crate::modules::alarm::{AlarmModule, AlarmState};
use crate::modules::todo::{TodoModule, TodoState};
use crate::modules::{clock::{ClockModule, Cue}, Module, Point};
use crate::render::{rect, Renderer};
use crate::scene::{self, content_fade, Fade, Scene};
use crate::spring::Spring;
use crate::tray::{self, Tray, WM_APP_TRAY};

mod alarm;
mod commands;
mod drag;
mod hotkeys;
mod ime;
mod notify;
mod paging;
mod panel;
mod press;
mod settings;
mod timers;

type Rect = D2D_RECT_F;

const WM_MOUSELEAVE: u32 = 0x02A3;
/// Posted when a DPI/display change arrives while the app is busy (re-entrant).
const WM_APP_RELAYOUT: u32 = WM_APP + 1;
const TIMER_ANIM: usize = 1;
const TIMER_CLOCK: usize = 2;
/// Fullscreen check (1s; cheap).
const TIMER_FULLSCREEN: usize = 3;
const WINDOW_CHECK_MS: u32 = 1000;
/// Repaint while music plays (Compact and Expanded, 100ms) or an alarm rings (50ms).
const TIMER_MEDIA: usize = 4;
/// Capsule only: watch the gap above the pill for the cursor.
const TIMER_GAP: usize = 5;
const GAP_POLL_MS: u32 = 50;
const MAX_DT_S: f32 = 0.05;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    /// Kept apart from `APP` so the (modal) tray menu never borrows the app.
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
}

/// Runs `f` on the app unless it is missing or already borrowed (re-entrant message).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|c| c.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

/// The pill is open for a peek and holds the keyboard (J / L / Esc).
fn peeking() -> bool {
    APP.with(|c| c.try_borrow().ok().is_some_and(|g| g.as_ref().is_some_and(|a| a.peek_until.is_some())))
}

/// A shortcut's chip waits for a new chord (see `hotkeys::on_record_key`).
fn recording() -> bool {
    APP.with(|c| c.try_borrow().ok().is_some_and(|g| g.as_ref().is_some_and(|a| a.recording.is_some())))
}

pub struct App {
    pub w: Spring,
    pub h: Spring,
    pub radius: Spring,
    /// Whole-island opacity (0 when Hidden).
    pub opacity: Spring,
    /// Content opacity; dips to 0 while switching between states' content.
    pub content: Spring,
    /// Page slide offset (DIP), springs to 0 after a page change.
    slide: Spring,
    /// Where the next swapped-in page slides from (0 = no slide).
    slide_from: f32,
    /// Page indicator: animated position and openness (0 dots, 1 chips).
    page_pos: Spring,
    dots_open: Spring,
    /// Where the mouse button went down on an open pill, and how far the
    /// button under it has pressed in (`press.rs`).
    press: Option<Point>,
    press_k: Spring,
    /// The page last picked while Expanded (module index), kept across
    /// collapses (memory only); None = default.
    page: Option<usize>,
    /// The pages as arranged in the settings (module ids, every
    /// `pages::ORDERABLE` once).
    page_order: Vec<&'static str>,
    /// Wheel delta not yet a whole notch.
    wheel_acc: i32,
    /// Mouse position in window DIPs while it is over the window.
    mouse: Option<(f32, f32)>,
    pub hover: Hover,
    pub modules: Vec<Box<dyn Module>>,
    pub state: IslandState,
    /// Media was playing at the last state update.
    was_playing: bool,
    /// When playback last stopped (start of the pause grace period).
    paused_since: Option<u64>,
    media: Rc<RefCell<MediaState>>,
    /// Equalizer cue the clock draws next to the time while music is active.
    cue: Cue,
    /// Todo list, shared with its page (the App adds from the input box).
    todo: Rc<RefCell<TodoState>>,
    /// Alarms, shared with their page (the App adds from the input box).
    alarm: Rc<RefCell<AlarmState>>,
    /// The page the open input box belongs to.
    input_for: Option<alarm::InputFor>,
    /// The window to hand the keyboard back to when an input box opened
    /// from the keyboard (a shortcut, Enter while peeking) closes.
    input_prev_focus: Option<HWND>,
    media_rx: Receiver<Option<MediaSnapshot>>,
    pub lyrics: LyricsLink,
    /// Timer 4 interval as armed.
    media_timer: Option<u32>,
    pub always_minimal: bool,
    pub style: crate::layout::Style,
    /// The settings page's switches, shared with the modules.
    prefs: Rc<Cell<crate::config::Prefs>>,
    /// What the settings panels draw.
    settings_view: Rc<RefCell<SettingsView>>,
    /// The settings panel that is open.
    panel: Option<crate::settings_layout::Scope>,
    /// The window is tall enough for the panel (while open or shrinking).
    tall: bool,
    /// The window that had the keyboard before the panel took it; it gets
    /// it back when the panel closes.
    panel_prev_focus: Option<HWND>,
    /// The panel slider being dragged and its value so far.
    panel_drag: Option<(crate::settings_items::Item, i32)>,
    /// A page-order row held: its index, how far below its top it was
    /// grabbed, and the y it was pressed at.
    order_drag: Option<(usize, f32, f32)>,
    /// Kept from the config file (edited by hand), saved back unchanged.
    weekly_reset: crate::config::WeeklyReset,
    /// Whole-island scale per primary monitor, percent.
    monitor_scales: std::collections::BTreeMap<String, u16>,
    /// Dwell before the pill opens fully (settings window), ms.
    open_delay_ms: u16,
    /// Show the input mode next to the time after a switch.
    show_ime: bool,
    /// Which kinds of Claude notifications are shown.
    notify_kinds: crate::notify::Kinds,
    /// Tells the sampling thread whether to run.
    ime_on: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// The mode just switched to (drawn by the clock) and until when.
    ime_hint: Rc<Cell<Option<crate::ime::Mode>>>,
    ime_until: Option<u64>,
    /// The global shortcuts are on (config `hotkeys`), and the ids Windows
    /// refused (another app holds them).
    hotkeys_on: bool,
    hotkeys_failed: Vec<crate::hotkeys::Action>,
    /// Each shortcut's chord (config `hotkey_keys`).
    hotkey_keys: crate::hotkeys::KeyMap,
    /// The shortcut whose chip waits for a new chord, and until when it
    /// says 「要加 Ctrl、Alt 或 Win」.
    recording: Option<crate::hotkeys::Action>,
    record_hint_until: Option<u64>,
    /// `Ctrl+Alt+I` holds the pill open until then.
    peek_until: Option<u64>,
    /// J / L / ← / → / Esc / Enter are lent while the mouse holds the pill open.
    hover_keys: bool,
    /// The window that had the keyboard before the peek took it.
    peek_prev_focus: Option<HWND>,
    /// The media worker's commands (the player has its own copy).
    media_cmds: std::sync::mpsc::Sender<crate::media::MediaCommand>,
    /// Claude notifications waiting to be seen (memory only), shared with their page.
    notes: Rc<RefCell<crate::notify::Inbox>>,
    /// The open card is being looked at this frame (see `NotifyModule`).
    note_seeable: Rc<Cell<bool>>,
    /// A new note opens the pill by itself for a while.
    note_popup: crate::notify::Popup,
    /// The primary monitor as of the last relayout.
    monitor: crate::monitor::MonitorId,
    /// Scale in effect on it (percent), and the most that fits its width.
    scale_pct: u16,
    max_scale_pct: u16,
    /// Something is fullscreen on the primary monitor: the pill is Hidden.
    fullscreen: bool,
    /// The Compact pill covers a tab, search box or button: the time rests
    /// as the thin line (lyrics stay).
    blocked: bool,
    /// What the covered-check thread should probe.
    probe: crate::occlusion::Request,
    /// The state whose content is currently drawn (lags `state` during a fade).
    content_state: IslandState,
    /// The module whose content is currently drawn (lags the active module
    /// during a fade).
    content_module: Option<usize>,
    compact_w: f32,
    debug_state: Option<IslandState>,
    hwnd: HWND,
    /// Expanded as last told to the modules (`tell_expanded`).
    told_expanded: bool,
    renderer: Option<Renderer>,
    scale: f32,
    origin: (i32, i32),
    last_frame: Option<Instant>,
    animating: bool,
    /// Timer 1 as armed: (interval ms, periodic).
    anim_timer: Option<(u32, bool)>,
    /// Consecutive failed frames (renderer missing or present failed).
    failures: usize,
    /// One-shot delay before the next retry after a failure.
    retry_ms: Option<u32>,
    tracking: bool,
    /// How far below the window's top the island is drawn, px (capsule).
    top_px: i32,
    /// The cursor is in the gap above the capsule (`TIMER_GAP`).
    in_gap: bool,
    /// The module being dragged in (mouse captured); the pill stays open.
    drag: Option<usize>,
    /// When the alarm page's lead chip last changed: no new ring starts
    /// until it has settled (`alarm::ring_may_start`).
    lead_changed_ms: Option<u64>,
}

/// Snap a spring that has come to rest; returns whether it is at rest.
/// `unit` springs (opacities, 0..1) need tighter thresholds than DIP springs.
fn settle(s: &mut Spring, unit: bool) -> bool {
    let done = if unit {
        (s.value - s.target).abs() < 0.002 && s.velocity.abs() < 0.01
    } else {
        s.settled()
    };
    if done {
        s.value = s.target;
        s.velocity = 0.0;
    }
    done
}

fn debug_state() -> Option<IslandState> {
    if !cfg!(debug_assertions) {
        return None;
    }
    match std::env::var("ISLET_DEBUG_STATE").ok()?.as_str() {
        "expanded" => Some(IslandState::Expanded),
        "compact" => Some(IslandState::Compact),
        "minimal" => Some(IslandState::Minimal),
        "hidden" => Some(IslandState::Hidden),
        _ => None,
    }
}

impl App {
    fn new(hwnd: HWND) -> Self {
        let (w, h, r) = target_size(IslandState::Minimal, 0.0);
        let (media_tx, media_rx) = media::spawn(hwnd);
        let probe = crate::occlusion::spawn(hwnd);
        let cfg = crate::config::load();
        crate::i18n::set(crate::i18n::Lang::from_u8(cfg.language));
        // Debug builds: `ISLET_DEBUG_LANG=en` for screenshots (not saved
        // unless a setting changes).
        if cfg!(debug_assertions) && std::env::var("ISLET_DEBUG_LANG").is_ok_and(|v| v == "en") {
            crate::i18n::set(crate::i18n::Lang::En);
        }
        let mut state = MediaState::default();
        state.show_lyrics = cfg.show_lyrics;
        // Debug builds: `ISLET_DEBUG_LYRICS=on|off` for screenshots (not
        // saved unless a setting changes).
        if cfg!(debug_assertions) {
            match std::env::var("ISLET_DEBUG_LYRICS").as_deref() {
                Ok("on") => state.show_lyrics = true,
                Ok("off") => state.show_lyrics = false,
                _ => {}
            }
        }
        state.set_traditional(cfg.lyrics_traditional);
        let media = Rc::new(RefCell::new(state));
        let media_cmds = media_tx.clone();
        let media_module = MediaModule::new(media.clone(), media_tx);
        let cue = Cue::default();
        let ring = crate::modules::claude::UsageRing::default();
        let todo = Rc::new(RefCell::new(TodoState::load()));
        let alarm = Rc::new(RefCell::new(AlarmState::load()));
        let prefs = Rc::new(Cell::new(cfg.prefs(crate::autostart::enabled())));
        let settings_view = Rc::new(RefCell::new(SettingsView::default()));
        let ime_hint = Rc::new(Cell::new(None));
        let notes = Rc::new(RefCell::new(crate::notify::Inbox::default()));
        let note_seeable = Rc::new(Cell::new(false));
        let modules: Vec<Box<dyn Module>> = vec![
            // First: while notes wait, theirs is the first page.
            Box::new(NotifyModule::new(notes.clone(), prefs.clone(), note_seeable.clone())),
            Box::new(ClockModule::new(cue.clone(), ring.clone(), prefs.clone(), ime_hint.clone())),
            // After the clock (same priority): the clock stays the default page.
            Box::new(HardwareModule::new(prefs.clone(), hwnd)),
            Box::new(media_module),
            Box::new(TodoModule::new(todo.clone(), prefs.clone())),
            Box::new(AlarmModule::new(alarm.clone(), prefs.clone())),
            Box::new(ClaudeModule::new(cfg.weekly_reset, ring, prefs.clone())),
            // Last: the settings page is always the last page.
            Box::new(SettingsModule::new(settings_view.clone())),
        ];
        debug_assert!(
            modules.iter().enumerate().all(|(i, m)| modules[..i].iter().all(|o| o.id() != m.id())),
            "module ids must be unique"
        );
        App {
            w: Spring::new(w),
            h: Spring::new(h),
            radius: Spring::new(r),
            opacity: Spring::new(1.0),
            content: Spring::new(1.0),
            slide: Spring::new(0.0),
            slide_from: 0.0,
            page_pos: Spring::new(0.0),
            dots_open: Spring::new(0.0),
            press: None,
            press_k: Spring::new(0.0),
            page: None,
            page_order: crate::pages::normalize_order(&cfg.page_order),
            wheel_acc: 0,
            mouse: None,
            hover: Hover::new(crate::config::clamp_open_delay(cfg.open_delay_ms) as u64),
            modules,
            state: IslandState::Minimal,
            was_playing: false,
            paused_since: None,
            media,
            cue,
            todo,
            alarm,
            input_for: None,
            input_prev_focus: None,
            media_rx,
            lyrics: LyricsLink::new(hwnd, cfg.online_lyrics),
            media_timer: None,
            always_minimal: cfg.always_minimal,
            style: crate::layout::Style::from_u8(cfg.style),
            weekly_reset: cfg.weekly_reset,
            monitor_scales: cfg.monitor_scales.clone(),
            open_delay_ms: crate::config::clamp_open_delay(cfg.open_delay_ms),
            show_ime: cfg.show_ime,
            notify_kinds: cfg.notify_kinds,
            ime_on: crate::ime::spawn(hwnd, cfg.show_ime),
            ime_hint,
            ime_until: None,
            hotkeys_on: cfg.hotkeys,
            hotkeys_failed: Vec::new(),
            hotkey_keys: cfg.hotkey_keys.clone(),
            recording: None,
            record_hint_until: None,
            peek_until: None,
            hover_keys: false,
            peek_prev_focus: None,
            media_cmds,
            notes,
            note_seeable,
            note_popup: crate::notify::Popup::default(),
            monitor: crate::monitor::identify("", 0, 0),
            scale_pct: 100,
            max_scale_pct: crate::config::SCALE_MAX,
            prefs,
            settings_view,
            panel: None,
            tall: false,
            panel_drag: None,
            order_drag: None,
            panel_prev_focus: None,
            fullscreen: false,
            blocked: false,
            probe,
            content_state: IslandState::Minimal,
            content_module: None,
            compact_w: 0.0,
            debug_state: debug_state(),
            hwnd,
            told_expanded: false,
            renderer: None,
            scale: 1.0,
            origin: (0, 0),
            last_frame: None,
            animating: false,
            anim_timer: None,
            failures: 0,
            retry_ms: None,
            tracking: false,
            top_px: 0,
            in_gap: false,
            drag: None,
            lead_changed_ms: None,
        }
    }

    fn now_ms(&self) -> u64 {
        crate::timeline::mono_ms()
    }

    /// (Re)create the renderer at the primary monitor's DPI times the
    /// user's scale for that monitor, and re-centre on it.
    /// The window always lives on the primary monitor, so its DPI is the
    /// primary's, not whatever `GetDpiForWindow` reported before a move.
    fn relayout(&mut self) -> Result<()> {
        let mut dpi = 96u32;
        unsafe {
            let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut dpi_y = 0u32;
            if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y).is_err() {
                dpi = 96;
            }
        }
        let dpi_scale = dpi.max(96) as f32 / 96.0;
        let screen_w = unsafe { GetSystemMetrics(SM_CXSCREEN) };
        // The user's scale for this monitor, as far as the screen fits it.
        self.monitor = crate::monitor::primary();
        let saved = crate::config::saved_scale(&self.monitor_scales, &self.monitor.key);
        self.max_scale_pct = crate::config::max_scale_pct(dpi_scale, screen_w, WINDOW_W);
        self.scale_pct = crate::config::effective_scale_pct(saved, self.max_scale_pct);
        self.scale = dpi_scale * self.scale_pct as f32 / 100.0;
        let w_px = (WINDOW_W * self.scale).ceil() as u32;
        // The capsule floats lower: room for its gap below the shape.
        let window_h = (if self.tall { WINDOW_TALL_H } else { WINDOW_H }) + crate::layout::capsule_top(self.style, f32::MAX);
        let h_px = (window_h * self.scale).ceil() as u32;
        self.renderer = None; // release the old DIB first
        self.origin = ((screen_w - w_px as i32) / 2, 0);
        self.renderer = Some(Renderer::new(w_px, h_px, self.scale)?);
        unsafe {
            if self.style == crate::layout::Style::Capsule {
                SetTimer(self.hwnd, TIMER_GAP, GAP_POLL_MS, None);
            } else {
                let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(self.hwnd, TIMER_GAP);
                if std::mem::take(&mut self.in_gap) {
                    self.on_mouse(false);
                }
            }
        }
        Ok(())
    }

    /// Current pill rectangle in window DIPs.
    fn pill(&self) -> Rect {
        let (w, h) = (self.w.value.max(0.0), self.h.value.max(0.0));
        rect((WINDOW_W - w) / 2.0, 0.0, w, h)
    }

    /// Where the Compact pill is (or would be) on screen, in px.
    fn compact_screen_rect(&self) -> crate::occlusion::Px {
        let (w, h, _) = target_size(IslandState::Compact, self.compact_w);
        let left = ((WINDOW_W - w) / 2.0 * self.scale).floor() as i32;
        let top = self.origin.1 + (crate::layout::capsule_top(self.style, h) * self.scale).round() as i32;
        crate::occlusion::Px {
            l: self.origin.0 + left,
            t: top,
            r: self.origin.0 + left + (w * self.scale).ceil() as i32,
            b: top + (h * self.scale).ceil() as i32,
        }
    }

    /// The island's top-left on screen, px: the window's, plus the
    /// capsule's offset.
    pub(super) fn island_origin(&self) -> (i32, i32) {
        (self.origin.0, self.origin.1 + self.top_px)
    }

    /// A client-area point (px) in island DIPs.
    pub(super) fn client_point(&self, x: i32, y: i32) -> Point {
        Point { x: x as f32 / self.scale, y: (y - self.top_px) as f32 / self.scale }
    }

    /// `TIMER_GAP`: the cursor in the clear gap above the capsule counts as
    /// on the island. Over the island itself mouse messages take over.
    fn on_gap_timer(&mut self) {
        if self.tracking {
            return;
        }
        let now = self.cursor_in_gap();
        if let Some(inside) = crate::layout::gap_hover(now, self.in_gap) {
            self.in_gap = now;
            self.on_mouse(inside);
        }
    }

    /// The cursor is in the clear gap above the (shown) capsule.
    pub(super) fn cursor_in_gap(&self) -> bool {
        if self.state == IslandState::Hidden || self.top_px == 0 {
            return false;
        }
        let (sx, sy) = cursor_pos();
        let (ox, oy) = self.island_origin();
        let (x, y) = ((sx - ox) as f32 / self.scale, (sy - oy) as f32 / self.scale);
        crate::layout::in_gap(x, y, self.pill(), self.top_px as f32 / self.scale)
    }

    fn contains(&self, x: f32, y: f32) -> bool {
        let p = self.pill();
        x >= p.left && x < p.right && y >= p.top && y < p.bottom
    }

    fn desired_state(&mut self, now_ms: u64) -> IslandState {
        // Always resolve hover deadlines, even when a debug state overrides
        // the result, or a pending deadline would keep re-arming timer 1.
        let mut level = self.hover.level(now_ms);
        if self.ime_until.is_some_and(|t| now_ms >= t) {
            self.ime_until = None;
            self.ime_hint.set(None);
        }
        let typing = self.typing();
        if typing && self.fullscreen {
            crate::todo_input::cancel();
        }
        // The input box, a drag, a ringing alarm or the hint for unreadable
        // alarm input holds the pill open.
        let ringing = self.alarm_ringing();
        let inputting = typing || self.drag.is_some() || ringing || self.alarm_hint_shown();
        if inputting {
            level = HoverLevel::Open;
        }
        // `Ctrl+Alt+I`: a look for a few seconds (not over fullscreen).
        if self.peek_until.is_some_and(|t| now_ms >= t || self.fullscreen) {
            self.end_peek(true);
        }
        if self.peek_until.is_some() {
            level = HoverLevel::Open;
        }
        self.expire_record_hint(now_ms);
        // A new Claude note opens the pill for a while (not over
        // fullscreen, a ringing alarm, the settings or the input box).
        let may_pop = !self.fullscreen && !ringing && self.panel.is_none() && !typing;
        let has_notes = self.notes_pending();
        let was_popped = self.note_popup.deadline().is_some();
        if self.note_popup.update(now_ms, may_pop, has_notes) {
            level = HoverLevel::Open;
            if !was_popped {
                self.note_popup.park(cursor_pos());
            }
        }
        let (session, playing) = {
            let m = self.media.borrow();
            (m.has_session(), m.playing())
        };
        self.paused_since = paused_since(self.was_playing, playing, session, self.paused_since, now_ms);
        self.was_playing = playing;
        // Music counts while playing and for a short grace after a pause:
        // lyrics may rest in the pill and the clock shows its equalizer.
        let music_active = resting_has_media(playing, self.paused_since, now_ms);
        let lyrics = {
            let mut m = self.media.borrow_mut();
            m.music_active = music_active;
            self.cue.set(m.cue());
            m.lyrics_at_rest()
        };
        // Probe what the pill covers only while it rests (never with the
        // mouse on it: the probe makes the island click-through briefly).
        let probing =
            !self.fullscreen && !self.always_minimal && !lyrics && !inputting && self.panel.is_none() && self.hover.idle()
                && self.peek_until.is_none();
        self.probe.set(probing.then(|| self.compact_screen_rect()));
        // At rest: Compact (lyrics, or the time unless it covers something
        // you click). The mouse raises it: a short dwell shows Compact,
        // staying opens the player or the big clock. A ringing alarm opens
        // it even over a fullscreen app, which otherwise hides it.
        let wanted = self
            .debug_state
            .unwrap_or_else(|| {
                let rest = with_hover(resting_state(lyrics, self.blocked, self.always_minimal), level);
                // Right after an input method switch: at least the time pill.
                // Waiting notes too: they rest in the Compact pill.
                let rest = with_ime_hint(self.ime_hint.get().is_some() || self.notes_pending(), rest);
                // The settings panel stays open until it is closed.
                with_panel(self.panel.is_some(), rest)
            });
        crate::alarm::ring_state(ringing, self.fullscreen, wanted)
    }

    /// Advance the content cross-fade: fade the old content (state and
    /// module) out, then switch and fade the new one in.
    fn update_content_fade(&mut self, active: Option<usize>) {
        let shown = (self.content_state, self.content_module);
        match content_fade((self.state, active), shown, self.content.value) {
            Fade::Hold => self.content.target = 1.0,
            Fade::FadeOut => self.content.target = 0.0,
            Fade::Swap => {
                self.content_state = self.state;
                self.content_module = active;
                self.content.value = 0.0;
                self.content.velocity = 0.0;
                self.content.target = 1.0;
                // A page change slides the new page in from its side.
                self.slide.value = self.slide_from;
                self.slide.velocity = 0.0;
                self.slide.target = 0.0;
                self.slide_from = 0.0;
            }
        }
    }

    /// Step the animation and draw one frame.
    fn frame(&mut self) {
        let now = Instant::now();
        let now_ms = self.now_ms();
        let dt = self
            .last_frame
            .map(|t| (now - t).as_secs_f32().min(MAX_DT_S))
            .unwrap_or(0.0);

        self.state = self.desired_state(now_ms);
        self.check_tall();
        self.check_drag();
        self.check_recording();
        self.sync_hover_keys();
        self.tell_expanded(now);
        let active = self.owner(self.state);
        let page_list = self.page_list();
        self.update_pages();
        self.update_content_fade(active);
        // Notes on the card count as seen only while it is really open and
        // looked at: not while closing, fading out, or held open otherwise.
        self.note_seeable.set(
            self.state == IslandState::Expanded
                && self.content_state == IslandState::Expanded
                && self.hover.settled_open(),
        );

        if self.renderer.is_none() {
            let _ = self.relayout();
        }
        let Some(renderer) = self.renderer.as_mut() else {
            self.on_render_failure(false);
            self.schedule(now_ms);
            return;
        };
        let mut ctx = renderer.begin();

        // Compact width (cached per track by the module): from the module
        // heading into Compact, else from the one still fading out of it.
        let width_from = if self.state == IslandState::Compact {
            active
        } else if self.content_state == IslandState::Compact {
            self.content_module
        } else {
            None
        };
        if let Some(i) = width_from {
            self.compact_w = self.modules[i].compact_width(&mut ctx);
        }
        let panel_size = crate::settings_layout::size();
        let (tw, th, tr) = match self.state {
            IslandState::Panel => (panel_size.0, panel_size.1, target_size(IslandState::Panel, 0.0).2),
            IslandState::Expanded => {
                let (w, h, r) = target_size(IslandState::Expanded, 0.0);
                (active.map_or(w, |i| self.modules[i].expanded_width()), h, r)
            }
            st => {
                // The resting pill grows a little under the mouse.
                let (w, h, r) = target_size(st, self.compact_w);
                let hovered = st == IslandState::Compact && (self.mouse.is_some() || self.in_gap);
                let (w, h) = crate::layout::hover_grow(w, h, hovered);
                (w, h, r)
            }
        };
        self.w.target = tw;
        self.h.target = th;
        self.radius.target = tr;
        self.opacity.target = if self.state == IslandState::Hidden { 0.0 } else { 1.0 };

        let mut settled = true;
        for (s, unit) in [
            (&mut self.w, false),
            (&mut self.h, false),
            (&mut self.radius, false),
            (&mut self.opacity, true),
            (&mut self.content, true),
            (&mut self.slide, false),
            (&mut self.page_pos, true),
            (&mut self.dots_open, true),
            (&mut self.press_k, true),
        ] {
            s.step(dt);
            settled &= settle(s, unit);
        }
        // Forget the press once it has sprung back out.
        if self.press_k.target == 0.0 && settle(&mut self.press_k, true) {
            self.press = None;
        }
        // A pending content swap also needs frames even if the springs rest.
        settled &= self.content_state == self.state && self.content_module == active;
        self.top_px = (crate::layout::capsule_top(self.style, self.h.value.max(0.0)) * self.scale).round() as i32;

        let scene = Scene {
            w: self.w.value.max(0.0),
            h: self.h.value.max(0.0),
            radius: self.radius.value.max(0.0),
            opacity: self.opacity.value.clamp(0.0, 1.0),
            content: self.content.value.clamp(0.0, 1.0),
            content_state: self.content_state,
            compact_w: self.compact_w,
            expanded_w: self.content_module.map_or(target_size(IslandState::Expanded, 0.0).0, |i| self.modules[i].expanded_width()),
            slide: self.slide.value,
            panel: panel_size,
            style: self.style,
        };
        let module = self.content_module.map(|i| &*self.modules[i]);
        let indicator = scene::Indicator {
            pages: page_list.into_iter().map(|i| &*self.modules[i]).collect(),
            all: self.modules.iter().map(|m| &**m).collect(),
            pos: self.page_pos.value,
            open: self.dots_open.value.clamp(0.0, 1.0),
        };
        ctx.set_offset_y(self.top_px as f32 / self.scale);
        ctx.set_press(self.press.map(|p| (p.x, p.y)), self.press_k.value);
        scene::draw(&mut ctx, &scene, module, Some(&indicator));
        drop(ctx);

        match renderer.present(self.hwnd, self.origin.0, self.origin.1) {
            Ok(()) => {
                self.failures = 0;
                self.retry_ms = None;
                self.animating = !settled;
            }
            Err(e) => self.on_render_failure(e.code() == D2DERR_RECREATE_TARGET),
        }
        self.last_frame = if self.animating { Some(now) } else { None };
        self.schedule(now_ms);
        self.schedule_media();
    }

    /// Apply the newest snapshot from the worker (older ones are superseded).
    fn on_media(&mut self) {
        let Some(snap) = self.media_rx.try_iter().last() else { return };
        let mut st = self.media.borrow_mut();
        if let Some(key) = st.apply(snap) {
            self.lyrics.request(key);
        }
        drop(st);
        self.frame();
    }

    fn on_lyrics(&mut self) {
        if self.lyrics.receive(&mut self.media.borrow_mut()) {
            self.frame();
        }
    }

    fn on_mouse(&mut self, inside: bool) {
        // The card popped up under a cursor that has not moved: the mouse
        // was just there, so it neither keeps the card open nor reads it.
        let inside = inside && !self.note_popup.parked(cursor_pos());
        let now_ms = self.now_ms();
        let before = self.hover.level(now_ms);
        self.hover.mouse(inside, now_ms);
        if self.hover.level(now_ms) != before {
            self.frame();
        } else {
            // Leaving: the lent keys go back now, not when the pill closes.
            self.sync_hover_keys();
            self.schedule(now_ms);
        }
    }

    fn on_mouse_move(&mut self, lp: LPARAM) {
        if !self.tracking {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            self.tracking = unsafe { TrackMouseEvent(&mut tme) }.is_ok();
        }
        let (x, y) = lparam_xy(lp);
        let Point { x: dx, y: dy } = self.client_point(x, y);
        self.in_gap = false;
        let inside = self.contains(dx, dy);
        let was_near = self.dots_open.target;
        let arrived = self.mouse.is_none();
        self.mouse = Some((dx, dy));
        if arrived && self.state == IslandState::Compact {
            self.frame();
        }
        if self.on_drag_move(lp) || self.panel_drag_to(dx) || self.order_drag_to(dy) {
            return;
        }
        if self.state == IslandState::Expanded {
            self.update_pages();
            if self.dots_open.target != was_near {
                self.frame();
            }
        }
        self.on_mouse(inside);
    }

    fn on_mouse_leave(&mut self) {
        self.mouse = None;
        if self.state == IslandState::Compact {
            self.frame();
        }
        self.tracking = false;
        // Off the pill into the gap above it: still on the island, and the
        // dwell towards opening carries on.
        self.in_gap = self.cursor_in_gap();
        if self.in_gap {
            return;
        }
        self.on_mouse(false);
    }

    fn hit_test(&self, lp: LPARAM) -> LRESULT {
        if self.state == IslandState::Hidden {
            return LRESULT(HTTRANSPARENT as isize);
        }
        let (sx, sy) = lparam_xy(lp);
        let (ox, oy) = self.island_origin();
        let x = (sx - ox) as f32 / self.scale;
        let y = (sy - oy) as f32 / self.scale;
        if self.contains(x, y) {
            LRESULT(HTCLIENT as isize)
        } else {
            LRESULT(HTTRANSPARENT as isize)
        }
    }

    fn on_click(&mut self, lp: LPARAM) {
        let (x, y) = lparam_xy(lp);
        let p = self.client_point(x, y);
        if self.state == IslandState::Panel {
            self.panel_click(p);
            return;
        }
        if self.state != IslandState::Expanded {
            return;
        }
        // A click anywhere on the ringing pill, the indicator included,
        // dismisses the alarm (not in its first moment: that click began
        // before it rang).
        if self.alarm_ringing() {
            self.click_ringing();
            return;
        }
        if self.click_indicator(p.x, p.y) || self.click_gear_card() {
            return;
        }
        if let Some(i) = self.owner(IslandState::Expanded) {
            let lyrics_before = self.media.borrow().show_lyrics;
            let lead_before = self.prefs.get().alarm_lead;
            if self.modules[i].on_click(p) {
                self.after_notify_click(i);
                if self.prefs.get().alarm_lead != lead_before {
                    self.lead_changed_ms = Some(self.now_ms());
                }
                if self.media.borrow().show_lyrics != lyrics_before {
                    self.save_config();
                }
                let todo_input = std::mem::take(&mut self.todo.borrow_mut().want_input);
                if todo_input {
                    self.open_input(alarm::InputFor::Todo);
                }
                let (alarm_input, options) = {
                    let mut a = self.alarm.borrow_mut();
                    (std::mem::take(&mut a.want_input), std::mem::take(&mut a.options_changed))
                };
                if alarm_input {
                    self.open_input(alarm::InputFor::Alarm);
                }
                if options {
                    self.save_config();
                }
                // Keep the panels in step.
                self.refresh_view();
                self.frame();
            }
        }
    }

    /// Tell the modules as soon as the pill opens or closes (not only on
    /// the next once-a-second tick), so the hardware page starts sampling
    /// right away.
    fn tell_expanded(&mut self, now: Instant) {
        let expanded = self.state == IslandState::Expanded;
        if expanded && !self.told_expanded {
            // Values read from Windows (the taskbar) may have changed.
            self.refresh_view();
        }
        if expanded != self.told_expanded {
            self.told_expanded = expanded;
            self.notify_open_changed(expanded);
            for m in &mut self.modules {
                m.set_expanded(expanded);
                m.tick(now);
            }
        }
    }

    fn on_clock_timer(&mut self) {
        self.check_alarms();
        let hint_before = self.alarm_hint_shown();
        let now = Instant::now();
        let mut dirty = false;
        let expanded = self.state == IslandState::Expanded;
        for m in &mut self.modules {
            m.set_expanded(expanded);
            dirty |= m.tick(now);
        }
        // The hint for unreadable alarm input held the pill open; let go.
        if hint_before && !self.alarm_hint_shown() {
            self.release_hold();
            dirty = true;
        }
        // Fully faded out (Hidden): nothing visible to redraw.
        let invisible = self.state == IslandState::Hidden && self.opacity.value == 0.0;
        if dirty && !self.animating && !invisible {
            self.frame();
        }
    }
}

fn lparam_xy(lp: LPARAM) -> (i32, i32) {
    ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32)
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let handled = match msg {
        WM_NCHITTEST => with_app(|a| a.hit_test(lp)),
        WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
        WM_MOUSEMOVE => with_app(|a| a.on_mouse_move(lp)).map(|_| LRESULT(0)),
        WM_MOUSELEAVE => with_app(|a| a.on_mouse_leave()).map(|_| LRESULT(0)),
        WM_LBUTTONDOWN => with_app(|a| {
            let (x, y) = lparam_xy(lp);
            let p = a.client_point(x, y);
            a.start_press(p);
            if !a.panel_press(p) {
                a.on_press(lp);
            }
        })
        .map(|_| LRESULT(0)),
        WM_LBUTTONUP => with_app(|a| {
            let (x, y) = lparam_xy(lp);
            let Point { x, y } = a.client_point(x, y);
            a.end_press();
            if !a.end_order_drag(Some(y)) && !a.end_panel_drag(Some(x)) && !a.on_drag_release(lp) {
                a.on_click(lp);
            }
        })
        .map(|_| LRESULT(0)),
        // The panel has the keyboard while open: Esc closes it, and so does
        // losing it (a click somewhere else), unless our own dialog took it.
        // A shortcut's chip waits for a new chord: every key goes to it
        // (Alt combinations too, so no system menu and no Alt+F4).
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_SYSKEYUP | WM_SYSCHAR if recording() => {
            if msg != WM_SYSKEYUP && msg != WM_SYSCHAR {
                let _ = with_app(|a| a.on_record_key(wp.0 as u16));
            }
            Some(LRESULT(0))
        }
        WM_KEYDOWN if peeking() => with_app(|a| a.on_peek_key(wp.0 as u16)).map(|_| LRESULT(0)),
        WM_KEYDOWN if wp.0 == VK_ESCAPE.0 as usize => with_app(|a| a.close_panel()).map(|_| LRESULT(0)),
        WM_ACTIVATE if wp.0 & 0xFFFF == 0 && !panel::in_dialog() => {
            let _ = with_app(|a| {
                a.close_panel();
                // A click elsewhere ends a peek too (the keyboard is there now).
                if a.peek_until.is_some() {
                    a.end_peek(false);
                    a.frame();
                }
            });
            None
        }
        WM_CAPTURECHANGED => with_app(|a| {
            let owner = HWND(lp.0 as *mut _);
            if owner != a.hwnd {
                a.end_panel_drag(None);
                a.end_order_drag(None);
            }
            a.on_capture_changed(owner)
        })
        .map(|_| LRESULT(0)),
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            with_app(|a| a.on_wheel(delta, msg == WM_MOUSEHWHEEL)).map(|_| LRESULT(0))
        }
        WM_APP_MEDIA | WM_APP_LYRICS => {
            let done = with_app(|a| if msg == WM_APP_MEDIA { a.on_media() } else { a.on_lyrics() });
            if done.is_none() {
                // Arrived while the app is borrowed: don't strand the result.
                unsafe {
                    let _ = PostMessageW(hwnd, msg, WPARAM(0), LPARAM(0));
                }
            }
            Some(LRESULT(0))
        }
        // A new hardware sample: tick and redraw now (dropped if the app
        // is busy; the next clock tick picks it up).
        WM_APP_HARDWARE => with_app(|a| a.on_clock_timer()).map(|_| LRESULT(0)),
        crate::occlusion::WM_APP_COVERED => {
            let covered = wp.0 != 0;
            let done = with_app(|a| {
                if a.blocked != covered {
                    a.blocked = covered;
                    a.frame();
                }
            });
            if done.is_none() {
                unsafe {
                    let _ = PostMessageW(hwnd, msg, wp, lp);
                }
            }
            Some(LRESULT(0))
        }
        crate::todo_input::WM_APP_TODO_DONE => {
            if with_app(|a| a.on_input_done()).is_none() {
                unsafe {
                    let _ = PostMessageW(hwnd, msg, wp, lp);
                }
            }
            Some(LRESULT(0))
        }
        WM_APP_TRAY => {
            commands::on_tray(hwnd, wp, lp);
            Some(LRESULT(0))
        }
        WM_COPYDATA => {
            // A Claude Code hook's note from `islet.exe --notify`.
            match notify::note_from_copydata(lp) {
                Some(n) => with_app(|a| a.on_note(n)).map(|_| LRESULT(1)),
                None => None,
            }
        }
        crate::ime::WM_APP_IME => {
            let mode = crate::ime::MODES.get(wp.0).copied();
            with_app(|a| mode.map(|m| a.on_ime(m))).map(|_| LRESULT(0))
        }
        crate::settings_items::WM_APP_SETTING => {
            settings::on_setting(hwnd, wp, lp);
            Some(LRESULT(0))
        }
        // RegisterWindowMessageW returns 0 on failure; never match that.
        m if m != 0 && m == tray::taskbar_created_msg() => {
            // Explorer restarted: the icon is gone, add it again.
            TRAY.with(|t| t.borrow().as_ref().map(|t| t.add()));
            Some(LRESULT(0))
        }
        WM_TIMER => with_app(|a| match wp.0 {
            TIMER_ANIM => a.on_anim_timer(),
            TIMER_CLOCK => a.on_clock_timer(),
            TIMER_FULLSCREEN => a.on_fullscreen_timer(),
            TIMER_GAP => a.on_gap_timer(),
            // While animating, timer 1 is already drawing every frame.
            TIMER_MEDIA if !a.animating => a.frame(),
            _ => {}
        })
        .map(|_| LRESULT(0)),
        WM_DPICHANGED | WM_DISPLAYCHANGE | WM_APP_RELAYOUT => {
            let done = with_app(|a| {
                let _ = a.relayout();
                a.frame();
                // Another monitor may be primary now: its scale and name.
                a.refresh_view();
            });
            if done.is_none() {
                // Arrived re-entrantly (e.g. sent from inside UpdateLayeredWindow
                // while the app is borrowed): don't drop it, redo it shortly.
                unsafe {
                    let _ = PostMessageW(hwnd, WM_APP_RELAYOUT, WPARAM(0), LPARAM(0));
                }
            }
            Some(LRESULT(0))
        }
        WM_CLOSE => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            Some(LRESULT(0))
        }
        WM_HOTKEY => with_app(|a| a.on_hotkey(wp.0 as i32)).map(|_| LRESULT(0)),
        WM_DESTROY => {
            hotkeys::unregister_all(hwnd);
            TRAY.with(|t| t.borrow().as_ref().map(|t| t.remove()));
            unsafe { PostQuitMessage(0) };
            Some(LRESULT(0))
        }
        _ => None,
    };
    handled.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wp, lp) })
}

pub fn run() -> Result<()> {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = w!("islet.island");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(windows::core::Error::from_win32());
        }
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!("islet"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        )?;

        // No input method on the island itself: keys while it holds the
        // keyboard (peek, recording a shortcut) are the keys on the keyboard,
        // not Zhuyin's. The input box is its own window and keeps it.
        let _ = ImmAssociateContextEx(hwnd, HIMC::default(), 0);
        let mut app = App::new(hwnd);
        // No renderer at startup: fail loudly rather than run invisibly.
        let tray = app.relayout().and_then(|_| Tray::new(hwnd));
        let tray = match tray {
            Ok(t) => t,
            Err(e) => {
                drop(app);
                let _ = DestroyWindow(hwnd);
                return Err(e);
            }
        };
        TRAY.with(|t| *t.borrow_mut() = Some(tray));
        APP.with(|c| *c.borrow_mut() = Some(app));
        with_app(|a| {
            a.fullscreen = crate::fullscreen::query();
            a.debug_alarm();
            a.debug_ime();
            a.debug_notify();
            a.frame();
            a.check_alarms();
            a.set_hotkeys(a.hotkeys_on);
            if let Some(scope) = panel::debug_panel() {
                a.open_panel(scope, false);
                // `ISLET_DEBUG_SCROLL=end`: scrolled to the bottom, for screenshots.
                // `ISLET_DEBUG_RECORD=<action>` (`next`, `todo`...): that chip waits.
                if let Ok(k) = std::env::var("ISLET_DEBUG_RECORD") {
                    if let Some(act) = crate::hotkeys::ACTIONS.into_iter().find(|x| x.key() == k) {
                        a.start_recording(act);
                    }
                }
                if std::env::var("ISLET_DEBUG_SCROLL").is_ok_and(|v| v == "end") {
                    a.settings_view.borrow_mut().scroll = crate::settings_layout::max_scroll(scope);
                    a.frame();
                }
            }
            if crate::todo_input::debug_open() {
                a.open_input(alarm::InputFor::Todo);
                a.frame();
            }
        });
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(hwnd, TIMER_CLOCK, 1000, None);
        SetTimer(hwnd, TIMER_FULLSCREEN, WINDOW_CHECK_MS, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            if crate::todo_input::pre_translate(&msg) {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        crate::todo_input::cleanup();
        APP.with(|c| c.borrow_mut().take());
        TRAY.with(|t| t.borrow_mut().take());
    }
    Ok(())
}

/// The cursor in screen pixels.
fn cursor_pos() -> (i32, i32) {
    let mut p = POINT::default();
    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p) };
    (p.x, p.y)
}
