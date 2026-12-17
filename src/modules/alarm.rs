//! Alarm page: meeting reminders sorted by time, with the shared lead and
//! sound options as two chips in the header, a ＋ that asks the App for the
//! input box (it takes the top row, pushing the alarms down) and × on every
//! row. Its colour is lemon.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::{expanded_area as area, Module, Point};
use crate::alarm::{self, breath, is_tomorrow, ring_text, lead_text, next_lead, next_sound, parse_input, sound_text, AlarmList};
use crate::config::Prefs;
use crate::i18n::t;
use crate::modules::clock::time_string;
use crate::render::{rect, rgb, Align, Color, DrawCtx, Rect, WEIGHT_BOLD, WEIGHT_MEDIUM, WEIGHT_REGULAR, WEIGHT_SEMIBOLD};

use crate::theme::{CHIP, FG as WHITE, FG2 as SECONDARY, FG3 as TERTIARY};
/// The "can't read that time" hint.
const ERROR: Color = rgb(0xFF8A80, 0.9);
/// The page's colour: the title and the icon.
pub const LEMON: Color = rgb(0xF2D36B, 1.0);
const PAD: f32 = 20.0;
const HEADER_Y: f32 = 14.0;
/// The page icon before the title, and its room.
const ICON_W: f32 = 22.0;
const ROW_Y: f32 = 44.0;
const ROW_H: f32 = 23.0;
pub const ROWS: usize = 4;
const ADD: f32 = 26.0;
/// Chip widths fit the longest choice (「提前 10 分」, 「持續鈴聲」), so the
/// click targets don't move as the choice changes.
const LEAD_W: f32 = 76.0;
const SOUND_W: f32 = 66.0;
const CHIP_H: f32 = 20.0;
const CHIP_GAP: f32 = 6.0;
const CHIP_SIZE: f32 = 11.5;
/// How long the hint for unreadable input stays.
const ERROR_FOR: Duration = Duration::from_secs(3);

/// An alarm going off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ringing {
    pub since_ms: u64,
    pub last_beep_ms: Option<u64>,
}

/// Shared between the App (adds from the input box) and the module.
#[derive(Default)]
pub struct AlarmState {
    pub list: AlarmList,
    /// Set when ＋ was clicked; the App opens the input box and clears it.
    pub want_input: bool,
    /// The input box is open in the top row.
    pub inputting: bool,
    /// A chip changed `Prefs`; the App saves the config and clears it.
    pub options_changed: bool,
    /// Until when the top row says the input could not be read; cleared
    /// by the page's `tick`.
    pub error_until: Option<Instant>,
    /// An alarm is going off: the page takes over the open pill.
    pub ringing: Option<Ringing>,
    /// Never write `alarms.json` (tests).
    pub no_save: bool,
}

impl AlarmState {
    pub fn load() -> Self {
        AlarmState { list: alarm::load(), ..Default::default() }
    }

    /// Persist the list; failures are only logged in debug builds.
    pub fn save(&self) {
        if self.no_save {
            return;
        }
        if let Err(e) = alarm::save(&self.list) {
            if cfg!(debug_assertions) {
                eprintln!("islet: saving alarms failed: {e}");
            }
        }
    }

    /// Add an alarm from the input box's text, or show the hint for a few
    /// seconds when the time can't be read.
    pub fn add_text(&mut self, text: &str, now: Instant, lead: u8) {
        match parse_input(text) {
            Some(p) => {
                self.list.add(&p, alarm::now_min(), lead);
                self.error_until = None;
                self.save();
            }
            None => self.error_until = Some(now + ERROR_FOR),
        }
    }

    /// The hint shows until `tick` clears it (not by the clock), so the
    /// drawn rows and the click targets always agree.
    fn error_shown(&self) -> bool {
        self.error_until.is_some()
    }
}

/// What a click on the page hits.
#[derive(Debug, PartialEq, Eq)]
pub enum Hit {
    Add,
    Lead,
    Sound,
    /// The × on the n-th alarm shown (not counting the input row).
    Delete(usize),
}

