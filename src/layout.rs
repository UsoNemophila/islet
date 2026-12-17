use crate::hover::HoverLevel;

pub const WINDOW_W: f32 = 600.0;
/// Widest Compact pill (long lyric lines).
pub const COMPACT_MAX_W: f32 = 560.0;
/// Narrowest Compact pill: the time with the usage ring and equalizer fits.
pub const COMPACT_MIN_W: f32 = 140.0;
/// Expanded content height; the page indicator sits below it.
pub const EXPANDED_CONTENT_H: f32 = 140.0;
pub const WINDOW_H: f32 = 170.0;
/// The big settings panel (`IslandState::Panel`).
pub const PANEL_W: f32 = 560.0;
pub const PANEL_H: f32 = 346.0;
/// Window height while the panel is open or closing: the panel and its shadow.
pub const WINDOW_TALL_H: f32 = PANEL_H + 20.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IslandState {
    Hidden,
    Minimal,
    Compact,
    Expanded,
    /// The settings panel: a bigger island holding every setting.
    Panel,
}

/// How the island meets the top of the screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum Style {
    /// Flush with the top edge, flaring into it.
    #[default]
    Notch = 0,
    /// A free-floating pill just below the top edge.
    Capsule = 1,
}

impl Style {
    /// Anything but 1 is the notch (old or damaged configs).
    pub fn from_u8(v: u8) -> Style {
        if v == 1 { Style::Capsule } else { Style::Notch }
    }
}

/// How much the resting pill grows while the mouse is on it, before it
/// opens: a hint that it noticed.
pub const HOVER_GROW: f32 = 1.03;

/// A Compact pill `w` x `h`, grown a little while `hovered`.
pub fn hover_grow(w: f32, h: f32, hovered: bool) -> (f32, f32) {
    if hovered { (w * HOVER_GROW, h * HOVER_GROW) } else { (w, h) }
}

/// Gap between the top edge and the capsule, DIPs.
pub const CAPSULE_GAP: f32 = 6.0;

/// How far below the top edge the island is drawn, DIPs, for an island `h`
/// tall: the notch never moves; the capsule's Minimal line (6) hugs the top
/// edge and slides down to the gap as it grows into a pill (32).
pub fn capsule_top(style: Style, h: f32) -> f32 {
    match style {
        Style::Notch => 0.0,
        Style::Capsule => {
            let t = ((h - 6.0) / 26.0).clamp(0.0, 1.0);
            CAPSULE_GAP * t * t * (3.0 - 2.0 * t)
        }
    }
}

/// `(x, y)` (island coordinates: y = 0 is the island's top) is in the gap
/// right above `pill`, which is `top` below the screen edge. That strip is
/// left clear for clicks, so the cursor there is found by polling.
pub fn in_gap(x: f32, y: f32, pill: crate::render::Rect, top: f32) -> bool {
    top > 0.0 && y < 0.0 && y >= -top && x >= pill.left && x < pill.right
}

/// What one gap poll tells the hover, given whether the cursor is in the
/// gap now and was last time: inside on every tick in the gap (so a hover
/// that something else reset recovers), outside once on leaving it.
pub fn gap_hover(now: bool, was: bool) -> Option<bool> {
    match (now, was) {
        (true, _) => Some(true),
        (false, true) => Some(false),
        (false, false) => None,
    }
}

/// After a pause music stays "active" this long, so play/pause and track
/// skips don't bounce the resting pill between lyrics and the time.
pub const PAUSE_GRACE_MS: u64 = 5_000;

/// Whether music counts as active for the resting pill (lyrics, or the
/// equalizer next to the time): while playing, and for `PAUSE_GRACE_MS`
/// after it stopped playing (`paused_since_ms`).
pub fn resting_has_media(playing: bool, paused_since_ms: Option<u64>, now_ms: u64) -> bool {
    playing || paused_since_ms.is_some_and(|t| now_ms.saturating_sub(t) < PAUSE_GRACE_MS)
}

