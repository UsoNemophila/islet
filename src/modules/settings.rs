//! Settings: the gear page and the settings panel. The gear page is a
//! card; a click on it grows the island into the panel: a list of sections on the
//! left (一般 and each page), the selected one's settings on the right.
//! This module only draws; the App owns the panel's input and keeps the
//! view fresh.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use super::{Module, PageIcons, Point};
use crate::render::{rect, rgb, Align, Color, DrawCtx, Rect, WEIGHT_BOLD, WEIGHT_MEDIUM, WEIGHT_REGULAR, WEIGHT_SEMIBOLD};
use crate::settings_items::{Item, Kind, Values};
use crate::settings_layout::{self as lay, Block, Scope};

// Text in the panel: three levels (`theme`), the same on every section.
use crate::theme::{FG as WHITE, PANEL_FG2 as FG2, PANEL_FG3 as FG3};
pub(crate) const SWITCH_W: f32 = 30.0;
const SWITCH_H: f32 = 16.0;
const KNOB: f32 = 12.0;
const CHIP_SIZE: f32 = 12.0;

/// What the panels show; the App keeps it fresh.
pub struct SettingsView {
    /// None until the App first fills it in.
    pub values: Option<Values>,
    /// The section selected in the list.
    pub scope: Scope,
    /// How far its content is scrolled (DIP).
    pub scroll: f32,
    /// A page-order row being dragged: its index and where its top is.
    pub order_drag: Option<(usize, f32)>,
}

impl Default for SettingsView {
    fn default() -> Self {
        SettingsView { values: None, scope: Scope::General, scroll: 0.0, order_drag: None }
    }
}

pub struct SettingsModule {
    view: Rc<RefCell<SettingsView>>,
}

impl SettingsModule {
    pub fn new(view: Rc<RefCell<SettingsView>>) -> Self {
        SettingsModule { view }
    }
}

/// A pill switch: on is a white track with a dark knob at the right.
pub(crate) fn draw_switch(ctx: &mut DrawCtx, x: f32, cy: f32, on: bool) {
    let track = rect(x, cy - SWITCH_H / 2.0, SWITCH_W, SWITCH_H);
    let inset = (SWITCH_H - KNOB) / 2.0;
    let (track_c, knob_c, kx) = if on {
        (rgb(0xFFFFFF, 0.92), rgb(0x0B0B0F, 1.0), x + SWITCH_W - inset - KNOB)
    } else {
        (rgb(0xFFFFFF, 0.16), rgb(0xFFFFFF, 0.55), x + inset)
    };
    ctx.fill_pill(track, SWITCH_H / 2.0, track_c, 1.0);
    ctx.fill_pill(rect(kx, cy - KNOB / 2.0, KNOB, KNOB), KNOB / 2.0, knob_c, 1.0);
}

/// A gear: a ring with eight teeth, centred in `r`.
pub(crate) fn draw_gear(ctx: &mut DrawCtx, r: Rect, color: Color) {
    draw_gear_at(ctx, r, color, 1.0);
}

/// `draw_gear` `k` times as big.
fn draw_gear_at(ctx: &mut DrawCtx, r: Rect, color: Color, k: f32) {
    let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    let ring = 4.6 * k;
    ctx.stroke_pill(rect(cx - ring, cy - ring, 2.0 * ring, 2.0 * ring), ring, 2.2 * k, color, 1.0);
    // Eight square teeth from radius 3.8 to 7, 2.8 wide.
    let (r0, r1, hw) = (3.8 * k, 7.0 * k, 1.4 * k);
    for i in 0..8 {
        let (s, c) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
        let pt = |rad: f32, side: f32| (cx + c * rad - s * side, cy + s * rad + c * side);
        ctx.fill_polygon(&[pt(r0, -hw), pt(r1, -hw), pt(r1, hw), pt(r0, hw)], 0.0, color, 1.0);
    }
}

/// A chip (a choice or a button) ending at `right`.
fn draw_chip(ctx: &mut DrawCtx, s: &str, right: f32, cy: f32) {
    draw_chip_in(ctx, s, right, cy, rgb(0xFFFFFF, 0.12), WHITE);
}

fn draw_chip_in(ctx: &mut DrawCtx, s: &str, right: f32, cy: f32, fill: Color, ink: Color) {
    let w = ctx.measure(s, CHIP_SIZE, WEIGHT_MEDIUM) + 22.0;
    let chip = rect(right - w, cy - 12.0, w, 24.0);
    ctx.fill_pill(chip, 12.0, fill, 1.0);
    ctx.text(s, chip, CHIP_SIZE, WEIGHT_MEDIUM, ink, Align::Center);
}

