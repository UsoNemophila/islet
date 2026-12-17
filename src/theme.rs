//! The island's shared palette: soft white text in three levels on black.
//! Page icons keep their own colours; everything else uses these.

use crate::render::{rgb, Color};

/// Text white, a touch below pure white so it doesn't glare.
const FG_HEX: u32 = 0xE9E9EA;
/// Main text.
pub const FG: Color = rgb(FG_HEX, 1.0);
/// Secondary text (artist, labels, small clock).
pub const FG2: Color = rgb(FG_HEX, 0.54);
/// Tertiary text (album, hints, empty states).
pub const FG3: Color = rgb(FG_HEX, 0.32);
/// The settings panel reads closer than the island, so its lower two
/// levels are a little brighter: still three levels, used the same way
/// on every section.
pub const PANEL_FG2: Color = rgb(FG_HEX, 0.64);
pub const PANEL_FG3: Color = rgb(FG_HEX, 0.42);
/// Progress and usage tracks.
pub const TRACK: Color = rgb(0xFFFFFF, 0.14);
/// Round button backgrounds (＋, chips).
pub const CHIP: Color = rgb(0xFFFFFF, 0.10);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_levels_of_one_white() {
        assert!(FG.a > FG2.a && FG2.a > FG3.a);
        assert_eq!((FG.r, FG.g, FG.b), (FG2.r, FG2.g, FG2.b));
        assert!(FG.r < 1.0, "softer than pure white");
        assert!(FG.a > PANEL_FG2.a && PANEL_FG2.a > PANEL_FG3.a);
        assert!(PANEL_FG2.a > FG2.a && PANEL_FG3.a > FG3.a, "the panel's levels a touch brighter");
    }
}
