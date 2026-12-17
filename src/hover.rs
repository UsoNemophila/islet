//! Mouse dwell over the pill, in stages: a quick pass does nothing, a short
//! dwell peeks (Compact: the time), staying longer opens it (Expanded).

/// Dwell before the pill peeks.
pub const PEEK_DELAY_MS: u64 = 120;
/// Default dwell (from entering) before the pill opens fully; the
/// settings window can change it (`Hover::set_open_delay`).
pub const DEFAULT_OPEN_DELAY_MS: u64 = 700;
/// After the mouse leaves, the pill stays this long before falling back.
pub const COLLAPSE_DELAY_MS: u64 = 400;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum HoverLevel {
    None,
    Peek,
    Open,
}

pub struct Hover {
    inside: bool,
    level: HoverLevel,
    peek_at: Option<u64>,
    open_at: Option<u64>,
    collapse_at: Option<u64>,
    /// Dwell (from entering) before the pill opens fully.
    open_delay: u64,
}

impl Hover {
    pub fn new(open_delay_ms: u64) -> Self {
        Hover { inside: false, level: HoverLevel::None, peek_at: None, open_at: None, collapse_at: None, open_delay: open_delay_ms }
    }

    /// Takes effect from the next time the mouse enters.
    pub fn set_open_delay(&mut self, ms: u64) {
        self.open_delay = ms;
    }

    /// Apply any deadline that has already passed.
    fn resolve(&mut self, now_ms: u64) {
        if self.peek_at.is_some_and(|t| now_ms >= t) {
            self.peek_at = None;
            self.level = self.level.max(HoverLevel::Peek);
        }
        if self.open_at.is_some_and(|t| now_ms >= t) {
            self.open_at = None;
            self.level = HoverLevel::Open;
        }
        if self.collapse_at.is_some_and(|t| now_ms >= t) {
            self.collapse_at = None;
            self.level = HoverLevel::None;
        }
    }

    pub fn mouse(&mut self, inside: bool, now_ms: u64) {
        self.resolve(now_ms);
        if inside == self.inside {
            return;
        }
        self.inside = inside;
        if inside {
            self.collapse_at = None;
            if self.level < HoverLevel::Peek {
                self.peek_at = Some(now_ms + PEEK_DELAY_MS);
            }
            if self.level < HoverLevel::Open {
                self.open_at = Some(now_ms + self.open_delay);
            }
        } else {
            self.peek_at = None;
            self.open_at = None;
            if self.level > HoverLevel::None {
                self.collapse_at = Some(now_ms + COLLAPSE_DELAY_MS);
            }
        }
    }

    /// Something held the pill open regardless of the mouse (the todo
    /// input) and let go: carry on as if it had been opened by hovering,
    /// with the mouse `inside` or not.
    pub fn release_open(&mut self, inside: bool, now_ms: u64) {
        self.inside = inside;
        self.level = HoverLevel::Open;
        self.peek_at = None;
        self.open_at = None;
        self.collapse_at = (!inside).then_some(now_ms + COLLAPSE_DELAY_MS);
    }

    /// Close at once (a click dismissed what the pill showed). The mouse
    /// may still be on it: the pill opens again only after it leaves and
    /// comes back.
    pub fn close_now(&mut self) {
        self.level = HoverLevel::None;
        self.peek_at = None;
        self.open_at = None;
        self.collapse_at = None;
    }

    /// Open with the mouse on the pill and not on its way out: what it
    /// shows is being looked at.
    pub fn settled_open(&self) -> bool {
        self.inside && self.level == HoverLevel::Open && self.collapse_at.is_none()
    }

    pub fn level(&mut self, now_ms: u64) -> HoverLevel {
        self.resolve(now_ms);
        self.level
    }

    /// The mouse is away and nothing is pending.
    pub fn idle(&self) -> bool {
        !self.inside && self.level == HoverLevel::None && self.next_deadline().is_none()
    }

