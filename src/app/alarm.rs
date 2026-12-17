//! Alarm wiring: the one input box, shared by the TodoList and alarm pages,
//! and ringing (forcing the pill open on the alarm page, beeping, dismissing).

use std::time::Instant;

use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, SetWindowPos, HWND_TOPMOST, MB_ICONASTERISK, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
};

// In windows 0.58 `MessageBeep` sits behind the Win32_System_Diagnostics_Debug
// feature, which this crate doesn't enable; user32 is linked anyway.
#[link(name = "user32")]
unsafe extern "system" {
    fn MessageBeep(utype: u32) -> i32;
}

use super::App;
use crate::alarm::{beep_due, dismiss_allowed, now_min, ring_may_start, ring_step, RingStep};
use crate::modules::alarm::Ringing;

/// Which page the open input box belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InputFor {
    Todo,
    Alarm,
}

impl App {
    /// The input box is open (for either page); it holds the pill open.
    pub(super) fn typing(&self) -> bool {
        self.todo.borrow().inputting || self.alarm.borrow().inputting
    }

    /// Open the input box in the top row of `f`'s page. The pill stays open
    /// while it is up. Does nothing while a box is already open.
    pub(super) fn open_input(&mut self, f: InputFor) {
        if self.input_for.is_some() {
            return;
        }
        let r = match f {
            InputFor::Todo => crate::modules::todo::input_rect(),
            InputFor::Alarm => crate::modules::alarm::input_rect(),
        };
        let px = |v: f32| (v * self.scale).round() as i32;
        let (ox, oy) = self.island_origin();
        let screen = (ox + px(r.left), oy + px(r.top), px(r.right - r.left), px(r.bottom - r.top));
        if crate::todo_input::open(self.hwnd, screen, self.scale) {
            self.input_for = Some(f);
            match f {
                InputFor::Todo => self.todo.borrow_mut().inputting = true,
                InputFor::Alarm => self.alarm.borrow_mut().inputting = true,
            }
        }
    }

