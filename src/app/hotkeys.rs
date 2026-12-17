//! The global shortcuts: registering them with Windows (`RegisterHotKey`
//! hands islet only these keys, never the rest of the keyboard) and what
//! each does. Which key does what, and when, is in `crate::hotkeys`.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyNameTextW, GetKeyState, MapVirtualKeyW, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT, RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MAPVK_VK_TO_VSC,
    MOD_NOREPEAT,
};

use super::{alarm::InputFor, App};
use crate::hotkeys::{
    hover_key_id, hover_key_vk, hover_keys_wanted, HoverCtx, HOVER_KEYS, peek_key, PeekKey, allowed, assign, chord_of, chord_text, on_key, taken_text, Action, Chord, Ctx, KeyOutcome, ACTIONS, ALT, CTRL,
    PEEK_MS, SHIFT, WIN,
};
use crate::i18n::t;
use crate::settings_items::{ChipState, KeyChip};
use crate::media::MediaCommand;
use crate::settings_layout::Scope;

/// Give every shortcut back to Windows (it does so too when the window goes).
pub(super) fn unregister_all(hwnd: HWND) {
    for a in ACTIONS {
        unsafe {
            let _ = UnregisterHotKey(hwnd, a.hotkey_id());
        }
    }
}

/// Give the keys lent while hovering back.
fn unregister_hover_keys(hwnd: HWND) {
    for i in 0..HOVER_KEYS.len() {
        unsafe {
            let _ = UnregisterHotKey(hwnd, hover_key_id(i));
        }
    }
}

/// How long a waiting chip says 「要加 Ctrl、Alt 或 Win」.
const RECORD_HINT_MS: u64 = 1500;

/// The modifiers held now (bits as in `hotkeys`).
fn held_mods() -> u8 {
    let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0.into()) } < 0;
    let mut m = 0;
    if down(VK_CONTROL) {
        m |= CTRL;
    }
    if down(VK_MENU) {
        m |= ALT;
    }
    if down(VK_SHIFT) {
        m |= SHIFT;
    }
    if down(VK_LWIN) || down(VK_RWIN) {
        m |= WIN;
    }
    m
}

/// A chip may wait only while the panel is up and no alarm covers it:
/// otherwise the keys would be recorded with nothing on show (and every
/// shortcut, the alarm's dismiss included, would stay off).
fn recording_must_end(panel_open: bool, ringing: bool) -> bool {
    !panel_open || ringing
}

/// Windows' name for a key `hotkeys::key_name` does not know (`;`, `[`...).
fn win_key_name(vk: u16) -> String {
    let mut buf = [0u16; 32];
    let n = unsafe {
        let sc = MapVirtualKeyW(vk.into(), MAPVK_VK_TO_VSC);
        GetKeyNameTextW((sc << 16) as i32, &mut buf)
    };
    if n > 0 { String::from_utf16_lossy(&buf[..n as usize]) } else { format!("0x{vk:02X}") }
}

impl App {
    /// The line under the switch: the shortcuts another app holds.
    pub(super) fn hotkeys_taken(&self) -> String {
        let taken: Vec<String> = self
            .hotkeys_failed
            .iter()
            .filter_map(|&a| chord_of(&self.hotkey_keys, a))
            .map(|c| chord_text(c, win_key_name))
            .collect();
        taken_text(&taken)
    }

    /// Each shortcut's chip, in `ACTIONS` order.
    pub(super) fn hotkey_chips(&self) -> Vec<KeyChip> {
        ACTIONS
            .into_iter()
            .map(|a| {
                if self.recording == Some(a) {
                    let text = if self.record_hint_until.is_some() {
                        t("要加 Ctrl、Alt 或 Win", "Add Ctrl, Alt or Win")
                    } else {
                        t("按下新的組合…", "Press a new shortcut…")
                    };
                    return KeyChip { text: text.into(), state: ChipState::Recording };
                }
                match chord_of(&self.hotkey_keys, a) {
                    None => KeyChip { text: t("未設定", "Not set").into(), state: ChipState::Unset },
                    Some(c) => {
                        let state = if self.hotkeys_failed.contains(&a) { ChipState::Taken } else { ChipState::Normal };
                        KeyChip { text: chord_text(c, win_key_name), state }
                    }
                }
            })
            .collect()
    }

    /// A click on a shortcut's chip: it waits for a new chord (a second
    /// click cancels). islet's own shortcuts are let go meanwhile, so
    /// pressing one records it instead of running it.
    pub(super) fn start_recording(&mut self, a: Action) {
        if self.recording == Some(a) {
            self.end_recording();
            return;
        }
        self.recording = Some(a);
        self.record_hint_until = None;
        unregister_all(self.hwnd);
        self.refresh_view();
        self.frame();
    }

