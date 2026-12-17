//! Claude notifications on the island: while notes wait, the resting pill
//! shows the newest ("<title> · 完成了"), and opening it shows the card.
//! Drawing the card marks the notes seen; the App clears them when the
//! pill closes. Notes come from `app/notify.rs`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use super::claude::{draw_mark, CREAM, ORANGE, SECONDARY, TERTIARY, TRACK};
use super::clock::time_string;
use super::{Module, Point};
use crate::config::Prefs;
use crate::i18n::en;
use crate::notify::{compact_text, kind_label, Inbox};
use crate::render::{rect, Align, Color, DrawCtx, Rect, WEIGHT_REGULAR, WEIGHT_SEMIBOLD};

/// Above the player (10), below a ringing alarm (20).
const PRIORITY: u8 = 15;
const PAD: f32 = 20.0;
const COMPACT_SIZE: f32 = 14.0;
const MARK: f32 = 14.0;
const MARK_GAP: f32 = 8.0;
/// Room for three lines of the newest note's text.
const BODY_H: f32 = 60.0;
/// Inside the "+N" chip, left and right.
const CHIP_PAD: f32 = 10.0;

pub struct NotifyModule {
    notes: Rc<RefCell<Inbox>>,
    prefs: Rc<Cell<Prefs>>,
    /// Set by the App each frame: the open card is being looked at (not
    /// closing or fading out), so what it draws counts as seen.
    seeable: Rc<Cell<bool>>,
}

impl NotifyModule {
    pub fn new(notes: Rc<RefCell<Inbox>>, prefs: Rc<Cell<Prefs>>, seeable: Rc<Cell<bool>>) -> Self {
        NotifyModule { notes, prefs, seeable }
    }

    fn time(&self, at_min: u16) -> String {
        time_string(at_min / 60, at_min % 60, self.prefs.get().clock_12h)
    }
}

impl Module for NotifyModule {
    fn id(&self) -> &'static str {
        "notify"
    }

    fn tick(&mut self, _now: Instant) -> bool {
        false
    }

    /// A page only while notes wait.
    fn priority(&self) -> Option<u8> {
        (!self.notes.borrow().is_empty()).then_some(PRIORITY)
    }

    fn compact_width(&self, ctx: &mut DrawCtx) -> f32 {
        let text = compact_text(&self.notes.borrow()).unwrap_or_default();
        PAD + MARK + MARK_GAP + ctx.measure(&text, COMPACT_SIZE, WEIGHT_SEMIBOLD) + PAD
    }

    fn draw_compact(&self, ctx: &mut DrawCtx, r: Rect) {
        let Some(text) = compact_text(&self.notes.borrow()) else { return };
        let mid = (r.top + r.bottom) / 2.0;
        draw_mark(ctx, r.left + PAD + MARK / 2.0, mid, MARK, ORANGE);
        let l = r.left + PAD + MARK + MARK_GAP;
        ctx.text(&text, Rect { left: l, right: r.right - PAD, ..r }, COMPACT_SIZE, WEIGHT_SEMIBOLD, CREAM, Align::Left);
    }

    fn draw_expanded(&self, ctx: &mut DrawCtx, r: Rect) {
        // (title, body, kind, time)
        let rows: Vec<(String, String, String, String)> = {
            let mut notes = self.notes.borrow_mut();
            if self.seeable.get() {
                notes.mark_all_shown();
            }
            notes
                .newest_first()
                .map(|e| (e.note.title.clone(), e.note.body.clone(), kind_label(e.note.kind).to_string()))
                .zip(notes.newest_first().map(|e| e.at_min))
                .map(|((title, body, label), at)| (title, body, label, self.time(at)))
                .collect()
        };
        let Some(((title, body, kind, time), others)) = rows.split_first().map(|(f, o)| (f.clone(), o)) else { return };
        let (l, right) = (r.left + PAD, r.right - PAD);
        let w = right - l;
        // Like a Windows notification: the newest in full (title, its kind
        // and time, up to three lines of text), the rest as a "+N" chip.
        draw_mark(ctx, l + 8.0, r.top + 24.0, 15.0, ORANGE);
        let time = format!(" · {time}");
        let tw = ctx.measure(&time, 12.5, WEIGHT_REGULAR);
        let kw = ctx.measure(&kind, 12.5, WEIGHT_SEMIBOLD);
        ctx.text(&time, rect(right - tw, r.top + 13.0, tw, 22.0), 12.5, WEIGHT_REGULAR, TERTIARY, Align::Right);
        ctx.text(&kind, rect(right - tw - kw, r.top + 13.0, kw, 22.0), 12.5, WEIGHT_SEMIBOLD, ORANGE, Align::Right);
        let title_w = w - 22.0 - tw - kw - 10.0;
        ctx.text(&title, rect(l + 22.0, r.top + 13.0, title_w, 22.0), 15.0, WEIGHT_SEMIBOLD, CREAM, Align::Left);
        ctx.text_wrap(&body, rect(l, r.top + 40.0, w, BODY_H), 13.0, WEIGHT_REGULAR, SECONDARY);
        if others.is_empty() {
            return;
        }
        let n = others.len();
        let chip = if en() { format!("+{n} notification{}", if n == 1 { "" } else { "s" }) } else { format!("+{n} 則通知") };
        let cw = ctx.measure(&chip, 12.0, WEIGHT_REGULAR) + 2.0 * CHIP_PAD;
        let c = rect(l, r.top + 106.0, cw, 24.0);
        ctx.fill_pill(c, 8.0, TRACK, 1.0);
        ctx.text(&chip, c, 12.0, WEIGHT_REGULAR, SECONDARY, Align::Center);
    }

    fn icon_hue(&self) -> Color {
        ORANGE
    }

    fn draw_icon(&self, ctx: &mut DrawCtx, r: Rect, color: Color) {
        let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        draw_mark(ctx, cx, cy, 15.0, color);
    }

    /// A click on the card: every note is done, and the newest one's
    /// session (the Claude app, a terminal) comes to the front.
    fn on_click(&mut self, _p: Point) -> bool {
        let mut notes = self.notes.borrow_mut();
        if let Some(n) = notes.newest_first().next().map(|e| &e.note).filter(|n| n.host != 0 || !n.app.is_empty()) {
            crate::jump_win::spawn_host(n.host, n.app.clone());
        }
        notes.clear();
        true
    }
}
