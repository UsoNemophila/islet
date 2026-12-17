//! The settings panel: a click on the gear card (or the tray's 「設定…」,
//! or the settings shortcut) grows the island into it, on 一般; the list on its left picks
//! the section shown. It stays open whatever the mouse does; 「×」, Esc or
//! a click anywhere else closes it. The island takes the keyboard while a panel is
//! open (for Esc), and losing it means a click went elsewhere.
//!
//! The window grows taller only while a panel is open or shrinking back,
//! so the usual pill keeps its small layered window.

use std::cell::Cell;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, PostMessageW, SetForegroundWindow,
};

use super::App;
use crate::hover::Hover;
use crate::layout::{target_size, IslandState};
use crate::modules::Point;
use crate::settings_items::{encode, Item, Kind, Values, WM_APP_SETTING};
use crate::settings_layout::{self as lay, Hit, Scope};

thread_local! {
    /// A dialog of ours (online lyrics consent) has the keyboard: losing
    /// it to that dialog does not close the panel.
    static DIALOG: Cell<bool> = const { Cell::new(false) };
}

/// Run `f` (a modal dialog) without closing the panel when it takes focus.
/// Take the keyboard for the island; returns the window that had it.
/// Windows lets only the app that got the last input come to the front: a
/// hotkey or the tray counts, the wheel does not. Then, joining the input
/// of the window in front for a moment lets it through (no keys or clicks
/// are sent).
pub(super) fn take_foreground(hwnd: HWND) -> Option<HWND> {
    unsafe {
        let prev = GetForegroundWindow();
        let _ = SetForegroundWindow(hwnd);
        if GetForegroundWindow() != hwnd && !prev.is_invalid() {
            let theirs = GetWindowThreadProcessId(prev, None);
            let ours = GetCurrentThreadId();
            if theirs != 0 && theirs != ours && AttachThreadInput(ours, theirs, true).as_bool() {
                let _ = SetForegroundWindow(hwnd);
                let _ = AttachThreadInput(ours, theirs, false);
            }
        }
        (prev != hwnd && !prev.is_invalid()).then_some(prev)
    }
}

pub(super) fn with_dialog<R>(f: impl FnOnce() -> R) -> R {
    DIALOG.set(true);
    let r = f();
    DIALOG.set(false);
    r
}

pub(super) fn in_dialog() -> bool {
    DIALOG.get()
}

/// `ISLET_DEBUG_SETTINGS` values: `open` shows 一般, `open:<section>` (as
/// listed, lower case: `open:music`, `open:todolist`, …) that section.
fn parse_debug(v: &str) -> Option<Scope> {
    if v == "open" {
        return Some(Scope::General);
    }
    Some(match v.strip_prefix("open:")? {
        "general" => Scope::General,
        "order" => Scope::Order,
        "hotkeys" => Scope::Hotkeys,
        "music" => Scope::Music,
        "todolist" => Scope::Todo,
        "claude" => Scope::Claude,
        "hardware" => Scope::Hardware,
        "alarm" => Scope::Alarm,
        _ => return None,
    })
}

/// Debug builds only: open a panel at start without taking focus, for
/// screenshots without mouse or keyboard input.
pub(super) fn debug_panel() -> Option<Scope> {
    if !cfg!(debug_assertions) {
        return None;
    }
    parse_debug(&std::env::var("ISLET_DEBUG_SETTINGS").ok()?)
}

/// A slider being dragged shows the dragged value, not the saved one.
fn set_slider(v: &mut Values, item: Item, value: i32) {
    match item {
        Item::Scale => v.scale_pct = value as u16,
        Item::OpenDelay => v.cfg.open_delay_ms = value as u16,
        _ => {}
    }
}

/// How far one wheel notch scrolls the panel's content (DIP).
const SCROLL_PER_NOTCH: f32 = 40.0;
/// How far a press on a page-order row must move before it drags.
const DRAG_SLOP: f32 = 3.0;

/// The panel scrolled by a wheel `delta` (positive = up, toward the top).
pub(super) fn scrolled(scope: Scope, scroll: f32, delta: i32) -> f32 {
    lay::clamp_scroll(scope, scroll - delta as f32 / crate::pages::NOTCH as f32 * SCROLL_PER_NOTCH)
}

