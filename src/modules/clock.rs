//! Local-time clock: Compact `HH:MM` (or `下午 2:05` in 12-hour mode),
//! Expanded large time plus `M月D日 週X`.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::SystemInformation::GetLocalTime;

use super::claude::{draw_ring, UsageRing};
use super::media::{draw_bars, BARS_W};
use super::{Module, Point};
use crate::config::Prefs;
use crate::i18n::t;
use crate::render::{rgb, Align, Color, DrawCtx, Rect, WEIGHT_BOLD, WEIGHT_LIGHT, WEIGHT_MEDIUM, WEIGHT_REGULAR, WEIGHT_SEMIBOLD};
use crate::theme::{FG, FG2, FG3};

const WEEKDAYS: [&str; 7] = ["週日", "週一", "週二", "週三", "週四", "週五", "週六"];
pub(crate) const WEEKDAYS_EN: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS_EN: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const COMPACT_SIZE: f32 = 16.0;
const COMPACT_WEIGHT: u16 = WEIGHT_SEMIBOLD;
const BIG_SIZE: f32 = 40.0;
const DATE_SIZE: f32 = 14.0;
/// 上午／下午 before the big Expanded time.
const PERIOD_SIZE: f32 = 15.0;
const PERIOD_WEIGHT: u16 = WEIGHT_LIGHT;
const PERIOD_GAP: f32 = 6.0;
const COMPACT_PAD: f32 = 20.0;
/// Room between a cue slot and the time.
const CUE_GAP: f32 = 31.0;
/// Inset of the cue slots from the pill's ends: the ring sits about
/// concentric with the pill's rounded end.
const CUE_PAD: f32 = 7.0;
/// Claude usage ring diameter.
const RING: f32 = 18.0;
/// Width of the cue slots at each end: the usage ring at the left, the
/// equalizer at the right, each against the slot's outer edge so both hug
/// the ends at the same inset.
const CUE_SLOT: f32 = RING;
/// Text size of the input mode hint in the ring's slot.
const IME_SIZE: f32 = 13.0;
/// The Compact time sits this far above the pill's middle.
const TIME_RAISE: f32 = 1.5;
/// Smallest the big time and the date shrink to beside the calendar.
const BIG_MIN: f32 = 24.0;
const DATE_MIN: f32 = 10.0;
/// Room kept at each side of the time block.
const BLOCK_PAD: f32 = 4.0;
/// The calendar: column width, gap to the clock, inset from the right end.
const CAL_COL: f32 = 26.0;
const CAL_GAP: f32 = 8.0;
const CAL_RIGHT: f32 = 12.0;
/// Weekday header row height, room above and below, text sizes.
const CAL_HEAD: f32 = 16.0;
const CAL_PAD: f32 = 6.0;
const CAL_SIZE: f32 = 11.0;
const CAL_HEAD_SIZE: f32 = 10.0;
/// Diameter of today's disc.
const CAL_TODAY: f32 = 17.0;
const HEADS: [&str; 7] = ["日", "一", "二", "三", "四", "五", "六"];
const HEADS_EN: [&str; 7] = ["S", "M", "T", "W", "T", "F", "S"];

/// The Expanded area split into the clock (left) and the calendar (right).
fn split(r: Rect) -> (Rect, Rect) {
    let cal_left = r.right - CAL_RIGHT - 7.0 * CAL_COL;
    (Rect { right: cal_left - CAL_GAP, ..r }, Rect { left: cal_left, right: r.right - CAL_RIGHT, ..r })
}

/// Row height: six weeks always fit.
fn row_h(cal: Rect) -> f32 {
    (cal.bottom - cal.top - 2.0 * CAL_PAD - CAL_HEAD) / 6.0
}

/// Top of the header row, the month's weeks centred vertically.
fn block_top(cal: Rect, m: crate::calendar::Month) -> f32 {
    let block = CAL_HEAD + f32::from(m.rows) * row_h(cal);
    cal.top + (cal.bottom - cal.top - block) / 2.0
}

/// The cell of `day` in the calendar.
fn day_cell(cal: Rect, m: crate::calendar::Month, day: u8) -> Rect {
    let (row, col) = crate::calendar::cell(m, day);
    let h = row_h(cal);
    let top = block_top(cal, m) + CAL_HEAD + f32::from(row) * h;
    let left = cal.left + f32::from(col) * CAL_COL;
    Rect { left, right: left + CAL_COL, top, bottom: top + h }
}

