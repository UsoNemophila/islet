use std::sync::OnceLock;
use std::time::Instant;

static EPOCH: OnceLock<Instant> = OnceLock::new();

/// Process-wide monotonic clock in ms, shared by the UI and the media thread
/// so `Timeline::updated_at_ms` and frame times are on the same scale.
pub fn mono_ms() -> u64 {
    EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Playback position snapshot, extrapolated between media-session updates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timeline {
    pub position_ms: u64,
    pub end_ms: Option<u64>,
    pub updated_at_ms: u64,
    pub playing: bool,
}

impl Timeline {
    pub fn current(&self, now_ms: u64) -> u64 {
        if !self.playing {
            return self.position_ms;
        }
        let pos = self.position_ms + now_ms.saturating_sub(self.updated_at_ms);
        match self.end_ms {
            Some(end) => pos.min(end),
            None => pos,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tl(pos: u64, end: Option<u64>, updated: u64, playing: bool) -> Timeline {
        Timeline { position_ms: pos, end_ms: end, updated_at_ms: updated, playing }
    }

    #[test]
    fn paused_returns_position() {
        let t = tl(1000, None, 10_000, false);
        assert_eq!(t.current(0), 1000);
        assert_eq!(t.current(99_999), 1000);
    }

    #[test]
    fn playing_extrapolates() {
        assert_eq!(tl(1000, None, 10_000, true).current(12_500), 3500);
    }

    #[test]
    fn clamps_to_end() {
        assert_eq!(tl(1000, Some(3000), 10_000, true).current(20_000), 3000);
    }

    #[test]
    fn timeline_without_end_time_is_unclamped_but_nonnegative() {
        let t = tl(1000, None, 10_000, true);
        assert_eq!(t.current(5_000), 1000);
        assert_eq!(t.current(1_000_000), 991_000);
    }
}