/// A shortcut's row: its name, and its chip as `KeyChip` says.
fn draw_key_row(ctx: &mut DrawCtx, row: Rect, a: crate::hotkeys::Action, v: &Values) {
    use crate::settings_items::ChipState;
    let h = row.bottom - row.top;
    ctx.text(a.label(), rect(row.left, row.top, 220.0, h), 13.0, WEIGHT_MEDIUM, WHITE, Align::Left);
    let i = crate::hotkeys::ACTIONS.iter().position(|&x| x == a).unwrap_or(0);
    let Some(chip) = v.hotkey_chips.get(i) else { return };
    let (fill, ink) = match chip.state {
        ChipState::Normal => (rgb(0xFFFFFF, 0.12), WHITE),
        ChipState::Unset => (rgb(0xFFFFFF, 0.08), FG3),
        ChipState::Taken => (rgb(0xFFFFFF, 0.12), rgb(0xFF6B6B, 1.0)),
        ChipState::Recording => (rgb(0xFFFFFF, 0.30), WHITE),
    };
    draw_chip_in(ctx, &chip.text, row.right, (row.top + row.bottom) / 2.0, fill, ink);
}

/// The settings panel, laid out in `settings_layout`.
pub fn draw_panel(ctx: &mut DrawCtx, v: &Values, view: &SettingsView, icons: &PageIcons) {
    let scope = view.scope;
    let a = lay::area();
    // Heading: the section, after a small light 「分頁 ›」 for a page.
    let h = lay::heading_rect();
    let mut x = h.left;
    if lay::is_page(scope) {
        let crumb = format!("{} ›", lay::pages_header());
        x += ctx.text(&crumb, Rect { left: x, top: h.top + 2.0, ..h }, 12.0, WEIGHT_REGULAR, FG3, Align::Left) + 6.0;
    }
    ctx.text(lay::section_label(scope), Rect { left: x, ..h }, 16.0, WEIGHT_BOLD, WHITE, Align::Left);
    // Close: a × in a round button.
    let c = lay::close_rect();
    ctx.pressable(c, |ctx| {
        ctx.fill_pill(c, (c.bottom - c.top) / 2.0, rgb(0xFFFFFF, 0.10), 1.0);
        let (cx, cy, k) = ((c.left + c.right) / 2.0, (c.top + c.bottom) / 2.0, 5.0);
        let grey = FG2;
        ctx.stroke_polyline(&[(cx - k, cy - k), (cx + k, cy + k)], 1.8, grey, 1.0);
        ctx.stroke_polyline(&[(cx - k, cy + k), (cx + k, cy - k)], 1.8, grey, 1.0);
    });

    // The list: the selected section on a soft pill; the pages hang
    // indented on a thin line under 「分頁」, each with its icon, uncoloured.
    ctx.text(lay::pages_header(), lay::pages_header_rect(), 12.0, WEIGHT_MEDIUM, FG3, Align::Left);
    ctx.fill_pill(lay::guide_rect(), 0.5, rgb(0xFFFFFF, 0.12), 1.0);
    for s in lay::SECTIONS {
        let r = lay::section_rect(s);
        let on = s == scope;
        let p = lay::page_pill(s);
        if on {
            let pill = rect(p.left, p.top + 2.0, p.right - p.left, p.bottom - p.top - 4.0);
            ctx.fill_pill(pill, (pill.bottom - pill.top) / 2.0, rgb(0xFFFFFF, 0.14), 1.0);
        }
        let (color, weight) = if on { (WHITE, WEIGHT_SEMIBOLD) } else { (FG2, WEIGHT_MEDIUM) };
        let mut x = p.left + 10.0;
        if let Some(id) = lay::page_id(s) {
            let cy = (r.top + r.bottom) / 2.0;
            icons(ctx, id, rect(x - 2.0, cy - 8.0, 16.0, 16.0), color, false);
            x += 20.0;
        }
        ctx.text(lay::section_label(s), rect(x, r.top, r.right - x, r.bottom - r.top), 13.0, weight, color, Align::Left);
    }
    let x = lay::divider_x();
    ctx.fill_pill(rect(x - 0.5, lay::TITLE_H + 4.0, 1.0, a.bottom - lay::TITLE_H - 22.0), 0.5, rgb(0xFFFFFF, 0.10), 1.0);

    if scope == Scope::Order {
        draw_order(ctx, v, view.order_drag, icons);
        return;
    }
    // Rows scrolled out of view are clipped; a thin bar shows where it is.
    ctx.push_clip_rect(lay::viewport());
    for (b, r) in lay::blocks(scope, view.scroll) {
        match b {
            Block::Monitor => {
                let mut s = format!("{}{}", crate::i18n::t("目前螢幕：", "Display: "), v.monitor_label);
                if v.max_scale_pct < crate::config::SCALE_MAX {
                    s += &if crate::i18n::en() {
                        format!(" (max {}% here)", v.max_scale_pct)
                    } else {
                        format!("（這台最大 {}%）", v.max_scale_pct)
                    };
                }
                ctx.text(&s, r, 11.5, WEIGHT_MEDIUM, FG3, Align::Left);
            }
            Block::HotkeyNote => {
                ctx.text(&v.hotkeys_taken, r, 11.5, WEIGHT_MEDIUM, FG3, Align::Left);
            }
            Block::Header(g) => {
                let label = Rect { top: r.bottom - 20.0, ..r };
                ctx.text(g.label(), label, 11.5, WEIGHT_MEDIUM, FG3, Align::Left);
            }
            Block::Gap => {}
            Block::Item(it) => draw_row(ctx, r, it, v),
            Block::Key(a) => draw_key_row(ctx, r, a, v),
        }
    }
    ctx.pop();
    if let Some(t) = lay::scroll_thumb(scope, view.scroll) {
        ctx.fill_pill(t, 1.5, rgb(0xFFFFFF, 0.28), 1.0);
    }
}