/// Whether the window may drop back to its usual height: no panel, and the
/// island has come down to the Expanded size or below.
pub(super) fn may_shrink(panel: bool, state: IslandState, h: f32, h_target: f32, h_velocity: f32) -> bool {
    let (_, expanded_h, _) = target_size(IslandState::Expanded, 0.0);
    // Settling on Expanded may overshoot back up a little: wait for it.
    let settled = h_target < expanded_h || h_velocity.abs() < 40.0;
    !panel && state != IslandState::Panel && h_target <= expanded_h && h <= expanded_h + 0.5 && settled
}

impl App {
    /// Put fresh values in the view the panels draw.
    pub(super) fn refresh_view(&mut self) {
        let mut v = self.values();
        if let Some((it, value)) = self.panel_drag {
            set_slider(&mut v, it, value);
        }
        self.settings_view.borrow_mut().values = Some(v);
    }

    /// Show `scope` in the panel, from the top of its content.
    fn show_section(&mut self, scope: Scope) {
        self.end_recording();
        self.panel = Some(scope);
        let mut v = self.settings_view.borrow_mut();
        v.scope = scope;
        v.scroll = 0.0;
    }

    fn scroll(&self) -> f32 {
        self.settings_view.borrow().scroll
    }

    /// The wheel over the panel's content: scroll it if it does not fit.
    /// True if taken (even at either end, so it never leaves the panel
    /// from under the rows).
    pub(super) fn panel_wheel(&mut self, delta: i32) -> bool {
        let Some(scope) = self.panel.filter(|&s| lay::max_scroll(s) > 0.0) else { return false };
        let v = lay::viewport();
        let over = self.mouse.is_some_and(|(x, y)| x >= v.left && x < v.right + lay::PAD && y >= v.top && y < v.bottom);
        if !over {
            return false;
        }
        self.end_recording();
        let next = scrolled(scope, self.scroll(), delta);
        if next != self.scroll() {
            self.settings_view.borrow_mut().scroll = next;
            self.frame();
        }
        true
    }

    /// Move page-order row `from` to place `to` and save.
    fn move_page(&mut self, from: usize, to: usize) {
        crate::pages::move_item(&mut self.page_order, from, to);
        self.save_config();
        self.refresh_view();
        self.frame();
    }

    /// `WM_MOUSEMOVE` while a page-order row is held; true if taken. It
    /// starts to drag once the mouse has moved a little.
    pub(super) fn order_drag_to(&mut self, y: f32) -> bool {
        let Some((from, grab, start)) = self.order_drag else { return false };
        let shown = self.settings_view.borrow().order_drag.is_some();
        if shown || (y - start).abs() >= DRAG_SLOP {
            let top = lay::order_drag_top(y, grab, self.page_order.len());
            self.settings_view.borrow_mut().order_drag = Some((from, top));
            self.frame();
        }
        true
    }

    /// Button up (`Some(y)`) drops the row where it was dragged; `None`
    /// (capture lost, panel closed) puts it back. True if one was held.
    pub(super) fn end_order_drag(&mut self, y: Option<f32>) -> bool {
        if let Some(y) = y {
            self.order_drag_to(y);
        }
        let Some((from, _, _)) = self.order_drag.take() else { return false };
        unsafe {
            let _ = ReleaseCapture();
        }
        let dropped = self.settings_view.borrow_mut().order_drag.take();
        match (y, dropped) {
            (Some(_), Some((_, top))) => {
                let to = lay::order_drop(top, self.page_order.len());
                self.move_page(from, to);
            }
            _ => self.frame(),
        }
        true
    }

    fn settings_index(&self) -> Option<usize> {
        self.modules.iter().position(|m| m.id() == "settings")
    }

    /// Grow into the panel showing `scope`. `focus` takes the keyboard (Esc closes,
    /// a click elsewhere closes); debug screenshots open it without.
    pub(super) fn open_panel(&mut self, scope: Scope, focus: bool) {
        self.start_panel(scope, focus);
        self.frame();
    }

    /// `open_panel` without drawing (called from inside a frame).
    fn start_panel(&mut self, scope: Scope, focus: bool) {
        if self.typing() {
            crate::todo_input::cancel();
        }
        if self.drag.is_some() {
            self.cancel_drag();
        }
        self.show_section(scope);
        self.refresh_view();
        // The panel is the gear page grown up.
        self.page = self.settings_index();
        if !self.tall {
            self.tall = true;
            let _ = self.relayout();
        }
        if focus {
            if let Some(prev) = take_foreground(self.hwnd) {
                self.panel_prev_focus = Some(prev);
            }
        }
    }