/// Text `width` wide at `size` scaled down to fit `avail`, no smaller than `min`.
fn fit_size(width: f32, avail: f32, size: f32, min: f32) -> f32 {
    if width <= avail || width <= 0.0 { size } else { (size * avail / width).max(min) }
}

/// The time as (period, digits): 24-hour `14:05`, or 12-hour `下午` (`PM`)
/// and `2:05` (midnight is 上午 12, noon 下午 12).
pub(crate) fn time_text(hour: u16, minute: u16, h12: bool) -> (Option<&'static str>, String) {
    if !h12 {
        return (None, format!("{hour:02}:{minute:02}"));
    }
    let period = if hour < 12 { t("上午", "AM") } else { t("下午", "PM") };
    let h = match hour % 12 {
        0 => 12,
        h => h,
    };
    (Some(period), format!("{h}:{minute:02}"))
}

/// How many date styles there are.
pub(crate) const DATE_FORMATS: u8 = 4;

/// The date in style `fmt` (weekday 0 = Sunday): `11月23日 週一`,
/// `2026年11月23日 週一`, `2026/11/23 週一` or `11/23 週一`; in English
/// `Mon, Nov 23`, `Mon, Nov 23, 2026`, `Mon 2026/11/23` or `Mon 11/23`.
/// Unknown styles use the first.
pub(crate) fn date_text(year: u16, month: u16, day: u16, weekday: u16, fmt: u8) -> String {
    if crate::i18n::en() {
        let wd = WEEKDAYS_EN[(weekday as usize).min(6)];
        let mon = MONTHS_EN[(month as usize).clamp(1, 12) - 1];
        return match fmt {
            1 => format!("{wd}, {mon} {day}, {year}"),
            2 => format!("{wd} {year}/{month:02}/{day:02}"),
            3 => format!("{wd} {month}/{day}"),
            _ => format!("{wd}, {mon} {day}"),
        };
    }
    let wd = WEEKDAYS[(weekday as usize).min(6)];
    match fmt {
        1 => format!("{year}年{month}月{day}日 {wd}"),
        2 => format!("{year}/{month:02}/{day:02} {wd}"),
        3 => format!("{month}/{day} {wd}"),
        _ => format!("{month}月{day}日 {wd}"),
    }
}

/// The time as one string: `下午 2:05`, `2:05 PM` or `14:05`.
pub(crate) fn time_string(hour: u16, minute: u16, h12: bool) -> String {
    match time_text(hour, minute, h12) {
        (Some(p), t) if crate::i18n::en() => format!("{t} {p}"),
        (Some(p), t) => format!("{p} {t}"),
        (None, t) => t,
    }
}

/// Music cue next to the time: (accent RGB, playing), set by the App while
/// music is active; `None` = just the time.
pub type Cue = Rc<Cell<Option<([f32; 3], bool)>>>;

/// Compact content width: the centred time, with the same room on both
/// sides for the usage ring at the left end and the equalizer at the right.
fn compact_width_for(text_w: f32, bars: bool, ring: bool) -> f32 {
    let side = if bars || ring { (CUE_PAD + CUE_SLOT + CUE_GAP).max(COMPACT_PAD) } else { COMPACT_PAD };
    text_w + 2.0 * side
}

/// Centre x of the usage ring in a Compact content rect.
/// The ring starts at the left slot's outer edge.
fn ring_centre_x(r: Rect) -> f32 {
    r.left + CUE_PAD + RING / 2.0
}

/// Where the Compact time is laid out: the content rect, raised a little.
/// The Compact pill's 上午／下午: small beside the digits, a little apart.
const C_PERIOD_SIZE: f32 = 12.0;
const C_PERIOD_GAP: f32 = 4.0;
/// Up a touch more than the digits: CJK sits low on a shared centre line.
const C_PERIOD_RAISE: f32 = 1.0;

/// Where the period and the digits start, from the left of the pair
/// (`pw`, `tw` wide): the period first, or after the digits in English.
fn compact_order(en: bool, pw: f32, tw: f32) -> (f32, f32) {
    if en { (tw + C_PERIOD_GAP, 0.0) } else { (0.0, pw + C_PERIOD_GAP) }
}

fn time_rect(r: Rect) -> Rect {
    Rect { top: r.top - TIME_RAISE, bottom: r.bottom - TIME_RAISE, ..r }
}

/// Left edge of the equalizer in a Compact content rect (its right edge on
/// the right slot's outer edge).
fn bars_x(r: Rect) -> f32 {
    r.right - CUE_PAD - BARS_W
}