/// Whether the page `id` is switched off in its own settings.
fn hidden(v: &Values, id: &str) -> bool {
    match id {
        "todo" => !v.cfg.show_todo,
        "claude" => !v.cfg.show_claude,
        "hardware" => !v.cfg.show_hardware,
        _ => false,
    }
}

/// The pages in order: a grip, the page's icon and name, and up / down
/// buttons. The row being dragged is drawn last, raised on a soft pill.
fn draw_order(ctx: &mut DrawCtx, v: &Values, drag: Option<(usize, f32)>, icons: &PageIcons) {
    let order = crate::pages::normalize_order(&v.cfg.page_order);
    let n = order.len();
    let rows = (0..n).filter(|&k| drag.is_none_or(|(d, _)| d != k)).chain(drag.map(|(d, _)| d));
    for k in rows {
        let row = lay::order_place(k, n, drag);
        let dragged = drag.is_some_and(|(d, _)| d == k);
        if dragged {
            ctx.fill_pill(row, 10.0, rgb(0x2A2A30, 1.0), 1.0);
            ctx.stroke_pill(row, 10.0, 1.0, rgb(0xFFFFFF, 0.14), 1.0);
        }
        let id = order[k];
        let off = hidden(v, id);
        let cy = (row.top + row.bottom) / 2.0;
        let g = lay::order_grip(row);
        for dy in [-4.0, 0.0, 4.0] {
            ctx.fill_pill(rect(g.left, cy + dy - 0.75, g.right - g.left, 1.5), 0.75, rgb(0xFFFFFF, 0.35), 1.0);
        }
        let name_a = if off { 0.45 } else { 1.0 };
        icons(ctx, id, lay::order_icon(row), rgb(0xFFFFFF, 0.9 * name_a), true);
        let label = rect(row.left + lay::ORDER_LABEL_X, row.top, 200.0, row.bottom - row.top);
        let w = ctx.text(lay::page_label(id), label, 13.0, WEIGHT_MEDIUM, if off { FG3 } else { WHITE }, Align::Left);
        if off {
            let note = rect(label.left + w + 8.0, row.top, 120.0, row.bottom - row.top);
            ctx.text(crate::i18n::t("已隱藏", "hidden"), note, 11.5, WEIGHT_MEDIUM, FG3, Align::Left);
        }
        let (up, down) = lay::order_arrows(lay::order_row(k));
        let shift = row.top - lay::order_row(k).top;
        for (b, enabled, dir) in [(up, k > 0, -1.0), (down, k + 1 < n, 1.0)] {
            let b = rect(b.left, b.top + shift, b.right - b.left, b.bottom - b.top);
            draw_arrow(ctx, b, dir, enabled);
        }
    }
}

