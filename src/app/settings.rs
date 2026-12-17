//! Applying a settings change. The settings panels post
//! `WM_APP_SETTING`; the change is applied here, saved, and the shared view
//! gets fresh values.

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::{with_app, App};
use crate::config::{clamp_open_delay, clamp_scale};
use crate::settings_items::{decode, Item, Values, WM_APP_SETTING};
use crate::{autostart, tray};

/// Turning online lyrics or the Claude usage lookup on asks for consent first.
pub(super) fn needs_consent(item: Item, value: i32) -> bool {
    matches!(item, Item::OnlineLyrics | Item::ClaudeOnline) && value == 1
}

/// The App was busy when a change arrived: a commit is posted again, a
/// preview is dropped (re-posted behind the final commit it would turn the
/// preview back on for good).
pub(super) fn repost_when_busy(commit: bool) -> bool {
    commit
}

impl App {
    /// What the settings panels show.
    pub(super) fn values(&self) -> Values {
        Values {
            cfg: self.config(),
            autostart: self.prefs.get().autostart,
            taskbar_autohide: crate::taskbar::autohide(),
            monitor_label: self.monitor.label(),
            scale_pct: self.scale_pct,
            max_scale_pct: self.max_scale_pct,
            hotkeys_taken: self.hotkeys_taken(),
            hotkey_chips: self.hotkey_chips(),
        }
    }

    /// Apply one change; `commit` saves it (a slider still being dragged
    /// only previews).
    pub(super) fn apply_setting(&mut self, item: Item, value: i32, commit: bool) {
        let on = value != 0;
        let byte = value.clamp(0, u8::MAX.into()) as u8;
        let word = value.clamp(0, u16::MAX.into()) as u16;
        let mut p = self.prefs.get();
        match item {
            Item::Scale => {
                self.monitor_scales.insert(self.monitor.key.clone(), clamp_scale(word));
                let _ = self.relayout();
            }
            Item::OpenDelay => {
                self.open_delay_ms = clamp_open_delay(word);
                self.hover.set_open_delay(self.open_delay_ms.into());
            }
            Item::ShowTodo => p.show_todo = on,
            Item::ShowClaude => p.show_claude = on,
            Item::ClaudeRing => p.claude_ring = on,
            Item::ClaudeOnline => p.claude_online = on,
            Item::NotifyDone | Item::NotifyPermission | Item::NotifyQuestion | Item::NotifyUpdate => {
                if let Some(k) = item.notify_kind() {
                    self.set_notify_kind(k, on);
                }
            }
            Item::ClaudeNotify => {
                p.claude_notify = on;
                self.set_claude_notify(on);
            }
            Item::ShowHardware => p.show_hardware = on,
            Item::Clock12h => p.clock_12h = on,
            Item::ClockCalendar => p.clock_calendar = on,
            Item::DateFormat => p.date_format = byte % crate::modules::clock::DATE_FORMATS,
            Item::OnlineLyrics => self.set_online(on),
            Item::Traditional => self.media.borrow_mut().set_traditional(on),
            Item::AlwaysMinimal => self.always_minimal = on,
            Item::Style => {
                self.style = crate::layout::Style::from_u8(byte);
                let _ = self.relayout();
            }
            // Opened by `on_setting`, outside the app borrow.
            Item::OpenLyricsDir => {}
            Item::HideTaskbar => crate::taskbar::set_autohide(on),
            Item::ImeHint => self.set_show_ime(on),
            Item::Hotkeys => self.set_hotkeys(on),
            Item::ResetHotkeys => self.reset_hotkeys(),
            Item::AlarmLead => {
                p.alarm_lead = crate::alarm::sanitize_lead(byte);
                // No new ring starts until the lead has settled.
                self.lead_changed_ms = Some(self.now_ms());
            }
            Item::AlarmSound => p.alarm_sound = crate::alarm::sanitize_sound(byte),
            Item::Language => {
                crate::i18n::set(crate::i18n::Lang::from_u8(byte));
                // Text widths change with the language.
                let _ = self.relayout();
            }
            Item::Autostart => {
                if let Err(e) = autostart::set(on) {
                    if cfg!(debug_assertions) {
                        eprintln!("islet: start with Windows failed: {e}");
                    }
                }
                // The switch shows what the registry really holds.
                p.autostart = autostart::enabled();
            }
        }
        self.prefs.set(p);
        if commit {
            self.save_config();
        }
        self.refresh_view();
        self.frame();
    }
}

/// `WM_APP_SETTING`: apply a change from a settings panel. The consent
/// dialog and the folder run with no `APP` borrow held (both pump messages).
pub(super) fn on_setting(hwnd: HWND, wp: WPARAM, lp: LPARAM) {
    let Some((item, value, commit)) = decode(wp.0, lp.0) else { return };
    if item == Item::OpenLyricsDir {
        tray::open_lyrics_dir(hwnd);
        return;
    }
    if needs_consent(item, value) {
        let ok = super::panel::with_dialog(|| match item {
            Item::ClaudeOnline => tray::confirm_claude_online(hwnd),
            _ => tray::confirm_online(hwnd),
        });
        // The dialog took the keyboard; give it back to the open panel.
        with_app(|a| {
            if a.panel.is_some() {
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd);
                }
            }
        });
        if !ok {
            // Declined: the switch stays off.
            with_app(|a| a.frame());
            return;
        }
    }
    if with_app(|a| a.apply_setting(item, value, commit)).is_none() && repost_when_busy(commit) {
        // Arrived while the app is borrowed: handle it once that is over.
        unsafe {
            let _ = PostMessageW(hwnd, WM_APP_SETTING, wp, lp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_turning_a_network_switch_on_needs_consent() {
        assert!(needs_consent(Item::OnlineLyrics, 1));
        assert!(!needs_consent(Item::OnlineLyrics, 0));
        assert!(!needs_consent(Item::Traditional, 1));
        assert!(needs_consent(Item::ClaudeOnline, 1));
        assert!(!needs_consent(Item::ClaudeOnline, 0));
    }

    #[test]
    fn a_busy_preview_is_dropped_but_a_commit_waits() {
        // A preview re-posted behind the final commit would hold the pill
        // in Compact for good.
        assert!(!repost_when_busy(false));
        assert!(repost_when_busy(true));
    }
}