    /// Stop waiting (if waiting) and register the shortcuts again.
    pub(super) fn end_recording(&mut self) {
        if self.recording.take().is_none() {
            return;
        }
        self.record_hint_until = None;
        self.set_hotkeys(self.hotkeys_on);
        self.frame();
    }

    /// `WM_KEYDOWN` / `WM_SYSKEYDOWN` while a chip waits. Always taken (no
    /// Esc closing the panel, no Alt menu).
    pub(super) fn on_record_key(&mut self, vk: u16) {
        let Some(a) = self.recording else { return };
        match on_key(vk, held_mods()) {
            KeyOutcome::Wait => {}
            KeyOutcome::Cancel => self.end_recording(),
            KeyOutcome::Clear => self.record(a, None),
            KeyOutcome::NeedModifier => {
                self.record_hint_until = Some(self.now_ms() + RECORD_HINT_MS);
                self.refresh_view();
                self.frame();
            }
            KeyOutcome::Set(c) => self.record(a, Some(c)),
        }
    }

    fn record(&mut self, a: Action, c: Option<Chord>) {
        assign(&mut self.hotkey_keys, a, c);
        self.save_config();
        self.end_recording();
    }

    /// Per frame: however the panel went (the wheel, a ringing alarm...),
    /// a waiting chip stops waiting and the shortcuts come back. No frame
    /// of its own: it runs inside one.
    pub(super) fn check_recording(&mut self) {
        if self.recording.is_some() && recording_must_end(self.panel.is_some(), self.alarm_ringing()) {
            self.recording = None;
            self.record_hint_until = None;
            self.set_hotkeys(self.hotkeys_on);
        }
    }

    /// A key while peeking: J / ← and L / → turn the page (as the wheel
    /// does) and start the 3 seconds again; Esc closes.
    pub(super) fn on_peek_key(&mut self, vk: u16) {
        match peek_key(vk) {
            Some(PeekKey::Close) => self.end_peek(true),
            Some(PeekKey::Input) => {
                let Some(f) = self.input_page() else { return };
                // The box takes the keyboard; it goes back where the peek
                // took it from once the box closes.
                let prev = self.peek_prev_focus.take();
                self.peek_until = None;
                self.open_input(f);
                self.input_prev_focus = prev;
            }
            Some(k) => {
                self.step_page(if k == PeekKey::Prev { -1 } else { 1 });
                self.peek_until = Some(self.now_ms() + PEEK_MS);
            }
            None => return,
        }
        self.frame();
    }

    /// The peek is over; `give_back` hands the keyboard back to the window
    /// that had it (not when a click elsewhere took it). No frame of its own.
    pub(super) fn end_peek(&mut self, give_back: bool) {
        self.peek_until = None;
        if let Some(prev) = self.peek_prev_focus.take() {
            if give_back {
                unsafe {
                    if GetForegroundWindow() == self.hwnd {
                        let _ = SetForegroundWindow(prev);
                    }
                }
            }
        }
    }

    /// The hint on the waiting chip ran out (from the frame).
    pub(super) fn expire_record_hint(&mut self, now_ms: u64) {
        if self.record_hint_until.is_some_and(|t| now_ms >= t) {
            self.record_hint_until = None;
            self.refresh_view();
        }
    }

    /// 「恢復預設」: every shortcut back to its default.
    pub(super) fn reset_hotkeys(&mut self) {
        self.hotkey_keys.clear();
        self.save_config();
        self.recording = None;
        self.record_hint_until = None;
        self.set_hotkeys(self.hotkeys_on);
    }

    /// The 「快捷鍵」 switch, and at startup: register every shortcut (from
    /// scratch, so switching on again never trips over our own), noting
    /// the ones another app already holds.
    pub(super) fn set_hotkeys(&mut self, on: bool) {
        self.hotkeys_on = on;
        unregister_all(self.hwnd);
        self.sync_hover_keys();
        self.hotkeys_failed.clear();
        // Not while a chip waits: the key would run instead of being recorded.
        if on && self.recording.is_none() {
            for a in ACTIONS {
                let Some(c) = chord_of(&self.hotkey_keys, a) else { continue };
                let mods = HOT_KEY_MODIFIERS(c.mods.into()) | MOD_NOREPEAT;
                if unsafe { RegisterHotKey(self.hwnd, a.hotkey_id(), mods, c.vk.into()) }.is_err() {
                    self.hotkeys_failed.push(a);
                }
            }
        }
        self.refresh_view();
    }