/// A round button with a chevron pointing up (`dir` -1) or down (+1).
fn draw_arrow(ctx: &mut DrawCtx, b: Rect, dir: f32, enabled: bool) {
    let a = if enabled { 1.0 } else { 0.3 };
    ctx.fill_pill(b, (b.bottom - b.top) / 2.0, rgb(0xFFFFFF, 0.10 * a), 1.0);
    let (cx, cy) = ((b.left + b.right) / 2.0, (b.top + b.bottom) / 2.0);
    let (k, h) = (4.0, 2.2 * dir);
    let c = rgb(0xFFFFFF, 0.85 * a);
    ctx.stroke_polyline(&[(cx - k, cy - h), (cx, cy + h), (cx + k, cy - h)], 1.6, c, 1.0);
}

fn draw_row(ctx: &mut DrawCtx, row: Rect, it: Item, v: &Values) {
    let h = row.bottom - row.top;
    let cy = (row.top + row.bottom) / 2.0;
    ctx.text(it.label(), rect(row.left, row.top, 220.0, h), 13.0, WEIGHT_MEDIUM, WHITE, Align::Left);
    match it.kind() {
        // The whole row is the hit area; the control presses in.
        Kind::Switch => {
            let x = row.right - SWITCH_W;
            let track = rect(x, cy - SWITCH_H / 2.0, SWITCH_W, SWITCH_H);
            ctx.pressable_in(row, track, |ctx| draw_switch(ctx, x, cy, it.value(v) == 1));
        }
        Kind::Cycle | Kind::Button => {
            let w = ctx.measure(&it.text(v), CHIP_SIZE, WEIGHT_MEDIUM) + 22.0;
            let chip = rect(row.right - w, cy - 12.0, w, 24.0);
            ctx.pressable_in(row, chip, |ctx| draw_chip(ctx, &it.text(v), row.right, cy));
        }
        Kind::Slider { min, max, .. } => {
            let t = lay::slider_track(row);
            let x = lay::slider_x(t, it.value(v), min, max);
            ctx.fill_pill(t, 2.0, rgb(0xFFFFFF, 0.16), 1.0);
            ctx.fill_pill(rect(t.left, t.top, x - t.left, t.bottom - t.top), 2.0, rgb(0xFFFFFF, 0.92), 1.0);
            ctx.fill_pill(rect(x - 7.0, cy - 7.0, 14.0, 14.0), 7.0, WHITE, 1.0);
            let vt = rect(t.right + 8.0, row.top, lay::VALUE_W - 8.0, h);
            ctx.text(&it.text(v), vt, 12.0, WEIGHT_MEDIUM, FG2, Align::Right);
        }
    }
}

impl Module for SettingsModule {
    fn id(&self) -> &'static str {
        "settings"
    }

    fn tick(&mut self, _now: Instant) -> bool {
        false
    }

    /// Always a page (registered last, so it is the last page and never
    /// the default); never takes the resting pill.
    fn priority(&self) -> Option<u8> {
        Some(0)
    }

    fn rests_compact(&self) -> bool {
        false
    }

    fn compact_width(&self, _ctx: &mut DrawCtx) -> f32 {
        0.0
    }

    fn draw_compact(&self, _ctx: &mut DrawCtx, _r: Rect) {}

    /// The gear card: arriving here (wheel, indicator) stops on it; a
    /// click grows the island into the panel.
    fn draw_expanded(&self, ctx: &mut DrawCtx, r: Rect) {
        let cx = (r.left + r.right) / 2.0;
        let top = r.top + (r.bottom - r.top) / 2.0 - 30.0;
        draw_gear_at(ctx, rect(cx - 12.0, top - 2.0, 24.0, 24.0), WHITE, 1.8);
        let w = r.right - r.left;
        ctx.text(lay::title(), rect(r.left, top + 32.0, w, 24.0), 16.0, WEIGHT_SEMIBOLD, WHITE, Align::Center);
    }

    fn draw_panel(&self, ctx: &mut DrawCtx, _r: Rect, icons: &PageIcons) {
        let view = self.view.borrow();
        if let Some(v) = view.values.as_ref() {
            draw_panel(ctx, v, &view, icons);
        }
    }

    fn draw_icon(&self, ctx: &mut DrawCtx, r: Rect, color: Color) {
        draw_gear(ctx, r, color);
    }

    fn on_click(&mut self, _p: Point) -> bool {
        false
    }
}