pub struct ClockModule {
    now: SYSTEMTIME,
    cue: Cue,
    ring: UsageRing,
    prefs: Rc<Cell<Prefs>>,
    /// The input mode just switched to: shown where the ring sits.
    ime: Rc<Cell<Option<crate::ime::Mode>>>,
}

impl ClockModule {
    pub fn new(cue: Cue, ring: UsageRing, prefs: Rc<Cell<Prefs>>, ime: Rc<Cell<Option<crate::ime::Mode>>>) -> Self {
        ClockModule { now: unsafe { GetLocalTime() }, cue, ring, prefs, ime }
    }

    fn time(&self) -> (Option<&'static str>, String) {
        time_text(self.now.wHour, self.now.wMinute, self.prefs.get().clock_12h)
    }

    /// The usage ring's fill, unless the ring is switched off.
    fn ring(&self) -> Option<f32> {
        self.ring.get().filter(|_| self.prefs.get().claude_ring)
    }

    fn date(&self) -> String {
        let t = &self.now;
        date_text(t.wYear, t.wMonth, t.wDay, t.wDayOfWeek, self.prefs.get().date_format)
    }
}

impl ClockModule {
    /// The big time over the date, as one block optically centred in `r`
    /// (slightly above middle); both shrink to fit a narrow `r`.
    fn draw_time_block(&self, ctx: &mut DrawCtx, r: Rect) {
        let mid = (r.top + r.bottom) / 2.0;
        let time = Rect { left: r.left, top: mid - 40.0, right: r.right, bottom: mid + 8.0 };
        let date = Rect { left: r.left, top: mid + 10.0, right: r.right, bottom: mid + 32.0 };
        let avail = r.right - r.left - 2.0 * BLOCK_PAD;
        let white = FG;
        match self.time() {
            (None, t) => {
                let size = fit_size(ctx.measure(&t, BIG_SIZE, WEIGHT_LIGHT), avail, BIG_SIZE, BIG_MIN);
                ctx.text(&t, time, size, WEIGHT_LIGHT, white, Align::Center);
            }
            (Some(p), t) => {
                // The period small, before the big time (after it in
                // English); the pair centred.
                let full = ctx.measure(p, PERIOD_SIZE, PERIOD_WEIGHT)
                    + PERIOD_GAP
                    + ctx.measure(&t, BIG_SIZE, WEIGHT_LIGHT);
                let k = fit_size(full, avail, BIG_SIZE, BIG_MIN) / BIG_SIZE;
                let (big, small, gap) = (BIG_SIZE * k, PERIOD_SIZE * k, PERIOD_GAP * k);
                let pw = ctx.measure(p, small, PERIOD_WEIGHT);
                let tw = ctx.measure(&t, big, WEIGHT_LIGHT);
                let x = (r.left + r.right - (pw + gap + tw)) / 2.0;
                let (px, tx) = if crate::i18n::en() { (x + tw + gap, x) } else { (x, x + pw + gap) };
                let period = Rect { left: px, right: px + pw + 2.0, ..period_rect(time, k) };
                ctx.text(p, period, small, PERIOD_WEIGHT, FG2, Align::Left);
                let digits = Rect { left: tx, right: tx + tw + 2.0, ..time };
                ctx.text(&t, digits, big, WEIGHT_LIGHT, white, Align::Left);
            }
        }
        let d = self.date();
        let size = fit_size(ctx.measure(&d, DATE_SIZE, WEIGHT_REGULAR), avail, DATE_SIZE, DATE_MIN);
        ctx.text(&d, date, size, WEIGHT_REGULAR, FG2, Align::Center);
    }

    /// This month in Sunday-first weeks, today in a white disc.
    fn draw_calendar(&self, ctx: &mut DrawCtx, cal: Rect) {
        let t = &self.now;
        let m = crate::calendar::month_of(t.wYear, t.wMonth, t.wDay, t.wDayOfWeek);
        let heads = if crate::i18n::en() { HEADS_EN } else { HEADS };
        let top = block_top(cal, m);
        for (i, h) in heads.iter().enumerate() {
            let x = cal.left + i as f32 * CAL_COL;
            let r = Rect { left: x, right: x + CAL_COL, top, bottom: top + CAL_HEAD };
            ctx.text(h, r, CAL_HEAD_SIZE, WEIGHT_MEDIUM, FG3, Align::Center);
        }
        for day in 1..=m.days {
            let r = day_cell(cal, m, day);
            let n = day.to_string();
            if u16::from(day) == t.wDay {
                let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
                let disc = crate::render::rect(cx - CAL_TODAY / 2.0, cy - CAL_TODAY / 2.0, CAL_TODAY, CAL_TODAY);
                ctx.fill_pill(disc, CAL_TODAY / 2.0, FG, 1.0);
                ctx.text(&n, r, CAL_SIZE, WEIGHT_BOLD, rgb(0x000000, 1.0), Align::Center);
            } else {
                let weekend = matches!(crate::calendar::cell(m, day).1, 0 | 6);
                let c = if weekend { FG2 } else { FG };
                ctx.text(&n, r, CAL_SIZE, WEIGHT_MEDIUM, c, Align::Center);
            }
        }
    }
}