/// The ＋ button, in `area`'s coordinates.
fn add_button(area: Rect) -> Rect {
    rect(area.right - PAD - ADD, area.top + HEADER_Y - 2.0, ADD, ADD)
}

/// The chips sit on the ＋ button's centre line, to its left.
fn sound_chip(area: Rect) -> Rect {
    let a = add_button(area);
    let cy = (a.top + a.bottom) / 2.0;
    rect(a.left - 8.0 - SOUND_W, cy - CHIP_H / 2.0, SOUND_W, CHIP_H)
}

fn lead_chip(area: Rect) -> Rect {
    let s = sound_chip(area);
    rect(s.left - CHIP_GAP - LEAD_W, s.top, LEAD_W, CHIP_H)
}

fn row_rect(area: Rect, row: usize) -> Rect {
    rect(area.left + PAD - 6.0, area.top + ROW_Y + row as f32 * ROW_H, area.right - area.left - 2.0 * PAD + 12.0, ROW_H)
}

/// The × on a row.
fn delete_rect(area: Rect, row: usize) -> Rect {
    let r = row_rect(area, row);
    rect(r.right - 26.0, r.top, 26.0, ROW_H)
}

/// Where the input box goes, in window DIPs: the whole top row.
pub fn input_rect() -> Rect {
    row_rect(area(), 0)
}

/// `rows` alarms are shown from display row `first` (1 while the input box
/// or the hint takes the top row). Only the × on a row is a target.
pub fn hit(area: Rect, p: Point, rows: usize, first: usize) -> Option<Hit> {
    let inside = |r: Rect| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom;
    if inside(add_button(area)) {
        return Some(Hit::Add);
    }
    if inside(lead_chip(area)) {
        return Some(Hit::Lead);
    }
    if inside(sound_chip(area)) {
        return Some(Hit::Sound);
    }
    (0..rows).find(|&row| inside(delete_rect(area, first + row))).map(Hit::Delete)
}

pub struct AlarmModule {
    state: Rc<RefCell<AlarmState>>,
    prefs: Rc<Cell<Prefs>>,
    /// The local day last ticked, so 「明天」 labels redraw after midnight.
    day: Option<i64>,
}

impl AlarmModule {
    pub fn new(state: Rc<RefCell<AlarmState>>, prefs: Rc<Cell<Prefs>>) -> Self {
        AlarmModule { state, prefs, day: None }
    }

    /// Alarm indices on the rows (by time), how many more don't fit, and
    /// the display row they start at.
    fn shown(&self) -> (Vec<usize>, usize, usize) {
        let st = self.state.borrow();
        let first = usize::from(st.inputting || st.error_shown());
        let fit = ROWS - first;
        let order = st.list.order();
        let more = order.len().saturating_sub(fit);
        (order.into_iter().take(fit).collect(), more, first)
    }
}

impl AlarmModule {
    /// The alarm going off: its name large in the middle, how long until
    /// the meeting below, and a lemon outline that breathes.
    fn draw_ringing(&self, ctx: &mut DrawCtx, r: Rect, ring: Ringing) {
        let st = self.state.borrow();
        let prefs = self.prefs.get();
        let now_min = alarm::now_min();
        let due = st.list.due(now_min, prefs.alarm_lead);
        let alpha = breath(crate::timeline::mono_ms().saturating_sub(ring.since_ms));
        ctx.stroke_pill(rect(r.left + 6.0, r.top + 6.0, r.right - r.left - 12.0, r.bottom - r.top - 12.0), 22.0, 2.0, LEMON, alpha);
        let Some(&i) = due.first() else { return };
        let al = &st.list.alarms[i];
        let cy = (r.top + r.bottom) / 2.0;
        let w = r.right - r.left - 2.0 * PAD;
        ctx.text(al.label(), rect(r.left + PAD, cy - 30.0, w, 36.0), 26.0, WEIGHT_BOLD, WHITE, Align::Center);
        let time = time_string(al.hour.into(), al.minute.into(), prefs.clock_12h);
        let mut line = ring_text(al.at_min(), now_min, &time);
        if due.len() > 1 {
            line += &if crate::i18n::en() {
                format!(" · {} more", due.len() - 1)
            } else {
                format!("・還有 {} 個", due.len() - 1)
            };
        }
        ctx.text(&line, rect(r.left + PAD, cy + 10.0, w, 22.0), 14.0, WEIGHT_MEDIUM, LEMON, Align::Center);
    }
}

