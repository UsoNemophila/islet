//! Composes one frame of the island: shadow, pill, and the active module's content.

use crate::layout::{target_size, IslandState, Style, EXPANDED_CONTENT_H, WINDOW_W};
use crate::pages;
use crate::modules::Module;
use crate::render::{rect, rgb, Color, DrawCtx, Island, Rect};

const BG: Color = rgb(0x000000, 1.0);
const STROKE: Color = rgb(0xFFFFFF, 0.09);

/// Largest radius of the concave flares joining the sides to the top edge.
pub const FLARE: f32 = 8.0;

/// (corner radius, flare radius) for a `w` x `h` island. A notch hangs from
/// the top edge: the radius fits the width and height, and the flare takes
/// at most what is left of the side above the bottom corner. A capsule has
/// no flare and rounds all four corners, so the radius fits half the height.
pub fn island_outline(w: f32, h: f32, radius: f32, style: Style) -> (f32, f32) {
    match style {
        Style::Notch => {
            let r = radius.min(w / 2.0).min(h).max(0.0);
            (r, FLARE.min(h - r).max(0.0))
        }
        Style::Capsule => (radius.min(w / 2.0).min(h / 2.0).max(0.0), 0.0),
    }
}

fn island(x: f32, w: f32, h: f32, radius: f32, style: Style) -> Island {
    let (r, flare) = island_outline(w, h, radius, style);
    Island { x, w, h, r, flare, capsule: style == Style::Capsule }
}

pub fn has_content(s: IslandState) -> bool {
    matches!(s, IslandState::Compact | IslandState::Expanded | IslandState::Panel)
}

/// Content opacity at or below which the old content is swapped out.
pub const CONTENT_SWAP_AT: f32 = 0.05;

/// What the content cross-fade should do this frame.
#[derive(Debug, PartialEq, Eq)]
pub enum Fade {
    /// The wanted content is the one shown: fade it (back) in.
    Hold,
    /// Fade the shown content out first.
    FadeOut,
    /// Switch to the wanted content and fade it in from 0.
    Swap,
}

/// `want` and `shown` are (island state, owning module index). Content
/// that is visible fades out before anything else is drawn, so a module
/// that just took over (e.g. the clock when the media session ends) never
/// flashes inside the old shape while it shrinks.
pub fn content_fade(
    want: (IslandState, Option<usize>),
    shown: (IslandState, Option<usize>),
    content: f32,
) -> Fade {
    if want == shown {
        Fade::Hold
    } else if !has_content(shown.0) || content <= CONTENT_SWAP_AT {
        Fade::Swap
    } else {
        Fade::FadeOut
    }
}

fn smoothstep(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Snapshot of the animated values for one frame (DIPs, opacities 0..1).
pub struct Scene {
    pub w: f32,
    pub h: f32,
    pub radius: f32,
    pub opacity: f32,
    pub content: f32,
    pub content_state: IslandState,
    pub compact_w: f32,
    /// Expanded content width of the module on show.
    pub expanded_w: f32,
    /// Horizontal offset of the content (page slide), DIPs.
    pub slide: f32,
    /// Size of the settings panel shown in `IslandState::Panel`.
    pub panel: (f32, f32),
    pub style: Style,
}

/// The page indicator for one frame.
pub struct Indicator<'a> {
    /// Page modules, in indicator order.
    pub pages: Vec<&'a dyn Module>,
    /// Every module (for the icons the settings panel lists).
    pub all: Vec<&'a dyn Module>,
    /// Animated current position and openness (0 dots, 1 chips).
    pub pos: f32,
    pub open: f32,
}

/// How much of `state`'s content may show at the current size: content
/// appears only once the pill is close to that state's size, so text never
/// overflows mid-animation.
fn size_gate(state: IslandState, w: f32, h: f32, tw: f32, th: f32) -> f32 {
    match state {
        IslandState::Compact => smoothstep((h - 24.0) / 8.0) * smoothstep((w - 0.8 * tw) / (0.2 * tw)),
        IslandState::Expanded => smoothstep((h - 100.0) / 40.0) * smoothstep((w - (tw - 80.0)) / 80.0),
        IslandState::Panel => smoothstep((h - (th - 40.0)) / 40.0) * smoothstep((w - (tw - 60.0)) / 60.0),
        _ => 0.0,
    }
}

