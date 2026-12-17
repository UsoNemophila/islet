//! TodoList page: a short list (open items first) with check circles, a ＋
//! button that asks the App for the input box (which sits in the top row,
//! pushing the items down), and × on done items. Its colour is mint.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use super::{Module, Point};
use crate::render::{rect, rgb, Align, Color, DrawCtx, Rect, WEIGHT_MEDIUM, WEIGHT_REGULAR, WEIGHT_SEMIBOLD};
use crate::config::Prefs;
use crate::i18n::t;
use crate::todo::{self, TodoList};

use crate::theme::{CHIP, FG as WHITE, FG2 as SECONDARY, FG3 as TERTIARY};
/// The page's colour: check marks, the input row's circle, the icon.
pub const MINT: Color = rgb(0x7FD1AE, 1.0);
const PAD: f32 = 20.0;
const HEADER_Y: f32 = 14.0;
const ROW_Y: f32 = 44.0;
const ROW_H: f32 = 23.0;
pub const ROWS: usize = 4;
const ADD: f32 = 26.0;

/// Shared between the App (adds from the input box) and the module.
#[derive(Default)]
pub struct TodoState {
    pub list: TodoList,
    /// Set when ＋ was clicked; the App opens the input box and clears it.
    pub want_input: bool,
    /// The input box is open in the top row.
    pub inputting: bool,
}

impl TodoState {
    pub fn load() -> Self {
        TodoState { list: todo::load(), want_input: false, inputting: false }
    }

    /// Persist the list; failures are only logged in debug builds.
    pub fn save(&self) {
        if let Err(e) = todo::save(&self.list) {
            if cfg!(debug_assertions) {
                eprintln!("islet: saving todo failed: {e}");
            }
        }
    }
}

/// What a click on the page hits. Rows are display rows (0 = top).
#[derive(Debug, PartialEq, Eq)]
pub enum Hit {
    Add,
    Toggle(usize),
    Delete(usize),
}

/// The ＋ button, in `area`'s coordinates.
pub fn add_button(area: Rect) -> Rect {
    rect(area.right - PAD - ADD, area.top + HEADER_Y - 2.0, ADD, ADD)
}

fn row_rect(area: Rect, row: usize) -> Rect {
    rect(area.left + PAD - 6.0, area.top + ROW_Y + row as f32 * ROW_H, area.right - area.left - 2.0 * PAD + 12.0, ROW_H)
}

/// The × on a done row.
fn delete_rect(area: Rect, row: usize) -> Rect {
    let r = row_rect(area, row);
    rect(r.right - 26.0, r.top, 26.0, ROW_H)
}

/// Where the input box goes, in window DIPs: the top row, after its circle.
pub fn input_rect() -> Rect {
    let row = row_rect(area(), 0);
    let a = area();
    let left = a.left + PAD + 18.0;
    rect(left, row.top, a.right - PAD - left, ROW_H)
}

/// `done[i]` is whether the item on the i-th item row is done (only done
/// rows have a ×); item rows start at display row `first` (1 while the
/// input box takes the top row). Hits name item rows.
pub fn hit(area: Rect, p: Point, done: &[bool], first: usize) -> Option<Hit> {
    let inside = |r: Rect| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom;
    if inside(add_button(area)) {
        return Some(Hit::Add);
    }
    for (row, &d) in done.iter().enumerate() {
        if d && inside(delete_rect(area, first + row)) {
            return Some(Hit::Delete(row));
        }
        if inside(row_rect(area, first + row)) {
            return Some(Hit::Toggle(row));
        }
    }
    None
}

use super::expanded_area as area;

pub struct TodoModule {
    state: Rc<RefCell<TodoState>>,
    prefs: Rc<Cell<Prefs>>,
}

impl TodoModule {
    pub fn new(state: Rc<RefCell<TodoState>>, prefs: Rc<Cell<Prefs>>) -> Self {
        TodoModule { state, prefs }
    }

    /// Item indices on the rows, how many more don't fit, and the display
    /// row the items start at (the input box takes the top row).
    fn shown(&self) -> (Vec<usize>, usize, usize) {
        let st = self.state.borrow();
        let first = usize::from(st.inputting);
        let fit = ROWS - first;
        let order = st.list.display_order();
        let more = order.len().saturating_sub(fit);
        let rows = if more > 0 { fit - 1 } else { order.len() };
        (order.into_iter().take(rows).collect(), if more > 0 { more + 1 } else { 0 }, first)
    }
}

