//! Pill content providers. The module with the highest `priority()` owns the pill.

pub mod alarm;
pub mod claude;
pub mod clock;
pub mod hardware;
pub mod media;
pub mod notify;
pub mod settings;
pub mod todo;

use std::time::Instant;

use windows::Win32::Graphics::Direct2D::Common::D2D_POINT_2F;

use crate::layout::IslandState;
use crate::render::{Color, DrawCtx, Rect};

pub type Point = D2D_POINT_2F;

/// Draws the page icon of the module with the given id in a rect.
/// Draws a module's page icon by id: in `color`, or in the module's own
/// hue at `color`'s alpha when the last argument is true.
pub type PageIcons<'a> = dyn Fn(&mut DrawCtx, &str, Rect, Color, bool) + 'a;

pub trait Module {
    fn id(&self) -> &'static str;
    /// Returns true when the module needs a redraw.
    fn tick(&mut self, now: Instant) -> bool;
    /// None = does not want the pill right now.
    fn priority(&self) -> Option<u8>;
    /// Desired Compact content width in DIPs (clamped by the layout).
    /// Whether the module wants to show its Compact content while the pill
    /// rests (not hovered). When false, a lower-priority module takes the
    /// resting Compact pill; this module still owns Expanded.
    fn rests_compact(&self) -> bool {
        true
    }
    fn compact_width(&self, ctx: &mut DrawCtx) -> f32;
    /// Expanded content width in DIPs (the music player's lyrics mode is wider).
    fn expanded_width(&self) -> f32 {
        crate::layout::target_size(IslandState::Expanded, 0.0).0
    }
    fn draw_compact(&self, ctx: &mut DrawCtx, rect: Rect);
    fn draw_expanded(&self, ctx: &mut DrawCtx, rect: Rect);
    /// Content of the big settings panel (`IslandState::Panel`); only the
    /// settings module has one. `icons` draws another module's page icon
    /// (by module id) where the panel lists the pages.
    fn draw_panel(&self, _ctx: &mut DrawCtx, _rect: Rect, _icons: &PageIcons) {}
    /// The page icon's own colour (the indicator, headers, page order).
    fn icon_hue(&self) -> Color {
        crate::theme::FG
    }
    /// `icon_hue` at alpha `a`.
    fn hued(&self, a: f32) -> Color {
        Color { a, ..self.icon_hue() }
    }
    /// Small icon for this module's page, drawn inside `r` (a 20 DIP
    /// square) in `color`: its own hue (`hued`) or plain (settings list).
    fn draw_icon(&self, ctx: &mut DrawCtx, r: Rect, color: Color) {
        let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        ctx.fill_pill(crate::render::rect(cx - 3.0, cy - 3.0, 6.0, 6.0), 3.0, color, 1.0);
    }
    /// Told before each once-a-second tick whether the pill is Expanded,
    /// for modules that only work while it is open.
    fn set_expanded(&mut self, _expanded: bool) {}
    /// Click while Expanded, in window DIPs. Returns true if handled.
    fn on_click(&mut self, p: Point) -> bool;
    /// Button down while Expanded, in window DIPs. Returns true to start a
    /// drag: the App then sends `on_drag` moves and `on_release` (instead of
    /// `on_click`), or `cancel_drag` if the drag is cut short.
    fn on_press(&mut self, _p: Point) -> bool {
        false
    }
    fn on_drag(&mut self, _p: Point) {}
    fn on_release(&mut self, _p: Point) {}
    fn cancel_drag(&mut self) {}
}

/// The Expanded content area in window DIPs.
pub fn expanded_area() -> Rect {
    let (w, _, _) = crate::layout::target_size(IslandState::Expanded, 0.0);
    crate::render::rect((crate::layout::WINDOW_W - w) / 2.0, 0.0, w, crate::layout::EXPANDED_CONTENT_H)
}

/// Index of the module that owns the pill in `state`: highest priority,
/// earliest on ties. In Compact, modules that don't rest there are skipped.
pub fn active(modules: &[Box<dyn Module>], state: IslandState) -> Option<usize> {
    let mut best: Option<(usize, u8)> = None;
    for (i, m) in modules.iter().enumerate() {
        if state == IslandState::Compact && !m.rests_compact() {
            continue;
        }
        if let Some(p) = m.priority() {
            if best.is_none_or(|(_, bp)| p > bp) {
                best = Some((i, p));
            }
        }
    }
    best.map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::IslandState::*;

    struct Fake(Option<u8>, bool);

    impl Module for Fake {
        fn id(&self) -> &'static str {
            "fake"
        }
        fn tick(&mut self, _: Instant) -> bool {
            false
        }
        fn priority(&self) -> Option<u8> {
            self.0
        }
        fn rests_compact(&self) -> bool {
            self.1
        }
        fn compact_width(&self, _: &mut DrawCtx) -> f32 {
            0.0
        }
        fn draw_compact(&self, _: &mut DrawCtx, _: Rect) {}
        fn draw_expanded(&self, _: &mut DrawCtx, _: Rect) {}
        fn on_click(&mut self, _: Point) -> bool {
            false
        }
    }

    fn mods(v: &[(Option<u8>, bool)]) -> Vec<Box<dyn Module>> {
        v.iter().map(|&(p, c)| Box::new(Fake(p, c)) as Box<dyn Module>).collect()
    }

    #[test]
    fn highest_priority_wins_earliest_on_ties() {
        let m = mods(&[(Some(0), true), (Some(10), true), (Some(10), true), (None, true)]);
        assert_eq!(active(&m, Expanded), Some(1));
        assert_eq!(active(&mods(&[(None, true)]), Expanded), None);
    }

    #[test]
    fn compact_skips_modules_that_do_not_rest_there() {
        // Media (10) with nothing to show at rest: the clock keeps Compact,
        // but hovering still opens the media player.
        let m = mods(&[(Some(0), true), (Some(10), false)]);
        assert_eq!(active(&m, Compact), Some(0));
        assert_eq!(active(&m, Expanded), Some(1));
        assert_eq!(active(&m, Minimal), Some(1));
        let m = mods(&[(Some(0), true), (Some(10), true)]);
        assert_eq!(active(&m, Compact), Some(1));
    }
}