/// Shadow strength from the pill height: 0 at Compact height (32) and below,
/// so Minimal/Compact keep every non-pill pixel at alpha 0 (click-through);
/// full at Expanded height.
fn shadow_strength(h: f32) -> f32 {
    smoothstep((h - 40.0) / 100.0)
}

pub fn draw(ctx: &mut DrawCtx, s: &Scene, module: Option<&dyn Module>, ind: Option<&Indicator>) {
    if s.opacity <= 0.001 {
        return;
    }
    let faded = s.opacity < 0.999;
    if faded {
        ctx.push_opacity(s.opacity);
    }
    let x = (WINDOW_W - s.w) / 2.0;
    let shape = island(x, s.w, s.h, s.radius, s.style);

    // Soft shadow (Expanded only): stacked low-alpha islands, grown downward.
    let k = shadow_strength(s.h);
    if k > 0.0 {
        const STEPS: usize = 6;
        const SPREAD: f32 = 10.0;
        for i in (1..=STEPS).rev() {
            let d = SPREAD * i as f32 / STEPS as f32;
            let grown = island(x - d, s.w + 2.0 * d, s.h + 1.5 * d, s.radius + d, s.style);
            ctx.fill_island(grown, rgb(0x000000, 0.075 * k), 1.0);
        }
    }

    // A notch hangs from the top edge (no rim along the top); a capsule's
    // rim goes all the way round.
    ctx.fill_island(shape, BG, 1.0);
    ctx.stroke_island(shape, 1.0, STROKE, 1.0);

    if let Some(m) = module.filter(|_| has_content(s.content_state)) {
        let (tw, th) = match s.content_state {
            IslandState::Panel => s.panel,
            IslandState::Expanded => (s.expanded_w, target_size(IslandState::Expanded, 0.0).1),
            st => {
                let (tw, th, _) = target_size(st, s.compact_w);
                (tw, th)
            }
        };
        let alpha = s.content * size_gate(s.content_state, s.w, s.h, tw, th);
        if alpha > 0.01 {
            // Lay content out at the target size so it never reflows; the
            // pill clip reveals it as the shape grows.
            let h = if s.content_state == IslandState::Expanded { EXPANDED_CONTENT_H } else { th };
            let area = rect((WINDOW_W - tw) / 2.0, 0.0, tw, h);
            ctx.push_clip_island(shape);
            ctx.push_opacity(alpha * (1.0 - s.slide.abs() / 60.0).clamp(0.0, 1.0));
            ctx.push_translate(s.slide);
            match s.content_state {
                IslandState::Compact => m.draw_compact(ctx, area),
                IslandState::Panel => {
                    let all = ind.map(|i| i.all.as_slice()).unwrap_or_default();
                    let icons = |ctx: &mut DrawCtx, id: &str, r: Rect, c: Color, own: bool| {
                        if let Some(m) = all.iter().find(|m| m.id() == id) {
                            m.draw_icon(ctx, r, if own { m.hued(c.a) } else { c });
                        }
                    };
                    m.draw_panel(ctx, area, &icons)
                }
                _ => m.draw_expanded(ctx, area),
            }
            ctx.pop_translate();
            ctx.pop();
            ctx.pop();
        }
    }

    // Page indicator under Expanded content (only with two pages or more).
    if let Some(ind) = ind.filter(|i| i.pages.len() > 1 && s.content_state == IslandState::Expanded) {
        let alpha = size_gate(IslandState::Expanded, s.w, s.h, s.expanded_w, 160.0);
        if alpha > 0.01 {
            ctx.push_clip_island(shape);
            ctx.push_opacity(alpha);
            draw_indicator(ctx, ind);
            ctx.pop();
            ctx.pop();
        }
    }

    if faded {
        ctx.pop();
    }
}