impl Module for ClockModule {
    fn id(&self) -> &'static str {
        "clock"
    }

    fn tick(&mut self, _now: Instant) -> bool {
        let t = unsafe { GetLocalTime() };
        let changed = (t.wMinute, t.wHour, t.wDay) != (self.now.wMinute, self.now.wHour, self.now.wDay);
        self.now = t;
        changed
    }

    fn priority(&self) -> Option<u8> {
        Some(0)
    }

    fn compact_width(&self, ctx: &mut DrawCtx) -> f32 {
        let text_w = match self.time() {
            (Some(p), t) => ctx.measure(p, C_PERIOD_SIZE, WEIGHT_MEDIUM) + C_PERIOD_GAP + ctx.measure(&t, COMPACT_SIZE, COMPACT_WEIGHT),
            (None, t) => ctx.measure(&t, COMPACT_SIZE, COMPACT_WEIGHT),
        };
        let left = self.ring().is_some() || self.ime.get().is_some();
        compact_width_for(text_w, self.cue.get().is_some(), left)
    }

    /// Time centred (a little high), Claude usage ring at the left end
    /// (the input mode instead, right after a switch), equalizer at the
    /// right end.
    fn draw_compact(&self, ctx: &mut DrawCtx, r: Rect) {
        match self.time() {
            (Some(p), t) => {
                // The pair centred: a small 上午 and the digits.
                let pw = ctx.measure(p, C_PERIOD_SIZE, WEIGHT_MEDIUM);
                let tw = ctx.measure(&t, COMPACT_SIZE, COMPACT_WEIGHT);
                let x = (r.left + r.right - (pw + C_PERIOD_GAP + tw)) / 2.0;
                let (px, tx) = compact_order(crate::i18n::en(), pw, tw);
                let tr = time_rect(r);
                let period = Rect { left: x + px, right: x + px + pw + 2.0, top: tr.top - C_PERIOD_RAISE, bottom: tr.bottom - C_PERIOD_RAISE };
                ctx.text(p, period, C_PERIOD_SIZE, WEIGHT_MEDIUM, FG2, Align::Left);
                ctx.text(&t, Rect { left: x + tx, right: x + tx + tw + 2.0, ..tr }, COMPACT_SIZE, COMPACT_WEIGHT, FG, Align::Left);
            }
            (None, t) => {
                ctx.text(&t, time_rect(r), COMPACT_SIZE, COMPACT_WEIGHT, FG, Align::Center);
            }
        }
        let mid = (r.top + r.bottom) / 2.0;
        if let Some(m) = self.ime.get() {
            let cx = ring_centre_x(r);
            let slot = Rect { left: cx - 13.0, right: cx + 13.0, ..time_rect(r) };
            ctx.text(m.text(), slot, IME_SIZE, WEIGHT_SEMIBOLD, FG, Align::Center);
        } else if let Some(k) = self.ring() {
            draw_ring(ctx, ring_centre_x(r), mid, RING, k);
        }
        if let Some((_, playing)) = self.cue.get() {
            draw_bars(ctx, bars_x(r), mid, playing);
        }
    }

    fn draw_expanded(&self, ctx: &mut DrawCtx, r: Rect) {
        if !self.prefs.get().clock_calendar {
            self.draw_time_block(ctx, r);
            return;
        }
        let (clock, cal) = split(r);
        self.draw_time_block(ctx, clock);
        self.draw_calendar(ctx, cal);
    }

    /// A small clock face.
    fn draw_icon(&self, ctx: &mut DrawCtx, r: Rect, color: Color) {
        let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        let rad = 6.5;
        ctx.stroke_pill(crate::render::rect(cx - rad, cy - rad, 2.0 * rad, 2.0 * rad), rad, 1.4, color, 1.0);
        ctx.fill_pill(crate::render::rect(cx - 0.7, cy - 4.2, 1.4, 4.9), 0.7, color, 1.0);
        ctx.fill_pill(crate::render::rect(cx - 0.7, cy - 0.7, 3.8, 1.4), 0.7, color, 1.0);
    }

    fn on_click(&mut self, _p: Point) -> bool {
        false
    }
}