    /// Lend the island J / L / ← / → / Esc / Enter while the mouse holds it
    /// open (see `hover_keys_wanted`), and take them back after. Called
    /// every frame and as the mouse comes and goes; registers on a change only.
    pub(super) fn sync_hover_keys(&mut self) {
        let want = self.state == crate::layout::IslandState::Expanded
            && hover_keys_wanted(HoverCtx {
                shortcuts_on: self.hotkeys_on,
                looked_at: self.hover.settled_open(),
                panel_open: self.panel.is_some(),
                typing: self.typing(),
                peeking: self.peek_until.is_some(),
                recording: self.recording.is_some(),
                ringing: self.alarm_ringing(),
            });
        if want == self.hover_keys {
            return;
        }
        self.hover_keys = want;
        if want {
            for (i, &vk) in HOVER_KEYS.iter().enumerate() {
                // One another app holds just stays with it.
                unsafe {
                    let _ = RegisterHotKey(self.hwnd, hover_key_id(i), MOD_NOREPEAT, vk.into());
                }
            }
        } else {
            unregister_hover_keys(self.hwnd);
        }
    }

    /// A lent key while hovering: what it does while peeking, but Esc
    /// closes the pill until the mouse leaves and comes back, and Enter's
    /// box hands the keyboard back to the window that had it.
    fn on_hover_key(&mut self, vk: u16) {
        match peek_key(vk) {
            Some(PeekKey::Close) => {
                self.note_popup.dismiss();
                self.hover.close_now();
            }
            Some(PeekKey::Input) => {
                let Some(f) = self.input_page() else { return };
                let prev = unsafe { GetForegroundWindow() };
                self.open_input(f);
                self.input_prev_focus = (prev != self.hwnd && !prev.is_invalid()).then_some(prev);
            }
            Some(k) => self.step_page(if k == PeekKey::Prev { -1 } else { 1 }),
            None => return,
        }
        self.frame();
    }

    /// The input box the open page has (Enter, as its ＋).
    fn input_page(&self) -> Option<InputFor> {
        match self.owner(crate::layout::IslandState::Expanded).map(|i| self.modules[i].id()) {
            Some("todo") => Some(InputFor::Todo),
            Some("alarm") => Some(InputFor::Alarm),
            _ => None,
        }
    }

    /// `WM_HOTKEY`.
    pub(super) fn on_hotkey(&mut self, id: i32) {
        if let Some(vk) = hover_key_vk(id) {
            if self.hover_keys {
                self.on_hover_key(vk);
            }
            return;
        }
        let Some(action) = Action::from_hotkey_id(id) else { return };
        let ctx = Ctx {
            fullscreen: self.fullscreen,
            panel_open: self.panel.is_some(),
            typing: self.typing(),
            ringing: self.alarm_ringing(),
        };
        if !allowed(action, ctx) {
            return;
        }
        // The panel and the input box take the keyboard from where it was
        // before the peek, and hand it back there.
        if matches!(action, Action::Settings | Action::NewTodo) {
            self.end_peek(true);
        }
        match action {
            Action::Prev | Action::PlayPause | Action::Next => {
                if self.media.borrow().has_session() {
                    let cmd = match action {
                        Action::Prev => MediaCommand::Prev,
                        Action::Next => MediaCommand::Next,
                        _ => MediaCommand::PlayPause,
                    };
                    let _ = self.media_cmds.send(cmd);
                }
            }
            Action::Lyrics => {
                self.media.borrow_mut().toggle_lyrics();
                self.save_config();
                self.frame();
            }
            Action::Settings => {
                if self.panel.is_some() {
                    self.close_panel();
                } else {
                    self.open_panel(Scope::General, true);
                }
            }
            Action::Dismiss => {
                if self.alarm_ringing() {
                    // No guard against an early dismiss: that is for a
                    // click that began before the ring.
                    self.dismiss_alarm();
                } else if self.notes_pending() {
                    self.notes.borrow_mut().clear();
                    self.note_popup.dismiss();
                    self.frame();
                }
            }
            Action::NewTodo => {
                if !self.prefs.get().show_todo {
                    return;
                }
                self.page = self.modules.iter().position(|m| m.id() == "todo");
                let prev = unsafe { GetForegroundWindow() };
                self.open_input(InputFor::Todo);
                self.input_prev_focus = (prev != self.hwnd && !prev.is_invalid()).then_some(prev);
                self.frame();
            }
            Action::Peek => {
                // The island takes the keyboard for J / L / Esc.
                if self.peek_until.is_none() {
                    self.peek_prev_focus = super::panel::take_foreground(self.hwnd);
                }
                self.peek_until = Some(self.now_ms() + PEEK_MS);
                self.frame();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::recording_must_end;

    #[test]
    fn recording_ends_without_the_panel_or_over_a_ringing_alarm() {
        assert!(!recording_must_end(true, false));
        assert!(recording_must_end(false, false), "left the panel (e.g. by the wheel)");
        assert!(recording_must_end(true, true), "the alarm covers the panel: Ctrl+Alt+A must dismiss");
    }
}