    /// `WM_APP_TODO_DONE`: the input box closed, maybe with text for the
    /// page it was opened for. The pill carries on as if hovered open, so
    /// it stays open while the mouse is on it.
    pub(super) fn on_input_done(&mut self) {
        self.todo.borrow_mut().inputting = false;
        self.alarm.borrow_mut().inputting = false;
        let text = crate::todo_input::take_text();
        match (self.input_for.take(), text) {
            (Some(InputFor::Todo), Some(text)) => {
                // "N text" inserts after the N-th item; else it goes last.
                let mut st = self.todo.borrow_mut();
                if st.list.enter(&text) {
                    st.save();
                }
            }
            (Some(InputFor::Alarm), Some(text)) => {
                let lead = self.prefs.get().alarm_lead;
                self.alarm.borrow_mut().add_text(&text, Instant::now(), lead);
            }
            _ => {}
        }
        // Opened from the keyboard: the keyboard goes back where it was.
        if let Some(prev) = self.input_prev_focus.take() {
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(prev);
            }
        }
        self.release_hold();
        self.frame();
    }

    /// Something that held the pill open let go: carry on as if hovered
    /// open, so it closes as usual unless the mouse is on it.
    pub(super) fn release_hold(&mut self) {
        let mut p = POINT::default();
        let inside = unsafe { GetCursorPos(&mut p) }.is_ok() && {
            let (ox, oy) = self.island_origin();
            let x = (p.x - ox) as f32 / self.scale;
            let y = (p.y - oy) as f32 / self.scale;
            self.contains(x, y)
        } || self.cursor_in_gap();
        self.hover.release_open(inside, self.now_ms());
    }

    /// An alarm is going off.
    pub(super) fn alarm_ringing(&self) -> bool {
        self.alarm.borrow().ringing.is_some()
    }

    /// The hint for unreadable alarm input is up; it holds the pill open.
    pub(super) fn alarm_hint_shown(&self) -> bool {
        self.alarm.borrow().error_until.is_some()
    }

    /// Once a second and at startup: drop alarms past their grace period,
    /// start ringing when one is due (not while the lead chip is still
    /// being cycled), beep while ringing and stop when nothing is due any
    /// more.
    pub(super) fn check_alarms(&mut self) {
        let now = now_min();
        let now_ms = self.now_ms();
        let lead = self.prefs.get().alarm_lead;
        let (was, due) = {
            let mut st = self.alarm.borrow_mut();
            if st.list.prune(now) {
                st.save();
            }
            (st.ringing.is_some(), !st.list.due(now, lead).is_empty())
        };
        match ring_step(was, due, ring_may_start(now_ms, self.lead_changed_ms)) {
            RingStep::Start => {
                self.alarm.borrow_mut().ringing = Some(Ringing { since_ms: now_ms, last_beep_ms: None });
                // The input box would sit over the ringing page.
                crate::todo_input::cancel();
                self.page = self.modules.iter().position(|m| m.id() == "alarm");
                // Back on top of anything that went topmost since, without
                // taking the focus.
                unsafe {
                    let _ = SetWindowPos(
                        self.hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
                self.beep(now_ms);
                self.frame();
            }
            RingStep::Continue => self.beep(now_ms),
            RingStep::Stop => self.stop_ringing(),
            RingStep::Idle => {}
        }
    }

    /// A click on the ringing pill: dismiss, unless it rang only a moment
    /// ago (the click, or a drag, began before it rang).
    pub(super) fn click_ringing(&mut self) {
        let since = self.alarm.borrow().ringing.map(|r| r.since_ms);
        if since.is_some_and(|s| dismiss_allowed(self.now_ms(), s)) {
            self.dismiss_alarm();
        }
    }

    /// Beep if the sound option says so now.
    fn beep(&mut self, now_ms: u64) {
        let sound = self.prefs.get().alarm_sound;
        let mut st = self.alarm.borrow_mut();
        let Some(ring) = st.ringing.as_mut() else { return };
        if beep_due(sound, ring.since_ms, ring.last_beep_ms, now_ms) {
            ring.last_beep_ms = Some(now_ms);
            unsafe {
                MessageBeep(MB_ICONASTERISK.0);
            }
        }
    }

    fn stop_ringing(&mut self) {
        self.alarm.borrow_mut().ringing = None;
        self.release_hold();
        self.frame();
    }

    /// A click anywhere on the ringing pill: the earliest ringing alarm is
    /// done. The next one rings in turn; otherwise the pill closes as usual.
    pub(super) fn dismiss_alarm(&mut self) {
        let now_ms = self.now_ms();
        let lead = self.prefs.get().alarm_lead;
        let more = {
            let mut st = self.alarm.borrow_mut();
            let more = st.list.dismiss_first_due(now_min(), lead);
            st.save();
            more
        };
        if more {
            self.alarm.borrow_mut().ringing = Some(Ringing { since_ms: now_ms, last_beep_ms: None });
            self.beep(now_ms);
            self.frame();
        } else {
            self.stop_ringing();
        }
    }

    /// Debug builds only: `ISLET_DEBUG_ALARM=ring` adds an in-memory alarm
    /// due right now (never saved), for screenshots of the ringing pill.
    pub(super) fn debug_alarm(&mut self) {
        if !cfg!(debug_assertions) || std::env::var("ISLET_DEBUG_ALARM").ok().as_deref() != Some("ring") {
            return;
        }
        let lead = self.prefs.get().alarm_lead;
        let now = now_min();
        let at = (now + lead as i64).rem_euclid(1440);
        let p = crate::alarm::Parsed { hour: (at / 60) as u8, minute: (at % 60) as u8, label: "設計審查".into() };
        let mut st = self.alarm.borrow_mut();
        st.no_save = true;
        // Added as of a minute ago, so it is today's (or, near midnight,
        // tomorrow's) and fires this minute even with no lead.
        st.list.add(&p, now - 1, lead);
    }
}