    /// A click on the open pill while it shows the gear card: grow into the
    /// main panel. True if it did.
    pub(super) fn click_gear_card(&mut self) -> bool {
        let on_card = self.panel.is_none()
            && self.state == IslandState::Expanded
            && !self.alarm_ringing()
            && self.owner(IslandState::Expanded) == self.settings_index();
        if on_card {
            self.open_panel(Scope::General, true);
        }
        on_card
    }

    /// Close the panel and let the island go back to rest. It forgets the
    /// gear page, so the next hover opens the usual page.
    pub(super) fn close_panel(&mut self) {
        if self.panel.is_none() {
            return;
        }
        self.end_panel_drag(None);
        self.end_order_drag(None);
        self.end_recording();
        self.panel = None;
        self.page = None;
        self.hover = Hover::new(self.open_delay_ms.into());
        self.give_back_focus();
        self.frame();
    }

    /// Hand the keyboard back to where it was (not when a click elsewhere
    /// already took it).
    fn give_back_focus(&mut self) {
        if let Some(prev) = self.panel_prev_focus.take() {
            unsafe {
                if GetForegroundWindow() == self.hwnd {
                    let _ = SetForegroundWindow(prev);
                }
            }
        }
    }

    /// The wheel on the panel leaves it for the other pages (it is the gear
    /// page grown up). True if it left.
    pub(super) fn leave_panel_by_wheel(&mut self) -> bool {
        if self.panel.is_none() || self.panel_drag.is_some() {
            return false;
        }
        self.panel = None;
        self.give_back_focus();
        // Stay open on the pages as if hovered.
        self.hover.release_open(true, self.now_ms());
        true
    }

    /// Per frame: drop the tall window once the island is small again.
    pub(super) fn check_tall(&mut self) {
        if self.tall && may_shrink(self.panel.is_some(), self.state, self.h.value, self.h.target, self.h.velocity) {
            self.tall = false;
            let _ = self.relayout();
        }
    }

    /// Send a change through `WM_APP_SETTING` (consent and the lyrics
    /// folder need to run outside the App borrow).
    fn post_setting(&self, item: Item, value: i32) {
        let (wp, lp) = encode(item, value, true);
        unsafe {
            let _ = PostMessageW(self.hwnd, WM_APP_SETTING, WPARAM(wp), LPARAM(lp));
        }
    }

    /// `WM_LBUTTONDOWN` in a panel: grab a slider or a page-order row.
    /// True if taken.
    pub(super) fn panel_press(&mut self, p: Point) -> bool {
        let idle = self.panel_drag.is_none() && self.order_drag.is_none();
        let Some(scope) = self.panel.filter(|_| self.state == IslandState::Panel && idle) else {
            return false;
        };
        let it = match lay::hit(scope, self.scroll(), p.x, p.y) {
            Hit::Item(it) => it,
            Hit::OrderRow(i) => {
                // Dragging waits for the mouse to move (`order_drag_to`).
                self.order_drag = Some((i, p.y - lay::order_row(i).top, p.y));
                unsafe {
                    SetCapture(self.hwnd);
                }
                return true;
            }
            _ => return false,
        };
        let Kind::Slider { .. } = it.kind() else { return false };
        let Some(row) = lay::item_row(scope, it, self.scroll()) else { return false };
        if !lay::slider_grabs(row, p.x) {
            return false;
        }
        let Some(v) = self.settings_view.borrow().values.as_ref().map(|v| it.value(v)) else { return false };
        self.panel_drag = Some((it, v));
        unsafe {
            SetCapture(self.hwnd);
        }
        self.panel_drag_to(p.x);
        true
    }

    /// `WM_MOUSEMOVE` while a slider is held; true if taken. The open delay
    /// applies at once; the scale waits for the release (the panel itself
    /// would resize under the mouse).
    pub(super) fn panel_drag_to(&mut self, x: f32) -> bool {
        let Some((it, old)) = self.panel_drag else { return false };
        let Some(scope) = self.panel else { return true };
        let Kind::Slider { min, max, step } = it.kind() else { return true };
        let Some(row) = lay::item_row(scope, it, self.scroll()) else { return true };
        let v = lay::slider_value(lay::slider_track(row), x, min, max, step);
        if v != old {
            self.panel_drag = Some((it, v));
            if it == Item::OpenDelay {
                self.apply_setting(it, v, false);
            } else {
                self.refresh_view();
                self.frame();
            }
        }
        true
    }

