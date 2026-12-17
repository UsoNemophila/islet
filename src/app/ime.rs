//! The input method hint: the sampling thread posts a switch, the time pill
//! shows the new mode for a moment where the Claude ring sits.

use std::sync::atomic::Ordering;

use super::App;
use crate::ime::{Mode, SHOW_MS};

impl App {
    /// `WM_APP_IME`: the user switched input mode.
    pub(super) fn on_ime(&mut self, m: Mode) {
        // Hidden behind a fullscreen app: nothing to show it on.
        if !self.show_ime || self.fullscreen {
            return;
        }
        self.ime_hint.set(Some(m));
        self.ime_until = Some(self.now_ms() + SHOW_MS);
        self.frame();
    }

    /// The 「輸入法提示」 switch: also starts or stops the sampling.
    pub(super) fn set_show_ime(&mut self, on: bool) {
        self.show_ime = on;
        self.ime_on.store(on, Ordering::Relaxed);
        if !on {
            self.ime_until = None;
            self.ime_hint.set(None);
        }
    }

    /// Debug builds only: `ISLET_DEBUG_IME=<index into MODES>` shows that
    /// hint for a minute at start, for screenshots without switching.
    pub(super) fn debug_ime(&mut self) {
        if !cfg!(debug_assertions) {
            return;
        }
        eprintln!("islet: input mode now {:?}", crate::ime::current());
        let Some(i) = std::env::var("ISLET_DEBUG_IME").ok().and_then(|v| v.parse::<usize>().ok()) else { return };
        if let Some(&m) = crate::ime::MODES.get(i) {
            self.ime_hint.set(Some(m));
            self.ime_until = Some(self.now_ms() + 60_000);
        }
    }

    /// Showing the hint: the time pill (the clock) takes Compact even over
    /// resting lyrics.
    pub(super) fn ime_hint_shown(&self) -> bool {
        self.ime_hint.get().is_some()
    }
}