/// Where 上午／下午 goes beside the big digits in `time` (scaled by `k`):
/// the same box nudged up, so the CJK glyphs, which sit lower than
/// digits on a shared centre line, look centred on the digits' height.
fn period_rect(time: Rect, k: f32) -> Rect {
    let up = PERIOD_RAISE * k;
    Rect { top: time.top - up, bottom: time.bottom - up, ..time }
}
const PERIOD_RAISE: f32 = 1.5;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_period_is_small_beside_the_digits() {
        assert!(C_PERIOD_SIZE <= 12.0 && C_PERIOD_SIZE < COMPACT_SIZE);
        // Chinese: 上午 then the digits; English: the digits then AM.
        assert_eq!(compact_order(false, 20.0, 40.0), (0.0, 20.0 + C_PERIOD_GAP));
        assert_eq!(compact_order(true, 20.0, 40.0), (40.0 + C_PERIOD_GAP, 0.0));
    }

    #[test]
    fn period_is_light_and_centred_on_the_digits() {
        assert_eq!((PERIOD_SIZE, PERIOD_WEIGHT), (15.0, WEIGHT_LIGHT));
        let time = Rect { left: 0.0, top: 10.0, right: 100.0, bottom: 58.0 };
        let p = period_rect(time, 1.0);
        let (pc, tc) = ((p.top + p.bottom) / 2.0, (time.top + time.bottom) / 2.0);
        assert_eq!(pc, tc - PERIOD_RAISE);
        assert_eq!(p.bottom - p.top, time.bottom - time.top);
        assert_eq!(period_rect(time, 0.5).top, time.top - PERIOD_RAISE / 2.0);
    }
    use crate::render::rect;

    #[test]
    fn compact_width_keeps_the_time_centred_with_bars_on_the_right() {
        assert_eq!(compact_width_for(40.0, false, false), 40.0 + 2.0 * COMPACT_PAD);
        // Bars sit at the right end; the same room on the left keeps the
        // time in the middle.
        assert!(CUE_GAP + CUE_SLOT + CUE_PAD >= COMPACT_PAD);
        // The soft look: a size and a weight below the old 17 Bold.
        assert_eq!((COMPACT_SIZE, COMPACT_WEIGHT), (16.0, 600));
    }

    #[test]
    fn ring_and_bars_hug_the_ends() {
        // The ring's left edge and the bars' right edge sit the same small
        // distance from the pill's ends.
        let r = rect(100.0, 0.0, 200.0, 32.0);
        let ring_outer = ring_centre_x(r) - RING / 2.0;
        let bars_outer = bars_x(r) + BARS_W;
        assert_eq!(ring_outer - r.left, CUE_PAD);
        assert!(((r.right - bars_outer) - CUE_PAD).abs() < 1e-4);
        // Close to the edge: the ring sits in the pill's rounded end
        // (radius 16), about concentric with it.
        assert!((CUE_PAD + RING / 2.0 - 16.0).abs() <= 1.0);
        assert!(CUE_SLOT >= RING && CUE_SLOT >= BARS_W);
        // Same room on both sides, with either cue or both: time centred,
        // and the pill keeps its width (about 158 for "12:34").
        let side = (CUE_PAD + CUE_SLOT + CUE_GAP).max(COMPACT_PAD);
        assert_eq!(compact_width_for(40.0, false, true), 40.0 + 2.0 * side);
        assert_eq!(compact_width_for(40.0, true, false), 40.0 + 2.0 * side);
        assert_eq!(compact_width_for(40.0, true, true), 40.0 + 2.0 * side);
        assert!((compact_width_for(46.0, true, true) - 158.0).abs() < 0.01);
    }

    #[test]
    fn twelve_hour_clock_says_morning_or_afternoon() {
        assert_eq!(time_text(14, 5, false), (None, "14:05".to_string()));
        assert_eq!(time_text(9, 5, false), (None, "09:05".to_string()));
        assert_eq!(time_text(0, 5, true), (Some("上午"), "12:05".to_string()));
        assert_eq!(time_text(9, 5, true), (Some("上午"), "9:05".to_string()));
        assert_eq!(time_text(11, 59, true), (Some("上午"), "11:59".to_string()));
        assert_eq!(time_text(12, 0, true), (Some("下午"), "12:00".to_string()));
        assert_eq!(time_text(14, 5, true), (Some("下午"), "2:05".to_string()));
        assert_eq!(time_text(23, 30, true), (Some("下午"), "11:30".to_string()));
    }

    #[test]
    fn english_puts_am_pm_after_the_time() {
        crate::i18n::set(crate::i18n::Lang::En);
        assert_eq!(time_text(14, 5, true), (Some("PM"), "2:05".to_string()));
        assert_eq!(time_text(0, 5, true), (Some("AM"), "12:05".to_string()));
        assert_eq!(time_string(14, 5, true), "2:05 PM");
        assert_eq!(time_string(14, 5, false), "14:05");
        crate::i18n::set(crate::i18n::Lang::Zh);
        assert_eq!(time_string(14, 5, true), "下午 2:05");
    }

    #[test]
    fn english_dates_in_the_same_four_styles() {
        crate::i18n::set(crate::i18n::Lang::En);
        assert_eq!(date_text(2026, 11, 23, 1, 0), "Mon, Nov 23");
        assert_eq!(date_text(2026, 11, 23, 1, 1), "Mon, Nov 23, 2026");
        assert_eq!(date_text(2026, 11, 23, 1, 2), "Mon 2026/11/23");
        assert_eq!(date_text(2026, 11, 23, 1, 3), "Mon 11/23");
        assert_eq!(date_text(2026, 1, 4, 0, 0), "Sun, Jan 4");
        assert_eq!(date_text(2026, 11, 23, 1, 9), "Mon, Nov 23");
        crate::i18n::set(crate::i18n::Lang::Zh);
    }

    #[test]
    fn date_formats_cycle_through_four_styles() {
        // 2026-11-23 is a Monday (wDayOfWeek 1).
        assert_eq!(date_text(2026, 11, 23, 1, 0), "11月23日 週一");
        assert_eq!(date_text(2026, 11, 23, 1, 1), "2026年11月23日 週一");
        assert_eq!(date_text(2026, 11, 23, 1, 2), "2026/11/23 週一");
        assert_eq!(date_text(2026, 11, 23, 1, 3), "11/23 週一");
        assert_eq!(date_text(2026, 1, 4, 0, 2), "2026/01/04 週日");
        assert_eq!(DATE_FORMATS, 4);
        // Out of range (a hand-edited config) falls back to the first.
        assert_eq!(date_text(2026, 11, 23, 1, 9), "11月23日 週一");
    }

    #[test]
    fn calendar_sits_right_of_the_clock() {
        let r = rect(0.0, 0.0, 400.0, 140.0);
        let (clock, cal) = split(r);
        assert_eq!(cal.right, 400.0 - 12.0);
        assert!((cal.right - cal.left - 7.0 * CAL_COL).abs() < 1e-4);
        assert!(clock.right <= cal.left - 8.0 && clock.left == 0.0);
        assert!(clock.right - clock.left >= 160.0, "room for 下午 12:59");
    }

    #[test]
    fn day_cells_fit_inside_the_calendar() {
        let r = rect(0.0, 0.0, 400.0, 140.0);
        let (_, cal) = split(r);
        let aug = crate::calendar::month_of(2026, 8, 15, 6); // 6 rows
        let first = day_cell(cal, aug, 1);
        let last = day_cell(cal, aug, 31);
        assert!(first.top >= cal.top + CAL_HEAD && last.bottom <= cal.bottom);
        assert!((first.left - (cal.left + 6.0 * CAL_COL)).abs() < 1e-4, "Saturday column");
        assert!(last.bottom - last.top >= CAL_TODAY, "the today circle fits a row");
    }

    #[test]
    fn long_dates_shrink_to_fit() {
        assert_eq!(fit_size(100.0, 150.0, 14.0, 10.0), 14.0);
        assert!((fit_size(200.0, 150.0, 14.0, 10.0) - 10.5).abs() < 1e-4);
        assert_eq!(fit_size(400.0, 150.0, 14.0, 10.0), 10.0);
    }

    #[test]
    fn compact_time_sits_a_little_above_centre() {
        let r = rect(0.0, 0.0, 200.0, 32.0);
        let t = time_rect(r);
        assert!(TIME_RAISE > 0.0 && TIME_RAISE <= 3.0);
        assert_eq!((t.top, t.bottom), (-TIME_RAISE, 32.0 - TIME_RAISE));
        assert_eq!((t.left, t.right), (0.0, 200.0));
    }
}