    /// Button up (`Some(x)`) or the drag cut short (`None`): keep and save
    /// the value reached. True if a drag was going on.
    pub(super) fn end_panel_drag(&mut self, x: Option<f32>) -> bool {
        if let Some(x) = x {
            self.panel_drag_to(x);
        }
        let Some((it, v)) = self.panel_drag.take() else { return false };
        unsafe {
            let _ = ReleaseCapture();
        }
        self.apply_setting(it, v, true);
        true
    }

    /// A click in the panel (button up, not on a slider drag).
    pub(super) fn panel_click(&mut self, p: Point) {
        let Some(scope) = self.panel else { return };
        let hit = lay::hit(scope, self.scroll(), p.x, p.y);
        // Any click but on a chip ends the wait.
        if !matches!(hit, Hit::Key(_)) {
            self.end_recording();
        }
        match hit {
            Hit::Close => self.close_panel(),
            Hit::Section(s) if s != scope => {
                self.end_panel_drag(None);
                self.show_section(s);
                self.frame();
            }
            Hit::OrderUp(i) => self.move_page(i, i - 1),
            Hit::OrderDown(i) => self.move_page(i, i + 1),
            Hit::OrderRow(_) => {}
            Hit::Key(a) => self.start_recording(a),
            Hit::Section(_) => {}
            Hit::Item(it) if !matches!(it.kind(), Kind::Slider { .. }) => {
                let next = self.settings_view.borrow().values.as_ref().map(|v| it.next(v));
                if let Some(next) = next {
                    self.post_setting(it, next);
                }
            }
            Hit::Item(_) | Hit::None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_shrinks_only_once_the_panel_is_closed_and_small() {
        use IslandState::*;
        assert!(!may_shrink(true, Panel, 310.0, 310.0, 0.0), "open");
        assert!(!may_shrink(false, Panel, 310.0, 310.0, 0.0), "still shown");
        assert!(!may_shrink(false, Expanded, 240.0, 160.0, -300.0), "on the way down");
        assert!(may_shrink(false, Expanded, 160.0, 160.0, 0.0));
        assert!(may_shrink(false, Compact, 150.0, 32.0, -900.0), "heading well below");
        assert!(!may_shrink(false, Expanded, 159.0, 160.0, -200.0), "may bounce back up");
    }

    #[test]
    fn the_wheel_scrolls_general_within_its_range() {
        let max = lay::max_scroll(Scope::General);
        assert_eq!(scrolled(Scope::General, 0.0, -120), SCROLL_PER_NOTCH.min(max), "down one notch");
        assert_eq!(scrolled(Scope::General, 0.0, 120), 0.0, "already at the top");
        assert_eq!(scrolled(Scope::General, 0.0, -1200), max);
        assert_eq!(scrolled(Scope::General, max, 30), max - SCROLL_PER_NOTCH / 4.0, "a touchpad scrolls a little");
        assert_eq!(scrolled(Scope::Music, 0.0, -120), 0.0, "fits: no scroll");
    }

    #[test]
    fn debug_values_pick_a_section() {
        assert_eq!(parse_debug("open"), Some(Scope::General));
        assert_eq!(parse_debug("open:general"), Some(Scope::General));
        assert_eq!(parse_debug("open:order"), Some(Scope::Order));
        assert_eq!(parse_debug("open:clock"), None, "the clock is in 一般 now");
        assert_eq!(parse_debug("open:music"), Some(Scope::Music));
        assert_eq!(parse_debug("open:todolist"), Some(Scope::Todo));
        assert_eq!(parse_debug("open:alarm"), Some(Scope::Alarm));
        assert_eq!(parse_debug("open:nope"), None);
        assert_eq!(parse_debug("closed"), None);
    }

    #[test]
    fn dragged_slider_overrides_the_saved_value() {
        let mut v = Values {
            cfg: crate::config::Config::default(),
            autostart: false,
            taskbar_autohide: false,
            monitor_label: String::new(),
            scale_pct: 100,
            max_scale_pct: 200,
            hotkeys_taken: String::new(),
            hotkey_chips: Vec::new(),
        };
        set_slider(&mut v, Item::Scale, 135);
        set_slider(&mut v, Item::OpenDelay, 300);
        assert_eq!((v.scale_pct, v.cfg.open_delay_ms), (135, 300));
    }
}
