//! Tray menu routing, saving the config and the fullscreen check.
//!
//! The menu and the consent dialog run nested message loops, so they are
//! shown with no `APP` borrow held: other messages keep being handled.

use std::cell::Cell;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;

use super::{with_app, App, TRAY};
use crate::config::{self, Config};
use crate::fullscreen;
use crate::tray::{self, TrayCmd};

thread_local! {
    /// A menu or the consent dialog is up; ignore further tray clicks.
    static MENU_BUSY: Cell<bool> = const { Cell::new(false) };
}

impl App {
    pub(super) fn config(&self) -> Config {
        let prefs = self.prefs.get();
        Config {
            online_lyrics: self.lyrics.online(),
            always_minimal: self.always_minimal,
            style: self.style as u8,
            show_lyrics: self.media.borrow().show_lyrics,
            weekly_reset: self.weekly_reset,
            show_todo: prefs.show_todo,
            show_claude: prefs.show_claude,
            claude_ring: prefs.claude_ring,
            claude_online: prefs.claude_online,
            claude_notify: prefs.claude_notify,
            notify_kinds: self.notify_kinds,
            clock_12h: prefs.clock_12h,
            date_format: prefs.date_format,
            clock_calendar: prefs.clock_calendar,
            show_hardware: prefs.show_hardware,
            lyrics_traditional: self.media.borrow().traditional(),
            alarm_lead: prefs.alarm_lead,
            alarm_sound: prefs.alarm_sound,
            monitor_scales: self.monitor_scales.clone(),
            open_delay_ms: self.open_delay_ms,
            show_ime: self.show_ime,
            language: crate::i18n::get().as_u8(),
            page_order: self.page_order.iter().map(|s| s.to_string()).collect(),
            hotkeys: self.hotkeys_on,
            hotkey_keys: self.hotkey_keys.clone(),
        }
    }

    pub(super) fn save_config(&self) {
        if let Err(e) = config::save(&self.config()) {
            if cfg!(debug_assertions) {
                eprintln!("islet: saving config failed: {e}");
            }
        }
    }

    /// Enable or disable LRCLIB lookups. On enable, the current track is
    /// looked up again so lyrics can appear without waiting for a track change.
    pub(super) fn set_online(&mut self, on: bool) {
        self.lyrics.set_online(on);
        self.save_config();
        if on {
            let key = self.media.borrow().track().cloned();
            if let Some(key) = key {
                self.lyrics.request(key);
            }
        }
    }

    /// Timer 3 (1s): hide while something is fullscreen on the primary monitor.
    pub(super) fn on_fullscreen_timer(&mut self) {
        let fs = fullscreen::query();
        if fs == self.fullscreen {
            return;
        }
        self.fullscreen = fs;
        if fs {
            // The pill stops taking the mouse; don't come back expanded.
            self.close_panel();
            self.hover.mouse(false, self.now_ms());
        }
        self.frame();
    }
}

/// `WM_APP_TRAY`: show the menu on right click / menu key and act on the choice.
pub(super) fn on_tray(hwnd: HWND, wp: WPARAM, lp: LPARAM) {
    let Some(at) = tray::menu_request(wp, lp) else { return };
    if MENU_BUSY.get() {
        return;
    }
    MENU_BUSY.set(true);
    let cmd = TRAY.with(|t| t.borrow().as_ref().and_then(|t| t.show_menu(hwnd, Some(at))));
    match cmd {
        Some(TrayCmd::OpenSettings) => {
            with_app(|a| a.open_panel(crate::settings_layout::Scope::General, true));
        }
        Some(TrayCmd::OpenLyricsDir) => tray::open_lyrics_dir(hwnd),
        Some(TrayCmd::Quit) => unsafe {
            let _ = DestroyWindow(hwnd);
        },
        None => {}
    }
    MENU_BUSY.set(false);
}