fn check(ctx: &mut DrawCtx, cx: f32, cy: f32, color: Color) {
    // A short and a long stroke as thin rotated pills would need transforms;
    // two polygons read as a check at this size.
    ctx.fill_polygon(&[(cx - 3.6, cy - 0.2), (cx - 1.0, cy + 2.4), (cx - 1.0, cy + 3.8), (cx - 4.6, cy + 0.8)], 0.0, color, 1.0);
    ctx.fill_polygon(&[(cx - 1.0, cy + 2.4), (cx + 3.8, cy - 2.6), (cx + 4.8, cy - 1.6), (cx - 1.0, cy + 3.8)], 0.0, color, 1.0);
}

impl Module for TodoModule {
    fn id(&self) -> &'static str {
        "todo"
    }

    fn tick(&mut self, _now: Instant) -> bool {
        false
    }

    /// A page unless switched off in settings; never takes the resting pill.
    fn priority(&self) -> Option<u8> {
        self.prefs.get().show_todo.then_some(0)
    }

    fn rests_compact(&self) -> bool {
        false
    }

    fn compact_width(&self, _ctx: &mut DrawCtx) -> f32 {
        0.0
    }

    fn draw_compact(&self, _ctx: &mut DrawCtx, _r: Rect) {}

    fn draw_expanded(&self, ctx: &mut DrawCtx, r: Rect) {
        let (rows, more, first) = self.shown();
        let st = self.state.borrow();
        let open = st.list.open_count();

        // Header: title, open count, ＋.
        // The mint page icon, then the title in white.
        let title = t("待辦", "To-do");
        self.draw_icon(ctx, rect(r.left + PAD, r.top + HEADER_Y + 3.0, 16.0, 16.0), MINT);
        let title_w = 22.0 + ctx.measure(title, 15.0, WEIGHT_SEMIBOLD);
        ctx.text(title, rect(r.left + PAD + 22.0, r.top + HEADER_Y, title_w - 20.0, 22.0), 15.0, WEIGHT_SEMIBOLD, WHITE, Align::Left);
        // While typing, the count gives way to how to finish (the edit box
        // can't show a placeholder without a Common Controls v6 manifest).
        if st.inputting || !st.list.items.is_empty() {
            let count = if st.inputting {
                t("Enter 加入・Esc 取消", "Enter adds · Esc cancels").to_string()
            } else if open == 0 {
                t("全部完成", "All done").to_string()
            } else if crate::i18n::en() {
                format!("{open} left")
            } else {
                format!("{open} 項未完成")
            };
            ctx.text(&count, rect(r.left + PAD + title_w + 10.0, r.top + HEADER_Y + 2.0, 170.0, 20.0), 11.5, WEIGHT_REGULAR, TERTIARY, Align::Left);
        }
        let a = add_button(r);
        ctx.pressable(a, |ctx| {
            ctx.fill_pill(a, ADD / 2.0, CHIP, 1.0);
            let (ax, ay) = ((a.left + a.right) / 2.0, (a.top + a.bottom) / 2.0);
            ctx.fill_pill(rect(ax - 6.0, ay - 1.0, 12.0, 2.0), 1.0, WHITE, 1.0);
            ctx.fill_pill(rect(ax - 1.0, ay - 6.0, 2.0, 12.0), 1.0, WHITE, 1.0);
        });

        // The input box (its own window) covers the top row after a mint
        // circle, like the new item it will become.
        if st.inputting {
            let rr = row_rect(r, 0);
            let (cx, cy) = (r.left + PAD + 7.0, (rr.top + rr.bottom) / 2.0);
            ctx.stroke_pill(rect(cx - 7.0, cy - 7.0, 14.0, 14.0), 7.0, 1.4, MINT, 1.0);
        }

        if st.list.items.is_empty() {
            if st.inputting {
                return;
            }
            let msg = rect(r.left, r.top + ROW_Y + 10.0, r.right - r.left, 40.0);
            ctx.text(t("還沒有待辦事項，按 ＋ 新增", "No to-dos yet, press ＋ to add"), msg, 13.0, WEIGHT_REGULAR, TERTIARY, Align::Center);
            return;
        }

        for (row, &i) in rows.iter().enumerate() {
            let item = &st.list.items[i];
            let rr = row_rect(r, first + row);
            let cy = (rr.top + rr.bottom) / 2.0;
            let cx = r.left + PAD + 7.0;
            let circle = rect(cx - 7.0, cy - 7.0, 14.0, 14.0);
            if item.done {
                ctx.fill_pill(circle, 7.0, MINT, 1.0);
                check(ctx, cx, cy, rgb(0x05150E, 1.0));
            } else {
                ctx.stroke_pill(circle, 7.0, 1.4, SECONDARY, 1.0);
            }
            let tx = r.left + PAD + 24.0;
            let right = if item.done { rr.right - 30.0 } else { rr.right - 6.0 };
            let color = if item.done { TERTIARY } else { WHITE };
            ctx.text(&item.text, rect(tx, rr.top, right - tx, ROW_H), 13.0, WEIGHT_MEDIUM, color, Align::Left);
            if item.done {
                let d = delete_rect(r, first + row);
                ctx.text("×", d, 15.0, WEIGHT_REGULAR, TERTIARY, Align::Center);
            }
        }
        if more > 0 {
            let rr = row_rect(r, first + rows.len());
            let more = if crate::i18n::en() { format!("{more} more…") } else { format!("還有 {more} 項…") };
            ctx.text(&more, rect(r.left + PAD + 24.0, rr.top, 200.0, ROW_H), 12.0, WEIGHT_REGULAR, TERTIARY, Align::Left);
        }
    }

    /// A list in mint: three rows of a dot and a line.
    fn icon_hue(&self) -> Color {
        MINT
    }

    fn draw_icon(&self, ctx: &mut DrawCtx, r: Rect, color: Color) {
        let c = color;
        let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        for dy in [-4.5, 0.0, 4.5] {
            ctx.fill_pill(rect(cx - 7.0, cy + dy - 1.3, 2.6, 2.6), 1.3, c, 1.0);
            ctx.fill_pill(rect(cx - 2.6, cy + dy - 0.8, 9.6, 1.6), 0.8, c, 1.0);
        }
    }

    fn on_click(&mut self, p: Point) -> bool {
        let (rows, _, first) = self.shown();
        let done: Vec<bool> = {
            let st = self.state.borrow();
            rows.iter().map(|&i| st.list.items[i].done).collect()
        };
        let mut st = self.state.borrow_mut();
        match hit(area(), p, &done, first) {
            Some(Hit::Add) => st.want_input = !st.inputting,
            Some(Hit::Toggle(row)) => {
                st.list.toggle(rows[row]);
                st.save();
            }
            Some(Hit::Delete(row)) => {
                st.list.remove(rows[row]);
                st.save();
            }
            None => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn centre(r: Rect) -> Point {
        Point { x: (r.left + r.right) / 2.0, y: (r.top + r.bottom) / 2.0 }
    }

    #[test]
    fn clicks_hit_add_rows_and_delete() {
        let a = area();
        let done = [false, true];
        assert_eq!(hit(a, centre(add_button(a)), &done, 0), Some(Hit::Add));
        assert_eq!(hit(a, centre(row_rect(a, 0)), &done, 0), Some(Hit::Toggle(0)));
        assert_eq!(hit(a, centre(row_rect(a, 1)), &done, 0), Some(Hit::Toggle(1)));
        assert_eq!(hit(a, centre(delete_rect(a, 1)), &done, 0), Some(Hit::Delete(1)));
        // An open row has no ×: its right end toggles.
        assert_eq!(hit(a, centre(delete_rect(a, 0)), &done, 0), Some(Hit::Toggle(0)));
        // Rows beyond those shown, and the title, hit nothing.
        assert_eq!(hit(a, centre(row_rect(a, 2)), &done, 0), None);
        assert_eq!(hit(a, Point { x: a.left + 30.0, y: a.top + 20.0 }, &done, 0), None);
    }

    #[test]
    fn while_typing_items_move_down_a_row() {
        let a = area();
        let done = [false, true];
        // The top row is the input: it hits nothing; items start below it.
        assert_eq!(hit(a, centre(row_rect(a, 0)), &done, 1), None);
        assert_eq!(hit(a, centre(row_rect(a, 1)), &done, 1), Some(Hit::Toggle(0)));
        assert_eq!(hit(a, centre(delete_rect(a, 2)), &done, 1), Some(Hit::Delete(1)));
        assert_eq!(hit(a, centre(row_rect(a, 3)), &done, 1), None);
    }

    #[test]
    fn input_sits_in_the_top_row_after_the_circle() {
        let a = area();
        let i = input_rect();
        let row = row_rect(a, 0);
        assert!(i.top >= row.top - 2.0 && i.bottom <= row.bottom + 2.0, "{i:?} vs {row:?}");
        assert!(i.left > a.left + PAD + 14.0 && i.right <= row.right);
        assert!(i.right - i.left > 250.0);
    }

    #[test]
    fn layout_fits_the_content_area() {
        let a = area();
        let last = row_rect(a, ROWS - 1);
        assert!(last.bottom <= a.bottom, "{} > {}", last.bottom, a.bottom);
        let add = add_button(a);
        assert!(add.right <= a.right && add.top >= a.top && add.bottom <= row_rect(a, 0).top + 2.0);
    }
}