    pub fn next_deadline(&self) -> Option<u64> {
        [self.peek_at, self.open_at, self.collapse_at].into_iter().flatten().min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use HoverLevel::*;

    #[test]
    fn settled_open_only_while_the_mouse_stays() {
        let mut h = Hover::new(700);
        assert!(!h.settled_open());
        h.mouse(true, 0);
        h.level(700);
        assert!(h.settled_open());
        // Leaving: still Open for the collapse delay, but no longer looked at.
        h.mouse(false, 1000);
        assert_eq!(h.level(1001), Open);
        assert!(!h.settled_open());
        h.release_open(false, 2000);
        assert!(!h.settled_open());
    }

    #[test]
    fn close_now_stays_closed_until_reentered() {
        let mut h = Hover::new(700);
        h.mouse(true, 0);
        assert_eq!(h.level(1000), Open);
        h.close_now();
        assert_eq!(h.level(2000), None);
        h.mouse(true, 2100); // still inside: nothing changes
        assert_eq!(h.level(5000), None);
        h.mouse(false, 5000);
        h.mouse(true, 5100);
        assert_eq!(h.level(5100 + 700), Open);
    }

    #[test]
    fn dwell_peeks_then_opens() {
        let mut h = Hover::new(DEFAULT_OPEN_DELAY_MS);
        h.mouse(true, 0);
        assert_eq!(h.level(PEEK_DELAY_MS - 1), None);
        assert_eq!(h.level(PEEK_DELAY_MS), Peek);
        assert_eq!(h.level(DEFAULT_OPEN_DELAY_MS - 1), Peek);
        assert_eq!(h.level(DEFAULT_OPEN_DELAY_MS), Open);
        assert!(PEEK_DELAY_MS < DEFAULT_OPEN_DELAY_MS);
    }

    #[test]
    fn quick_pass_does_nothing() {
        let mut h = Hover::new(DEFAULT_OPEN_DELAY_MS);
        h.mouse(true, 0);
        h.mouse(false, 50);
        assert_eq!(h.level(2000), None);
        assert_eq!(h.next_deadline(), Option::None);
    }

    #[test]
    fn leaving_a_peek_falls_back_without_opening() {
        let mut h = Hover::new(DEFAULT_OPEN_DELAY_MS);
        h.mouse(true, 0);
        assert_eq!(h.level(300), Peek);
        h.mouse(false, 300);
        assert_eq!(h.level(300 + COLLAPSE_DELAY_MS - 1), Peek);
        assert_eq!(h.level(300 + COLLAPSE_DELAY_MS), None);
        assert_eq!(h.level(5000), None, "never opened");
    }

    #[test]
    fn collapses_after_delay() {
        let mut h = Hover::new(DEFAULT_OPEN_DELAY_MS);
        h.mouse(true, 0);
        assert_eq!(h.level(DEFAULT_OPEN_DELAY_MS), Open);
        h.mouse(false, 1000);
        assert_eq!(h.level(1000 + COLLAPSE_DELAY_MS - 1), Open);
        assert_eq!(h.level(1000 + COLLAPSE_DELAY_MS), None);
    }

    #[test]
    fn reenter_cancels_collapse_and_keeps_dwelling() {
        let mut h = Hover::new(DEFAULT_OPEN_DELAY_MS);
        h.mouse(true, 0);
        assert_eq!(h.level(DEFAULT_OPEN_DELAY_MS), Open);
        h.mouse(false, 1000);
        h.mouse(true, 1200);
        assert_eq!(h.level(3000), Open);
        // Re-entering a peek continues to open after a fresh dwell.
        let mut h = Hover::new(DEFAULT_OPEN_DELAY_MS);
        h.mouse(true, 0);
        h.mouse(false, 200);
        h.mouse(true, 300);
        assert_eq!(h.level(300 + DEFAULT_OPEN_DELAY_MS - 1), Peek);
        assert_eq!(h.level(300 + DEFAULT_OPEN_DELAY_MS), Open);
    }

    #[test]
    fn idle_only_with_the_mouse_away_and_settled() {
        let mut h = Hover::new(DEFAULT_OPEN_DELAY_MS);
        assert!(h.idle());
        h.mouse(true, 0);
        assert!(!h.idle());
        h.mouse(false, 50);
        assert!(h.idle(), "quick pass leaves nothing pending");
        h.mouse(true, 100);
        h.level(100 + PEEK_DELAY_MS);
        h.mouse(false, 400);
        assert!(!h.idle(), "collapse pending");
        h.level(400 + COLLAPSE_DELAY_MS);
        assert!(h.idle());
    }

    #[test]
    fn release_keeps_it_open_where_the_mouse_is() {
        // Held open (e.g. by the todo input) after the mouse left long ago.
        let mut h = Hover::new(DEFAULT_OPEN_DELAY_MS);
        h.mouse(true, 0);
        h.level(DEFAULT_OPEN_DELAY_MS);
        h.mouse(false, 1000);
        assert_eq!(h.level(9000), None);
        // Released with the mouse on the pill: stays open, no dwell.
        h.release_open(true, 9000);
        assert_eq!(h.level(20_000), Open);
        // Released with the mouse away: the usual collapse delay.
        let mut h = Hover::new(DEFAULT_OPEN_DELAY_MS);
        h.release_open(false, 100);
        assert_eq!(h.level(100 + COLLAPSE_DELAY_MS - 1), Open);
        assert_eq!(h.level(100 + COLLAPSE_DELAY_MS), None);
    }

    #[test]
    fn next_deadline_is_the_earliest_pending() {
        let mut h = Hover::new(DEFAULT_OPEN_DELAY_MS);
        assert_eq!(h.next_deadline(), Option::None);
        h.mouse(true, 0);
        assert_eq!(h.next_deadline(), Some(PEEK_DELAY_MS));
        h.level(PEEK_DELAY_MS);
        assert_eq!(h.next_deadline(), Some(DEFAULT_OPEN_DELAY_MS));
        h.level(DEFAULT_OPEN_DELAY_MS);
        assert_eq!(h.next_deadline(), Option::None);
    }

    #[test]
    fn open_delay_is_configurable() {
        let mut h = Hover::new(300);
        h.mouse(true, 0);
        assert_eq!(h.level(PEEK_DELAY_MS), Peek);
        assert_eq!(h.level(299), Peek);
        assert_eq!(h.level(300), Open);
        let mut h = Hover::new(1500);
        h.set_open_delay(200);
        h.mouse(true, 0);
        assert_eq!(h.level(200), Open);
    }
}