/// Next value of "paused since": set when playback stops, kept while
/// paused, cleared while playing or when there is no session.
pub fn paused_since(
    was_playing: bool,
    playing: bool,
    session: bool,
    since: Option<u64>,
    now_ms: u64,
) -> Option<u64> {
    match () {
        _ if !session || playing => None,
        _ if was_playing => Some(now_ms),
        _ => since,
    }
}

/// When the pause grace period ends, if it is still running at `now_ms`.
pub fn grace_deadline(playing: bool, paused_since_ms: Option<u64>, now_ms: u64) -> Option<u64> {
    paused_since_ms
        .filter(|_| !playing && resting_has_media(playing, paused_since_ms, now_ms))
        .map(|t| t + PAUSE_GRACE_MS)
}

/// The resting (not hovered) state: Compact (lyrics, or the time). The time
/// steps aside as the thin line while the pill covers something you click
/// (`blocked`); lyrics stay up. Always-minimal keeps the thin line.
pub fn resting_state(lyrics: bool, blocked: bool, always_minimal: bool) -> IslandState {
    if !always_minimal && (lyrics || !blocked) {
        IslandState::Compact
    } else {
        IslandState::Minimal
    }
}

/// The mouse raises the resting state: a peek shows Compact (the time, or
/// what already rests there), staying opens Expanded.
pub fn with_hover(rest: IslandState, level: HoverLevel) -> IslandState {
    match level {
        HoverLevel::Open => IslandState::Expanded,
        HoverLevel::Peek if rest == IslandState::Minimal => IslandState::Compact,
        _ => rest,
    }
}

/// Right after an input method switch the pill shows at least the time
/// pill (where the hint is drawn); Expanded and Hidden stay as they are.
pub fn with_ime_hint(hint: bool, wanted: IslandState) -> IslandState {
    match wanted {
        IslandState::Minimal if hint => IslandState::Compact,
        w => w,
    }
}

/// The settings panel stays open whatever the mouse does, until it is
/// closed; Hidden (fullscreen) still wins.
pub fn with_panel(panel: bool, wanted: IslandState) -> IslandState {
    match wanted {
        IslandState::Hidden => wanted,
        _ if panel => IslandState::Panel,
        _ => wanted,
    }
}