fn draw_indicator(ctx: &mut DrawCtx, ind: &Indicator) {
    let items = pages::indicator(ind.pages.len(), ind.pos, ind.open, WINDOW_W / 2.0);
    // Closed: solid dots, a capsule for the current page.
    let dot_alpha = 1.0 - ind.open;
    if dot_alpha > 0.01 {
        for (i, r) in items.iter().enumerate() {
            // 1 on the current page, fading to 0 one page away.
            let on = (1.0 - (i as f32 - ind.pos).abs()).clamp(0.0, 1.0);
            let h = r.bottom - r.top;
            ctx.fill_pill(*r, h / 2.0, rgb(0xFFFFFF, (0.35 + 0.65 * on) * dot_alpha), 1.0);
        }
    }
    // Open: every icon in one shared capsule, a soft highlight behind the
    // current one.
    let open = ind.open;
    if open > 0.01 {
        if let (Some(t), Some(hl)) = (pages::tray(&items), pages::highlight(&items, ind.pos)) {
            ctx.fill_pill(t, (t.bottom - t.top) / 2.0, rgb(0xFFFFFF, 0.10 * open), 1.0);
            ctx.fill_pill(hl, (hl.bottom - hl.top) / 2.0, rgb(0xFFFFFF, 0.16 * open), 1.0);
        }
        if open > 0.6 {
            let a = ((open - 0.6) / 0.4).clamp(0.0, 1.0);
            for (i, (r, m)) in items.iter().zip(&ind.pages).enumerate() {
                let on = (1.0 - (i as f32 - ind.pos).abs()).clamp(0.0, 1.0);
                m.draw_icon(ctx, *r, m.hued((0.55 + 0.45 * on) * a));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use IslandState::*;

    const CLOCK: Option<usize> = Some(0);
    const MEDIA: Option<usize> = Some(1);

    #[test]
    fn island_outline_fits_the_shape() {
        use crate::layout::Style::Notch;
        // Compact / Expanded: full bottom radius, flare at its maximum.
        assert_eq!(island_outline(200.0, 32.0, 16.0, Notch), (16.0, FLARE));
        assert_eq!(island_outline(400.0, 140.0, 28.0, Notch), (28.0, FLARE));
        // Minimal (120x6, r 3): the flare shrinks to what is left of the side.
        assert_eq!(island_outline(120.0, 6.0, 3.0, Notch), (3.0, 3.0));
        // Radius never exceeds half the width or the height.
        assert_eq!(island_outline(10.0, 40.0, 16.0, Notch), (5.0, FLARE));
        assert_eq!(island_outline(100.0, 4.0, 16.0, Notch), (4.0, 0.0));
        // Degenerate sizes stay non-negative.
        assert_eq!(island_outline(0.0, 0.0, 3.0, Notch), (0.0, 0.0));
    }

    #[test]
    fn capsule_outline_has_no_flare_and_round_corners() {
        use crate::layout::Style::Capsule;
        assert_eq!(island_outline(200.0, 32.0, 16.0, Capsule), (16.0, 0.0));
        assert_eq!(island_outline(400.0, 140.0, 28.0, Capsule), (28.0, 0.0));
        assert_eq!(island_outline(120.0, 6.0, 3.0, Capsule), (3.0, 0.0));
        // Radius never exceeds half the width or half the height (top corners too).
        assert_eq!(island_outline(100.0, 20.0, 16.0, Capsule), (10.0, 0.0));
        assert_eq!(island_outline(0.0, 0.0, 3.0, Capsule), (0.0, 0.0));
    }

    #[test]
    fn same_content_holds() {
        assert_eq!(content_fade((Compact, MEDIA), (Compact, MEDIA), 0.5), Fade::Hold);
    }

    #[test]
    fn leaving_content_fades_out_before_swapping() {
        // The session ends while Compact: the pill shrinks to Minimal and the
        // clock takes over, but the media content fades out first (the
        // clock must not flash mid-shrink).
        assert_eq!(content_fade((Minimal, CLOCK), (Compact, MEDIA), 1.0), Fade::FadeOut);
        assert_eq!(content_fade((Minimal, CLOCK), (Compact, MEDIA), 0.04), Fade::Swap);
        // Same state, different owner (hovered when the session ends).
        assert_eq!(content_fade((Expanded, CLOCK), (Expanded, MEDIA), 0.8), Fade::FadeOut);
    }

    #[test]
    fn nothing_shown_swaps_at_once() {
        assert_eq!(content_fade((Compact, MEDIA), (Minimal, CLOCK), 1.0), Fade::Swap);
        assert_eq!(content_fade((Expanded, MEDIA), (Hidden, MEDIA), 1.0), Fade::Swap);
    }
}