/// A faint chip with centred text, like the settings page's date chip.
fn chip(ctx: &mut DrawCtx, r: Rect, s: &str) {
    ctx.pressable(r, |ctx| {
        ctx.fill_pill(r, CHIP_H / 2.0, CHIP, 1.0);
        ctx.text(s, r, CHIP_SIZE, WEIGHT_MEDIUM, WHITE, Align::Center);
    });
}

impl Module for AlarmModule {
    fn id(&self) -> &'static str {
        "alarm"
    }

    /// Redraw once when the hint for unreadable input runs out, and when
    /// the date changes (「明天」 becomes today).
    fn tick(&mut self, now: Instant) -> bool {
        let day = alarm::now_min().div_euclid(1440);
        let new_day = self.day.replace(day).is_some_and(|d| d != day);
        let mut st = self.state.borrow_mut();
        if st.error_until.is_some_and(|t| now >= t) {
            st.error_until = None;
            return true;
        }
        new_day
    }

    /// Always a page; the first one while an alarm rings. Never takes the
    /// resting pill.
    fn priority(&self) -> Option<u8> {
        Some(if self.state.borrow().ringing.is_some() { 20 } else { 0 })
    }

    fn rests_compact(&self) -> bool {
        false
    }

    fn compact_width(&self, _ctx: &mut DrawCtx) -> f32 {
        0.0
    }

    fn draw_compact(&self, _ctx: &mut DrawCtx, _r: Rect) {}

    fn draw_expanded(&self, ctx: &mut DrawCtx, r: Rect) {
        if let Some(ring) = self.state.borrow().ringing {
            self.draw_ringing(ctx, r, ring);
            return;
        }
        let (rows, more, first) = self.shown();
        let st = self.state.borrow();
        let prefs = self.prefs.get();

        // Header: title, +N (or the input format while typing), chips, ＋.
        let title = t("鬧鐘", "Alarms");
        self.draw_icon(ctx, rect(r.left + PAD, r.top + HEADER_Y + 3.0, 16.0, 16.0), LEMON);
        let title_w = ICON_W + ctx.measure(title, 15.0, WEIGHT_SEMIBOLD);
        ctx.text(title, rect(r.left + PAD + ICON_W, r.top + HEADER_Y, title_w - ICON_W + 2.0, 22.0), 15.0, WEIGHT_SEMIBOLD, WHITE, Align::Left);
        // The edit box can't show a placeholder, so while typing the format
        // goes here, unless the count of hidden alarms needs the place.
        let note = if more > 0 {
            Some(format!("+{more}"))
        } else {
            st.inputting.then(|| t("例如 14:30 週會", "e.g. 2:30 pm standup").to_string())
        };
        if let Some(note) = note {
            let x = r.left + PAD + title_w + 10.0;
            let w = lead_chip(r).left - 6.0 - x;
            ctx.text(&note, rect(x, r.top + HEADER_Y + 2.0, w, 20.0), 11.5, WEIGHT_REGULAR, TERTIARY, Align::Left);
        }
        chip(ctx, lead_chip(r), &lead_text(prefs.alarm_lead));
        chip(ctx, sound_chip(r), sound_text(prefs.alarm_sound));
        let a = add_button(r);
        ctx.pressable(a, |ctx| {
            ctx.fill_pill(a, ADD / 2.0, CHIP, 1.0);
            let (ax, ay) = ((a.left + a.right) / 2.0, (a.top + a.bottom) / 2.0);
            ctx.fill_pill(rect(ax - 6.0, ay - 1.0, 12.0, 2.0), 1.0, WHITE, 1.0);
            ctx.fill_pill(rect(ax - 1.0, ay - 6.0, 2.0, 12.0), 1.0, WHITE, 1.0);
        });

        // The top row holds the input box (its own window) or the hint.
        if !st.inputting && st.error_shown() {
            let rr = row_rect(r, 0);
            let x = r.left + PAD;
            ctx.text(t("看不懂時間，例如 14:30 週會", "Can't read the time, e.g. 2:30 pm standup"), rect(x, rr.top, rr.right - x, ROW_H), 13.0, WEIGHT_MEDIUM, ERROR, Align::Left);
        }

        if st.list.alarms.is_empty() {
            if first == 0 {
                let msg = rect(r.left, r.top + ROW_Y + 10.0, r.right - r.left, 40.0);
                ctx.text(t("按 ＋ 設定會議提醒", "Press ＋ to set a meeting reminder"), msg, 13.0, WEIGHT_REGULAR, TERTIARY, Align::Center);
            }
            return;
        }

        let now_min = alarm::now_min();
        for (row, &i) in rows.iter().enumerate() {
            let al = &st.list.alarms[i];
            let rr = row_rect(r, first + row);
            // Text stops short of the ×.
            let right = rr.right - 30.0;
            let mut x = r.left + PAD;
            if is_tomorrow(al, now_min) {
                x += ctx.text(t("明天", "Tomorrow"), rect(x, rr.top, right - x, ROW_H), 13.0, WEIGHT_MEDIUM, TERTIARY, Align::Left) + 6.0;
            }
            let time = time_string(al.hour.into(), al.minute.into(), prefs.clock_12h);
            x += ctx.text(&time, rect(x, rr.top, (right - x).max(0.0), ROW_H), 13.0, WEIGHT_MEDIUM, WHITE, Align::Left) + 10.0;
            if x < right {
                ctx.text(al.label(), rect(x, rr.top, right - x, ROW_H), 13.0, WEIGHT_MEDIUM, SECONDARY, Align::Left);
            }
            ctx.text("×", delete_rect(r, first + row), 15.0, WEIGHT_REGULAR, TERTIARY, Align::Center);
        }
    }

    /// A bell in lemon: a knob, a dome flaring at the rim, a clapper.
    fn icon_hue(&self) -> Color {
        LEMON
    }

    fn draw_icon(&self, ctx: &mut DrawCtx, r: Rect, color: Color) {
        let c = color;
        let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        let pts: Vec<(f32, f32)> = bell_outline().iter().map(|&(x, y)| (cx + x, cy + y)).collect();
        ctx.stroke_polyline(&pts, 1.4, c, 1.0);
        ctx.stroke_polyline(&[(cx - 1.4, cy + 6.6), (cx + 1.4, cy + 6.6)], 1.4, c, 1.0);
    }

    fn on_click(&mut self, p: Point) -> bool {
        let (rows, _, first) = self.shown();
        let mut st = self.state.borrow_mut();
        match hit(area(), p, rows.len(), first) {
            Some(Hit::Add) => st.want_input = !st.inputting,
            Some(Hit::Lead) => {
                let mut prefs = self.prefs.get();
                prefs.alarm_lead = next_lead(prefs.alarm_lead);
                self.prefs.set(prefs);
                st.options_changed = true;
            }
            Some(Hit::Sound) => {
                let mut prefs = self.prefs.get();
                prefs.alarm_sound = next_sound(prefs.alarm_sound);
                self.prefs.set(prefs);
                st.options_changed = true;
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

/// The bell icon's outline around (0, 0), closed: two straight sides, a
/// round top and a flared rim. The clapper is a short line under it.
fn bell_outline() -> Vec<(f32, f32)> {
    const R: f32 = 4.2;
    let mut pts = vec![(-R, 3.2), (-R, -0.8)];
    for k in 1..12 {
        let a = std::f32::consts::PI * (1.0 + k as f32 / 12.0);
        pts.push((R * a.cos(), -0.8 + R * a.sin()));
    }
    pts.extend([(R, -0.8), (R, 3.2), (5.5, 4.5), (-5.5, 4.5), (-R, 3.2)]);
    pts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bell_is_a_closed_symmetric_outline() {
        let p = bell_outline();
        assert_eq!(p.first(), p.last(), "closed");
        for &(x, y) in &p {
            assert!(p.iter().any(|&(u, v)| (u + x).abs() < 1e-3 && (v - y).abs() < 1e-3), "mirror of ({x}, {y})");
            assert!(x.abs() <= 6.0 && y.abs() <= 6.0, "inside the 16 DIP icon");
        }
    }

    fn centre(r: Rect) -> Point {
        Point { x: (r.left + r.right) / 2.0, y: (r.top + r.bottom) / 2.0 }
    }

    #[test]
    fn header_controls_are_hit() {
        let a = area();
        assert_eq!(hit(a, centre(add_button(a)), 0, 0), Some(Hit::Add));
        assert_eq!(hit(a, centre(lead_chip(a)), 0, 0), Some(Hit::Lead));
        assert_eq!(hit(a, centre(sound_chip(a)), 0, 0), Some(Hit::Sound));
    }

    #[test]
    fn only_the_cross_deletes() {
        let a = area();
        assert_eq!(hit(a, centre(delete_rect(a, 2)), 3, 0), Some(Hit::Delete(2)));
        assert_eq!(hit(a, centre(row_rect(a, 2)), 3, 0), None, "the row itself does nothing");
        assert_eq!(hit(a, centre(delete_rect(a, 3)), 3, 0), None, "no row there");
        assert_eq!(hit(a, centre(delete_rect(a, 1)), 2, 1), Some(Hit::Delete(0)), "input box takes the top row");
    }

    #[test]
    fn layout_fits_without_overlap() {
        let a = area();
        assert!(row_rect(a, ROWS - 1).bottom <= a.bottom);
        let (add, lead, sound) = (add_button(a), lead_chip(a), sound_chip(a));
        assert!(lead.right <= sound.left && sound.right <= add.left);
        assert!(lead.left >= a.left + 60.0, "chips leave room for the 鬧鐘 title");
    }

    #[test]
    fn bad_input_shows_the_hint_for_three_seconds() {
        let mut st = AlarmState { no_save: true, ..Default::default() };
        let t = Instant::now();
        st.add_text("25:00 會", t, 5);
        assert!(st.list.alarms.is_empty());
        assert_eq!(st.error_until, Some(t + Duration::from_secs(3)));
        st.add_text("14:30 會", t, 5);
        assert_eq!(st.list.alarms.len(), 1);
        assert_eq!(st.error_until, None);
    }

    fn prefs() -> Prefs {
        Prefs { show_todo: true, show_claude: true, claude_ring: true, claude_online: false, claude_notify: true, clock_12h: false, date_format: 0, clock_calendar: true, show_hardware: true, autostart: false, alarm_lead: 5, alarm_sound: 1 }
    }

    /// 16:00 added before 09:00, so display order differs from list order.
    fn module(error_until: Option<Instant>) -> (AlarmModule, Rc<RefCell<AlarmState>>) {
        let mut st = AlarmState { no_save: true, error_until, ..Default::default() };
        let morning = alarm::local_min(2026, 11, 24, 8, 0);
        for h in [16, 9] {
            st.list.add(&alarm::Parsed { hour: h, minute: 0, label: String::new() }, morning, 5);
        }
        let st = Rc::new(RefCell::new(st));
        (AlarmModule::new(st.clone(), Rc::new(Cell::new(prefs()))), st)
    }

    fn hours(st: &Rc<RefCell<AlarmState>>) -> Vec<u8> {
        st.borrow().list.alarms.iter().map(|a| a.hour).collect()
    }

    #[test]
    fn cross_on_the_top_row_deletes_the_earliest() {
        let (mut m, st) = module(None);
        assert!(m.on_click(centre(delete_rect(area(), 0))));
        assert_eq!(hours(&st), [16]);
    }

    #[test]
    fn an_expired_hint_keeps_its_row_until_the_tick_clears_it() {
        // Drawn with the hint still in the top row: the earliest alarm sits
        // on display row 1 until `tick` clears the hint and redraws.
        let (mut m, st) = module(Some(Instant::now() - Duration::from_millis(10)));
        assert_eq!(m.shown().2, 1);
        assert!(m.on_click(centre(delete_rect(area(), 1))));
        assert_eq!(hours(&st), [16]);
        assert!(m.tick(Instant::now()));
        assert_eq!(m.shown().2, 0);
        assert!(!m.tick(Instant::now()));
    }
}