/// Returns (width, height, corner radius). Hidden uses Minimal's size;
/// the fade-out is handled by opacity.
pub fn target_size(state: IslandState, compact_content_w: f32) -> (f32, f32, f32) {
    match state {
        IslandState::Hidden | IslandState::Minimal => (120.0, 6.0, 3.0),
        IslandState::Compact => (compact_content_w.clamp(COMPACT_MIN_W, COMPACT_MAX_W), 32.0, 16.0),
        IslandState::Expanded => (400.0, EXPANDED_CONTENT_H + 20.0, 22.0),
        IslandState::Panel => (PANEL_W, PANEL_H, 22.0),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_hovered_pill_grows_a_little() {
        use super::{hover_grow, HOVER_GROW};
        assert_eq!(hover_grow(160.0, 32.0, false), (160.0, 32.0));
        let (w, h) = hover_grow(160.0, 32.0, true);
        assert_eq!((w, h), (160.0 * HOVER_GROW, 32.0 * HOVER_GROW));
        assert!(HOVER_GROW > 1.0 && HOVER_GROW <= 1.05, "a hint, not a jump");
    }

    #[test]
    fn capsule_floats_below_the_top_edge() {
        use super::{capsule_top, in_gap, Style};
        use crate::render::rect;
        // The notch never moves; the capsule floats once it is a pill, and
        // its Minimal line hugs the top edge.
        assert_eq!(capsule_top(Style::Notch, 32.0), 0.0);
        assert_eq!(capsule_top(Style::Capsule, 6.0), 0.0);
        assert_eq!(capsule_top(Style::Capsule, 0.0), 0.0);
        assert_eq!(capsule_top(Style::Capsule, 32.0), 6.0);
        assert_eq!(capsule_top(Style::Capsule, 160.0), 6.0);
        assert_eq!(capsule_top(Style::Capsule, 19.0), 3.0, "halfway");
        assert_eq!(Style::from_u8(1), Style::Capsule);
        assert_eq!(Style::from_u8(0), Style::Notch);
        assert_eq!(Style::from_u8(7), Style::Notch);
        assert_eq!(Style::default(), Style::Notch);
        // The gap above the pill counts as on it (island coordinates).
        let pill = rect(230.0, 0.0, 140.0, 32.0);
        assert!(in_gap(300.0, -6.0, pill, 6.0), "the very top edge");
        assert!(in_gap(300.0, -0.5, pill, 6.0));
        assert!(!in_gap(300.0, 1.0, pill, 6.0), "on the pill: mouse messages");
        assert!(!in_gap(300.0, -6.5, pill, 6.0), "off screen");
        assert!(!in_gap(229.0, -3.0, pill, 6.0), "beside the pill");
        assert!(!in_gap(370.0, -3.0, pill, 6.0));
        assert!(!in_gap(300.0, -3.0, pill, 0.0), "no gap, nothing to cover");
    }

    #[test]
    fn gap_hover_repeats_while_in_the_gap() {
        use super::gap_hover;
        // Every tick in the gap says "inside" again, so a hover that
        // something else reset (a parked popup, a released hold) recovers.
        assert_eq!(gap_hover(true, false), Some(true));
        assert_eq!(gap_hover(true, true), Some(true));
        // Leaving the gap says so once.
        assert_eq!(gap_hover(false, true), Some(false));
        assert_eq!(gap_hover(false, false), None);
    }

    use super::*;

    #[test]
    fn resting_media_only_while_playing_or_in_grace() {
        assert!(resting_has_media(true, None, 0));
        assert!(!resting_has_media(false, None, 10_000), "paused, never played here");
        assert!(resting_has_media(false, Some(1_000), 1_000));
        assert!(resting_has_media(false, Some(1_000), 1_000 + PAUSE_GRACE_MS - 1));
        assert!(!resting_has_media(false, Some(1_000), 1_000 + PAUSE_GRACE_MS));
        assert!(!resting_has_media(false, Some(1_000), 99_000));
        // A clock that went backwards still counts as within the grace period.
        assert!(resting_has_media(false, Some(5_000), 1_000));
        assert!(PAUSE_GRACE_MS >= 5_000);
    }

    #[test]
    fn pause_tracking() {
        // Playing -> paused starts the grace period now.
        assert_eq!(paused_since(true, false, true, None, 7), Some(7));
        // Still paused: keep the original start.
        assert_eq!(paused_since(false, false, true, Some(7), 9), Some(7));
        // Paused without having played (e.g. at startup): no grace.
        assert_eq!(paused_since(false, false, true, None, 9), None);
        // Playing again, or the session is gone: cleared.
        assert_eq!(paused_since(false, true, true, Some(7), 9), None);
        assert_eq!(paused_since(true, false, false, None, 9), None);
    }

    #[test]
    fn grace_deadline_only_while_grace_runs() {
        assert_eq!(grace_deadline(true, Some(1_000), 2_000), None);
        assert_eq!(grace_deadline(false, None, 2_000), None);
        assert_eq!(grace_deadline(false, Some(1_000), 2_000), Some(1_000 + PAUSE_GRACE_MS));
        assert_eq!(grace_deadline(false, Some(1_000), 1_000 + PAUSE_GRACE_MS), None);
    }

    #[test]
    fn resting_rules() {
        // (lyrics showing, blocked, always-minimal)
        // Compact by default; the time steps aside for a tab or search box
        // under it, lyrics stay up regardless.
        assert_eq!(resting_state(false, false, false), IslandState::Compact);
        assert_eq!(resting_state(false, true, false), IslandState::Minimal);
        assert_eq!(resting_state(true, true, false), IslandState::Compact);
        assert_eq!(resting_state(true, false, false), IslandState::Compact);
        assert_eq!(resting_state(false, false, true), IslandState::Minimal);
        assert_eq!(resting_state(true, false, true), IslandState::Minimal);
    }

    #[test]
    fn hover_levels_raise_the_resting_state() {
        use crate::hover::HoverLevel::*;
        use IslandState::*;
        assert_eq!(with_hover(Minimal, None), Minimal);
        assert_eq!(with_hover(Minimal, Peek), Compact);
        assert_eq!(with_hover(Compact, Peek), Compact);
        assert_eq!(with_hover(Minimal, Open), Expanded);
        assert_eq!(with_hover(Compact, Open), Expanded);
        assert_eq!(with_hover(Compact, None), Compact);
    }

    #[test]
    fn input_hint_raises_the_pill_to_compact_but_not_further() {
        use IslandState::*;
        assert_eq!(with_ime_hint(true, Minimal), Compact);
        assert_eq!(with_ime_hint(true, Compact), Compact);
        assert_eq!(with_ime_hint(true, Expanded), Expanded);
        assert_eq!(with_ime_hint(true, Hidden), Hidden);
        assert_eq!(with_ime_hint(false, Minimal), Minimal);
    }

    #[test]
    fn panel_holds_until_closed_but_fullscreen_hides_it() {
        use IslandState::*;
        for w in [Minimal, Compact, Expanded] {
            assert_eq!(with_panel(true, w), Panel);
            assert_eq!(with_panel(false, w), w);
        }
        assert_eq!(with_panel(true, Hidden), Hidden);
    }

    #[test]
    fn panel_size_fits_the_window() {
        let (w, h, _) = target_size(IslandState::Panel, 0.0);
        assert_eq!((w, h), (PANEL_W, PANEL_H));
        assert!(WINDOW_W >= PANEL_W + 2.0 * crate::scene::FLARE);
        assert!(WINDOW_TALL_H >= PANEL_H + 15.0, "room for the shadow");
        assert!(PANEL_H > target_size(IslandState::Expanded, 0.0).1);
    }

    #[test]
    fn compact_width_clamped() {
        assert_eq!(target_size(IslandState::Compact, 50.0).0, COMPACT_MIN_W);
        assert!(COMPACT_MIN_W <= 140.0, "the time pill stays narrow");
        assert!(COMPACT_MIN_W > 120.0, "wider than Minimal");
        assert_eq!(target_size(IslandState::Compact, 900.0).0, COMPACT_MAX_W);
        assert!(COMPACT_MAX_W >= 520.0, "long lyric lines fit");
        // The window holds the widest pill plus its top flares.
        assert!(WINDOW_W >= COMPACT_MAX_W + 2.0 * crate::scene::FLARE);
        assert_eq!(target_size(IslandState::Compact, 250.0).0, 250.0);
    }

    #[test]
    fn minimal_size() {
        assert_eq!(target_size(IslandState::Minimal, 0.0), (120.0, 6.0, 3.0));
        assert_eq!(target_size(IslandState::Hidden, 0.0), (120.0, 6.0, 3.0));
        assert_eq!(target_size(IslandState::Compact, 250.0).1, 32.0);
    }

    #[test]
    fn expanded_size() {
        // 140 of content plus a row for the page indicator.
        assert_eq!(target_size(IslandState::Expanded, 0.0), (400.0, 160.0, 22.0));
        assert_eq!(target_size(IslandState::Panel, 0.0).2, 22.0);
        assert_eq!(EXPANDED_CONTENT_H, 140.0);
        assert!(crate::pages::INDICATOR_Y > EXPANDED_CONTENT_H && crate::pages::INDICATOR_Y + crate::pages::CHIP / 2.0 <= 160.0);
    }
}
