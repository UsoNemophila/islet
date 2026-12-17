//! Timer scheduling for the island window: the frame/deadline timer (1)
//! and the repaint timer (4: media, or a ringing alarm).

use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use super::{App, TIMER_ANIM, TIMER_MEDIA};
use crate::layout::grace_deadline;
use crate::modules::media::repaint_interval;

const FRAME_MS: u32 = 16;
/// Repaint while an alarm rings (the breathing outline).
const RING_FRAME_MS: u32 = 50;
/// Retry delays after a render/present failure; then give up until the next event.
const RETRY_BACKOFF_MS: [u32; 4] = [250, 500, 1000, 2000];

impl App {
    /// A frame could not be shown. Never keep the 16ms timer alive for this:
    /// retry once right away after a successful target recreation, otherwise
    /// back off with one-shots and give up until the next event.
    pub(super) fn on_render_failure(&mut self, target_recreated: bool) {
        self.animating = false;
        self.failures += 1;
        self.retry_ms = if target_recreated && self.failures == 1 {
            Some(1)
        } else {
            RETRY_BACKOFF_MS.get(self.failures - 1).copied()
        };
    }

    /// Timer 1: 16ms periodic while animating; otherwise a one-shot at the
    /// earliest of the next hover deadline, the end of the pause grace
    /// period (>= 1 ms away, at most 5 s) and a pending render retry;
    /// otherwise off.
    pub(super) fn schedule(&mut self, now_ms: u64) {
        let want = if self.animating {
            Some((FRAME_MS, true))
        } else {
            let grace = grace_deadline(self.media.borrow().playing(), self.paused_since, now_ms);
            let deadline = [self.hover.next_deadline(), grace, self.ime_until, self.peek_until, self.record_hint_until, self.note_popup.deadline()]
                .into_iter()
                .flatten()
                .min()
                .map(|d| d.saturating_sub(now_ms).clamp(1, u32::MAX as u64) as u32);
            match (deadline, self.retry_ms) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            }
            .map(|ms| (ms, false))
        };
        if want == self.anim_timer && want.is_some_and(|(_, periodic)| periodic) {
            return; // periodic frame timer already running
        }
        unsafe {
            match want {
                Some((ms, _)) => {
                    SetTimer(self.hwnd, TIMER_ANIM, ms, None);
                }
                None => {
                    let _ = KillTimer(self.hwnd, TIMER_ANIM);
                }
            }
        }
        self.anim_timer = want;
    }

    /// Timer 4: periodic repaint while music plays and the pill is Compact
    /// or Expanded (lyrics, progress, or the equalizer next to the time);
    /// off otherwise (including Hidden). Every 50ms while an alarm rings,
    /// for the breathing outline.
    pub(super) fn schedule_media(&mut self) {
        let want = if self.alarm_ringing() {
            Some(RING_FRAME_MS)
        } else {
            let media = self.media.borrow();
            let base = repaint_interval(self.state, media.playing());
            // The lyrics page scrolls, and the pill's line cross-fades,
            // smoothly at each new line.
            use crate::layout::IslandState::{Compact, Expanded};
            let lyrics = (matches!(self.state, Compact | Expanded) && media.playing())
                .then(|| media.lyrics_frame_ms(crate::timeline::mono_ms()))
                .flatten();
            match (base, lyrics) {
                (Some(b), Some(l)) => Some(b.min(l)),
                (b, l) => b.or(l),
            }
        };
        if want == self.media_timer {
            return;
        }
        unsafe {
            match want {
                Some(ms) => {
                    SetTimer(self.hwnd, TIMER_MEDIA, ms, None);
                }
                None => {
                    let _ = KillTimer(self.hwnd, TIMER_MEDIA);
                }
            }
        }
        self.media_timer = want;
    }

    pub(super) fn on_anim_timer(&mut self) {
        if !self.anim_timer.is_some_and(|(_, periodic)| periodic) {
            // One-shot (deadline or retry): stop it; frame() re-arms as needed.
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_ANIM);
            }
            self.anim_timer = None;
            self.retry_ms = None;
        }
        self.frame();
    }
}
