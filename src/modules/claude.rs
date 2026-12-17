//! Claude Monitor page: Claude Code usage from the local logs. A worker
//! thread rescans `%USERPROFILE%\.claude\projects` every 30 s; the page
//! shows the running 5-hour window and the week since the
//! weekly reset (tokens, replies, time to reset), plus today's total. When
//! the status line script has left the plan's official % used
//! (`limits.rs`) and its window has not reset yet, the rows show that %
//! and its reset time instead. With consent (`claude_online`) the worker
//! also asks Anthropic's usage endpoint every 5 minutes (`claude_api.rs`):
//! the newer of the two official readings is shown, plus this week's share
//! by product.

use std::path::PathBuf;

use crate::i18n::{en, t};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::Win32::System::SystemInformation::GetLocalTime;

use super::{Module, Point};
use crate::render::{rect, rgb, Align, Color, DrawCtx, Rect, WEIGHT_MEDIUM, WEIGHT_REGULAR, WEIGHT_SEMIBOLD};
use crate::config::{Prefs, WeeklyReset};
use crate::glyph;
use crate::claude_api::{self, Product};
use crate::limits::{self, Limits};
use crate::usage::{
    self, fmt_left, fmt_left_days, fmt_tokens, next_weekly_reset, Scanner, Snapshot, WEEK_MS, WINDOW_MS,
};

/// Warm cream text and Claude's orange.
pub(crate) use crate::theme::{FG as CREAM, FG2 as SECONDARY, FG3 as TERTIARY, TRACK};
pub(crate) const ORANGE: Color = rgb(0xD97757, 1.0);
const PAD: f32 = 20.0;
const RESCAN: Duration = Duration::from_secs(30);
/// Between requests to the usage endpoint.
const API_EVERY: Duration = Duration::from_secs(5 * 60);

/// Unix ms now.
fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// Local time minus UTC, in ms (from the local clock vs. the system clock).
fn local_offset_ms() -> i64 {
    let t = unsafe { GetLocalTime() };
    let local = usage::civil_ms(
        t.wYear as i64,
        t.wMonth as i64,
        t.wDay as i64,
        t.wHour as i64,
        t.wMinute as i64,
        t.wSecond as i64,
        t.wMilliseconds as i64,
    );
    // Round to the minute: the two clock reads are a few µs apart.
    ((local - now_ms()) as f64 / 60_000.0).round() as i64 * 60_000
}

/// Unix ms of the last local midnight.
fn today_start(now: i64, offset: i64) -> i64 {
    (now + offset).div_euclid(86_400_000) * 86_400_000 - offset
}

/// Local time of day for Unix ms `t`, in the clock's format
/// (`HH:MM`, or `下午 h:mm` in 12-hour mode).
fn local_hhmm(t: i64, offset: i64, h12: bool) -> String {
    let m = (t + offset).rem_euclid(86_400_000) / 60_000;
    super::clock::time_string((m / 60) as u16, (m % 60) as u16, h12)
}

/// What the worker last read: the local counts, the newest official
/// limits, and this week's products (from the endpoint only).
#[derive(Clone, Debug, PartialEq)]
struct State {
    snap: Snapshot,
    limits: Option<Limits>,
    products: Vec<Product>,
}

/// The newer of two official readings.
fn newest(a: Option<Limits>, b: Option<Limits>) -> Option<Limits> {
    match (a, b) {
        (Some(a), Some(b)) => Some(if b.written_at > a.written_at { b } else { a }),
        (a, b) => a.or(b),
    }
}

/// `Claude Code 92%・Cowork 8%` (share of this week's usage).
fn products_line(products: &[Product], en: bool) -> String {
    let sep = if en { " · " } else { "・" };
    products.iter().map(|p| format!("{} {}%", p.name, p.percent.round() as i64)).collect::<Vec<_>>().join(sep)
}

#[derive(Default)]
struct Shared {
    state: Mutex<Option<State>>,
    generation: AtomicU64,
    /// The page or the ring is on: the thread reads the logs. Off, it
    /// reads nothing and waits to be woken.
    wanted: AtomicBool,
    /// The usage endpoint may be asked (`claude_online`).
    online: AtomicBool,
    /// Ask the endpoint on the next pass, without waiting 5 minutes.
    ask_now: AtomicBool,
}

fn logs_root() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".claude").join("projects"))
}

/// `週一 00:00` (or `週一 上午 12:00`; `Mon 00:00`) for Unix ms `t`.
fn local_weekday_hhmm(t: i64, offset: i64, h12: bool) -> String {
    const NAMES: [&str; 7] = ["一", "二", "三", "四", "五", "六", "日"];
    let day = (t + offset).div_euclid(86_400_000);
    // 1970-01-01 was a Thursday.
    let wd = (day + 3).rem_euclid(7) as usize;
    if crate::i18n::en() {
        // WEEKDAYS_EN starts on Sunday.
        return format!("{} {}", super::clock::WEEKDAYS_EN[(wd + 1) % 7], local_hhmm(t, offset, h12));
    }
    format!("週{} {}", NAMES[wd], local_hhmm(t, offset, h12))
}

/// How far the running 5-hour window has gone (0..1), for the ring the
/// clock draws next to the time; None while no window runs. Set by the
/// Claude module on every tick.
pub type UsageRing = Rc<Cell<Option<f32>>>;

/// The ring's fill at `now`: the official 5-hour % used while it is
/// current, else how far the local window has run; None when neither.
fn ring_fraction(window: Option<&usage::Window>, limits: Option<&Limits>, now: i64) -> Option<f32> {
    if let Some(l) = limits.and_then(|l| l.five_hour_at(now)) {
        return Some((l.used / 100.0).clamp(0.0, 1.0));
    }
    let w = window.filter(|w| now < w.end)?;
    Some(((now - w.start) as f32 / WINDOW_MS as f32).clamp(0.0, 1.0))
}

/// Points along a circle of radius `rad` around `(cx, cy)`, clockwise from
/// 12 o'clock, covering `frac` of a turn (clamped to 0..1).
fn arc_points(cx: f32, cy: f32, rad: f32, frac: f32) -> Vec<(f32, f32)> {
    let frac = frac.clamp(0.0, 1.0);
    if frac <= 0.0 {
        return Vec::new();
    }
    let steps = ((48.0 * frac).ceil() as usize).max(2);
    (0..=steps)
        .map(|i| {
            let a = std::f32::consts::TAU * frac * i as f32 / steps as f32 - std::f32::consts::FRAC_PI_2;
            (cx + rad * a.cos(), cy + rad * a.sin())
        })
        .collect()
}

/// The usage ring: a faint orange track and the elapsed part in full
/// orange, `size` DIPs across.
pub fn draw_ring(ctx: &mut DrawCtx, cx: f32, cy: f32, size: f32, frac: f32) {
    const WIDTH: f32 = 2.8;
    let rad = (size - WIDTH) / 2.0;
    ctx.stroke_pill(rect(cx - rad, cy - rad, 2.0 * rad, 2.0 * rad), rad, WIDTH, ORANGE, 0.28);
    ctx.stroke_polyline(&arc_points(cx, cy, rad, frac), WIDTH, ORANGE, 1.0);
}

/// The next weekly reset: the official one while it is current, else the
/// one set in `config.json`.
fn week_end(limits: Option<&Limits>, now: i64, offset: i64, weekly: WeeklyReset) -> i64 {
    match limits.and_then(|l| l.seven_day_at(now)) {
        Some(l) => l.resets_at,
        None => next_weekly_reset(now, weekly.weekday, weekly.hour, offset),
    }
}

fn spawn(shared: Arc<Shared>, weekly: WeeklyReset) -> Option<std::thread::Thread> {
    let spawned = std::thread::Builder::new().name("islet-claude".into()).spawn(move || {
        // WinRT for the HTTP client.
        unsafe {
            let _ = windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED);
        }
        let mut scanner = Scanner::default();
        let mut api: Option<claude_api::Usage> = None;
        let mut asked: Option<Instant> = None;
        loop {
            if !shared.wanted.load(Ordering::SeqCst) {
                // Woken (unpark) as soon as the page or ring is switched on.
                std::thread::park_timeout(RESCAN);
                continue;
            }
            if shared.online.load(Ordering::SeqCst) {
                let due = asked.is_none_or(|t| t.elapsed() >= API_EVERY);
                if shared.ask_now.swap(false, Ordering::SeqCst) || due {
                    asked = Some(Instant::now());
                    // A failed request keeps the last good reading.
                    if let Some(u) = claude_api::fetch(now_ms()) {
                        api = Some(u);
                    }
                }
            } else {
                // Switched off: forget what the endpoint said.
                api = None;
                asked = None;
            }
            let limits = newest(limits::read(), api.as_ref().map(|u| u.limits));
            let products = api
                .as_ref()
                .filter(|u| u.limits.seven_day_at(now_ms()).is_some())
                .map_or_else(Vec::new, |u| u.products.clone());
            let snap = match logs_root().filter(|r| r.is_dir()) {
                Some(root) => {
                    // The week reaches furthest back: at most 7 days.
                    let since = SystemTime::now() - Duration::from_secs(8 * 24 * 3600);
                    let entries = scanner.scan(&root, since);
                    let now = now_ms();
                    let offset = local_offset_ms();
                    let end = week_end(limits.as_ref(), now, offset, weekly);
                    usage::snapshot(&entries, now, today_start(now, offset), end - WEEK_MS, true)
                }
                None => Snapshot::default(),
            };
            let state = State { snap, limits, products };
            if let Ok(mut g) = shared.state.lock() {
                if g.as_ref() != Some(&state) {
                    *g = Some(state);
                    shared.generation.fetch_add(1, Ordering::SeqCst);
                }
            }
            std::thread::park_timeout(RESCAN);
        }
    });
    spawned.ok().map(|h| h.thread().clone())
}

pub struct ClaudeModule {
    shared: Arc<Shared>,
    weekly: WeeklyReset,
    ring: UsageRing,
    prefs: Rc<Cell<Prefs>>,
    /// The worker, to wake when reading is switched back on.
    worker: Option<std::thread::Thread>,
    seen_gen: u64,
    /// Minute of the last countdown redraw.
    minute: i64,
}

impl ClaudeModule {
    pub fn new(weekly: WeeklyReset, ring: UsageRing, prefs: Rc<Cell<Prefs>>) -> Self {
        let shared = Arc::new(Shared::default());
        shared.wanted.store(wanted(&prefs.get()), Ordering::SeqCst);
        shared.online.store(prefs.get().claude_online, Ordering::SeqCst);
        let worker = spawn(shared.clone(), weekly);
        ClaudeModule { shared, weekly, ring, prefs, worker, seen_gen: 0, minute: 0 }
    }
}

/// The logs are read only while the page or the ring is on.
fn wanted(p: &Prefs) -> bool {
    p.show_claude || p.claude_ring
}

impl ClaudeModule {
    /// Follow the settings: tell the worker whether to read, and wake it
    /// at once when reading is switched back on.
    fn follow_prefs(&self) {
        let p = self.prefs.get();
        let on = wanted(&p);
        let woke = self.shared.wanted.swap(on, Ordering::SeqCst) != on && on;
        // Switching the lookup on asks at once.
        let asked = self.shared.online.swap(p.claude_online, Ordering::SeqCst) != p.claude_online && p.claude_online;
        if asked {
            self.shared.ask_now.store(true, Ordering::SeqCst);
        }
        if woke || asked {
            if let Some(w) = &self.worker {
                w.unpark();
            }
        }
    }
}

impl Module for ClaudeModule {
    fn id(&self) -> &'static str {
        "claude"
    }

    /// Redraw on a new scan, and each minute for the countdown; keeps the
    /// clock's usage ring current.
    fn tick(&mut self, _now: Instant) -> bool {
        self.follow_prefs();
        let state = self.shared.state.lock().ok().and_then(|g| g.clone());
        let (window, limits) = state.map_or((None, None), |s| (s.snap.window, s.limits));
        self.ring.set(ring_fraction(window.as_ref(), limits.as_ref(), now_ms()));
        let generation = self.shared.generation.load(Ordering::SeqCst);
        let minute = now_ms() / 60_000;
        let dirty = generation != self.seen_gen || minute != self.minute;
        self.seen_gen = generation;
        self.minute = minute;
        dirty
    }

    /// A page unless switched off in settings.
    fn priority(&self) -> Option<u8> {
        self.prefs.get().show_claude.then_some(0)
    }

    fn rests_compact(&self) -> bool {
        false
    }

    fn compact_width(&self, _ctx: &mut DrawCtx) -> f32 {
        0.0
    }

    fn draw_compact(&self, _ctx: &mut DrawCtx, _r: Rect) {}

    fn draw_expanded(&self, ctx: &mut DrawCtx, r: Rect) {
        let state = self.shared.state.lock().ok().and_then(|g| g.clone());
        let (l, right) = (r.left + PAD, r.right - PAD);
        draw_mark(ctx, l + 8.0, r.top + 25.0, 17.0, ORANGE);
        ctx.text("Claude Code", rect(l + 22.0, r.top + 14.0, 200.0, 22.0), 15.0, WEIGHT_SEMIBOLD, CREAM, Align::Left);

        let Some(State { snap, limits, products }) = state else {
            ctx.text(t("讀取中…", "Loading…"), rect(l, r.top + 50.0, right - l, 30.0), 13.0, WEIGHT_REGULAR, TERTIARY, Align::Left);
            return;
        };
        if !snap.found {
            ctx.text("找不到 Claude Code 的紀錄（%USERPROFILE%\\.claude）", rect(l, r.top + 50.0, right - l, 30.0), 12.5, WEIGHT_REGULAR, TERTIARY, Align::Left);
            return;
        }
        let now = now_ms();
        let offset = local_offset_ms();
        let h12 = self.prefs.get().clock_12h;
        let limits = limits.as_ref();
        // Top right: when the official % was last updated, else today's total.
        let official = limits.filter(|l| l.five_hour_at(now).is_some() || l.seven_day_at(now).is_some());
        let corner = match official {
            Some(l) if en() => format!("Official · updated {}", local_hhmm(l.written_at, offset, h12)),
            Some(l) => format!("官方用量・{} 更新", local_hhmm(l.written_at, offset, h12)),
            None if en() => format!("Today {} · {} replies", fmt_tokens(snap.today.0), snap.today.1),
            None => format!("今天 {}・{} 則", fmt_tokens(snap.today.0), snap.today.1),
        };
        ctx.text(&corner, rect(right - 180.0, r.top + 16.0, 180.0, 20.0), 11.5, WEIGHT_REGULAR, TERTIARY, Align::Right);

        // With products below, the rows move up to make room.
        let (y5, yw) = if products.is_empty() { (46.0, 92.0) } else { (40.0, 82.0) };
        draw_row(ctx, l, right, r.top + y5, t("5 小時", "5 hours"), &five_row(&snap, limits, now, offset, h12));
        let end = week_end(limits, now, offset, self.weekly);
        draw_row(ctx, l, right, r.top + yw, t("每週", "Weekly"), &week_row(&snap, limits, now, offset, h12, end));
        if !products.is_empty() {
            let y = r.top + 118.0;
            ctx.text(t("各產品", "Products"), rect(l, y, 60.0, 20.0), 11.5, WEIGHT_MEDIUM, SECONDARY, Align::Left);
            let x = l + 54.0;
            ctx.text(&products_line(&products, en()), rect(x, y, right - x, 20.0), 11.5, WEIGHT_REGULAR, TERTIARY, Align::Left);
        }
    }

    /// The Claude symbol, in its orange.
    fn icon_hue(&self) -> Color {
        ORANGE
    }

    fn draw_icon(&self, ctx: &mut DrawCtx, r: Rect, color: Color) {
        let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        draw_mark(ctx, cx, cy, 15.0, color);
    }

    fn on_click(&mut self, _p: Point) -> bool {
        false
    }
}

/// One usage line: the big figure, a sub text (long form, then a shorter
/// one if space runs out), time to reset, and the bar's fill (0..1).
#[derive(Debug)]
struct Row {
    big: String,
    sub: [String; 2],
    fill: f32,
    reset: String,
}

/// Official: % used (bar = % used), with the local tokens beside it.
fn official_row(l: limits::Limit, tokens: u64, reset: String) -> Row {
    Row {
        big: format!("{}%", l.used.round() as i64),
        sub: if en() {
            [format!("used · {} tokens", fmt_tokens(tokens)), "used".into()]
        } else {
            [format!("已用・{} tokens", fmt_tokens(tokens)), "已用".into()]
        },
        fill: l.used / 100.0,
        reset,
    }
}

/// Local: tokens and replies (bar = time gone by).
fn local_row(tokens: u64, messages: u32, fill: f32, reset: String) -> Row {
    let sub = if en() {
        [format!("tokens · {messages} replies"), format!("{messages} replies")]
    } else {
        [format!("tokens・{messages} 則"), format!("{messages} 則")]
    };
    Row { big: fmt_tokens(tokens), sub, fill, reset }
}

/// `2 小時 14 分後重置・14:30` / `Resets in 2h 14m · 14:30`.
fn resets(left: String, at: String) -> String {
    if en() { format!("Resets in {left} · {at}") } else { format!("{left}後重置・{at}") }
}

fn five_row(snap: &Snapshot, limits: Option<&Limits>, now: i64, offset: i64, h12: bool) -> Row {
    let tokens = snap.window.as_ref().filter(|w| now < w.end).map_or(0, |w| w.tokens);
    if let Some(l) = limits.and_then(|l| l.five_hour_at(now)) {
        let reset = resets(fmt_left(l.resets_at - now), local_hhmm(l.resets_at, offset, h12));
        return official_row(l, tokens, reset);
    }
    match snap.window.as_ref().filter(|w| now < w.end) {
        Some(w) => local_row(
            w.tokens,
            w.messages,
            (now - w.start) as f32 / WINDOW_MS as f32,
            resets(fmt_left(w.end - now), local_hhmm(w.end, offset, h12)),
        ),
        None => local_row(0, 0, 0.0, t("下一則訊息開始新視窗", "Next message starts a new window").into()),
    }
}

/// `end` is the next weekly reset (`week_end`).
fn week_row(snap: &Snapshot, limits: Option<&Limits>, now: i64, offset: i64, h12: bool, end: i64) -> Row {
    let reset = resets(fmt_left_days(end - now), local_weekday_hhmm(end, offset, h12));
    match limits.and_then(|l| l.seven_day_at(now)) {
        Some(l) => official_row(l, snap.week.0, reset),
        None => local_row(snap.week.0, snap.week.1, 1.0 - (end - now) as f32 / WEEK_MS as f32, reset),
    }
}

fn draw_row(ctx: &mut DrawCtx, l: f32, right: f32, y: f32, label: &str, row: &Row) {
    ctx.text(label, rect(l, y, 52.0, 22.0), 12.5, WEIGHT_MEDIUM, SECONDARY, Align::Left);
    let x = l + 54.0;
    let w = ctx.measure(&row.big, 17.0, WEIGHT_SEMIBOLD);
    ctx.text(&row.big, rect(x, y - 1.0, w + 2.0, 24.0), 17.0, WEIGHT_SEMIBOLD, CREAM, Align::Left);
    // The reset text is right-aligned; the sub text gives way to it
    // (shorter, or gone) rather than running into it.
    let reset_w = ctx.measure(&row.reset, 11.5, WEIGHT_REGULAR);
    let sub_x = x + w + 6.0;
    let room = right - reset_w - 10.0 - sub_x;
    let sub = row.sub.iter().find(|t| ctx.measure(t, 11.5, WEIGHT_REGULAR) <= room);
    if let Some(sub) = sub {
        ctx.text(sub, rect(sub_x, y + 1.0, room.max(0.0) + 2.0, 22.0), 11.5, WEIGHT_REGULAR, TERTIARY, Align::Left);
    }
    ctx.text(&row.reset, rect(right - reset_w - 2.0, y + 1.0, reset_w + 2.0, 22.0), 11.5, WEIGHT_REGULAR, SECONDARY, Align::Right);
    let bar = y + 28.0;
    ctx.fill_pill(rect(l, bar, right - l, 5.0), 2.5, TRACK, 1.0);
    let k = row.fill.clamp(0.0, 1.0);
    if k > 0.0 {
        ctx.fill_pill(rect(l, bar, ((right - l) * k).max(5.0), 5.0), 2.5, ORANGE, 1.0);
    }
}

/// The Claude symbol, `size` DIPs across, centred on `(cx, cy)`.
pub(crate) fn draw_mark(ctx: &mut DrawCtx, cx: f32, cy: f32, size: f32, color: Color) {
    static OUTLINE: std::sync::OnceLock<Vec<(f32, f32)>> = std::sync::OnceLock::new();
    let outline = OUTLINE.get_or_init(|| glyph::parse_path(glyph::CLAUDE_MARK));
    ctx.fill_polygon(&glyph::fit(outline, 100.0, cx, cy, size), 0.0, color, 1.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: i64 = 3_600_000;

    use crate::claude_api::Product;
    use crate::limits::Limit;

    #[test]
    fn local_midnight_and_clock_time_follow_the_offset() {
        // 2026-11-22 01:30 UTC; Taipei (+8) is 09:30 that day.
        let now = usage::civil_ms(2026, 11, 22, 1, 30, 0, 0);
        let tpe = 8 * H;
        assert_eq!(today_start(now, tpe), usage::civil_ms(2026, 11, 21, 16, 0, 0, 0));
        assert_eq!(local_hhmm(now, tpe, false), "09:30");
        assert_eq!(today_start(now, 0), usage::civil_ms(2026, 11, 22, 0, 0, 0, 0));
        // West of UTC: 2026-11-21 20:30 in New York (-5).
        assert_eq!(local_hhmm(now, -5 * H, false), "20:30");
        assert_eq!(today_start(now, -5 * H), usage::civil_ms(2026, 11, 21, 5, 0, 0, 0));
        assert_eq!(local_weekday_hhmm(now, tpe, false), "週日 09:30");
        assert_eq!(local_weekday_hhmm(now, -5 * H, false), "週六 20:30");
        // 12-hour, like the clock.
        assert_eq!(local_hhmm(now, tpe, true), "上午 9:30");
        assert_eq!(local_hhmm(now, -5 * H, true), "下午 8:30");
        assert_eq!(local_weekday_hhmm(now, tpe, true), "週日 上午 9:30");
        assert_eq!(local_weekday_hhmm(now - 9 * H - 30 * 60_000, tpe, true), "週日 上午 12:00");
    }

    #[test]
    fn logs_are_read_only_while_the_page_or_ring_is_on() {
        let p = Prefs { show_todo: true, show_claude: true, claude_ring: true, claude_online: false, claude_notify: true, clock_12h: false, date_format: 0, clock_calendar: true, show_hardware: true, autostart: false, alarm_lead: 5, alarm_sound: 1 };
        assert!(wanted(&p));
        assert!(wanted(&Prefs { show_claude: false, ..p }));
        assert!(wanted(&Prefs { claude_ring: false, ..p }));
        assert!(!wanted(&Prefs { show_claude: false, claude_ring: false, ..p }));
    }

    #[test]
    fn ring_shows_how_far_the_window_has_run() {
        let w = usage::Window { start: 10 * H, end: 15 * H, tokens: 1, messages: 1 };
        assert_eq!(ring_fraction(Some(&w), None, 10 * H), Some(0.0));
        assert_eq!(ring_fraction(Some(&w), None, 12 * H + H / 2), Some(0.5));
        // Over: no ring.
        assert_eq!(ring_fraction(Some(&w), None, 15 * H), None);
        assert_eq!(ring_fraction(None, None, 12 * H), None);
    }

    fn official(five: Option<f32>, week: Option<f32>) -> Limits {
        Limits {
            written_at: 9 * H,
            five_hour: five.map(|used| Limit { used, resets_at: 14 * H }),
            seven_day: week.map(|used| Limit { used, resets_at: 100 * H }),
        }
    }

    #[test]
    fn ring_shows_the_official_share_used_while_it_is_current() {
        let w = usage::Window { start: 10 * H, end: 15 * H, tokens: 1, messages: 1 };
        let l = official(Some(25.0), None);
        assert_eq!(ring_fraction(Some(&w), Some(&l), 11 * H), Some(0.25));
        // No local window (e.g. only the web app was used): still shown.
        assert_eq!(ring_fraction(None, Some(&l), 11 * H), Some(0.25));
        // Over 100% stays a full ring.
        assert_eq!(ring_fraction(None, Some(&official(Some(130.0), None)), 11 * H), Some(1.0));
        // Past the official reset: back to the local window.
        assert_eq!(ring_fraction(Some(&w), Some(&l), 14 * H + H / 2), Some(0.9));
    }

    #[test]
    fn rows_use_the_official_percent_and_fall_back_to_local_counts() {
        let snap = Snapshot {
            window: Some(usage::Window { start: 10 * H, end: 15 * H, tokens: 12_300, messages: 4 }),
            today: (0, 0),
            week: (2_000_000, 50),
            found: true,
        };
        let l = official(Some(12.0), Some(40.5));
        let five = five_row(&snap, Some(&l), 11 * H, 0, false);
        assert_eq!(five.big, "12%");
        assert!((five.fill - 0.12).abs() < 1e-6);
        assert_eq!(five.sub, ["已用・12.3K tokens".to_string(), "已用".into()]);
        assert_eq!(five.reset, "3 小時 0 分後重置・14:00");
        // The official reset wins over the configured one.
        let weekly = WeeklyReset { weekday: 1, hour: 0 };
        assert_eq!(week_end(Some(&l), 11 * H, 0, weekly), 100 * H);
        assert_eq!(week_end(None, 11 * H, 0, weekly), next_weekly_reset(11 * H, 1, 0, 0));
        let week = week_row(&snap, Some(&l), 11 * H, 0, false, 100 * H);
        assert_eq!(week.big, "41%");
        assert!((week.fill - 0.405).abs() < 1e-6);
        assert_eq!(week.reset, "3 天 17 小時後重置・週一 04:00");

        // After the official 5-hour reset: local tokens and elapsed time.
        let five = five_row(&snap, Some(&l), 14 * H, 0, false);
        assert_eq!(five.big, "12.3K");
        assert!((five.fill - 0.8).abs() < 1e-6);
        assert_eq!(five.sub, ["tokens・4 則".to_string(), "4 則".into()]);
        // No file: the configured weekly reset.
        let week = week_row(&snap, None, 11 * H, 0, false, 200 * H);
        assert_eq!(week.big, "2.00M");
        assert_eq!(week.reset, "7 天 21 小時後重置・週五 08:00");
    }

    #[test]
    fn the_newer_official_reading_wins() {
        let file = Limits { written_at: 5, ..Limits::default() };
        let api = Limits { written_at: 9, ..Limits::default() };
        assert_eq!(newest(Some(file), Some(api)), Some(api));
        assert_eq!(newest(Some(api), Some(file)), Some(api));
        assert_eq!(newest(None, Some(file)), Some(file));
        assert_eq!(newest(Some(file), None), Some(file));
        assert_eq!(newest(None, None), None);
    }

    #[test]
    fn products_line_lists_each_share_of_the_week() {
        let p = |name: &str, percent: f32| Product { name: name.into(), percent, of_limit: 0.0 };
        let all = [p("Claude Code", 91.6), p("Chats", 0.0), p("Cowork", 8.4)];
        assert_eq!(products_line(&all, false), "Claude Code 92%・Chats 0%・Cowork 8%");
        assert_eq!(products_line(&all, true), "Claude Code 92% · Chats 0% · Cowork 8%");
        assert_eq!(products_line(&[], false), "");
    }

    #[test]
    fn arc_runs_clockwise_from_twelve_oclock() {
        let p = arc_points(0.0, 0.0, 10.0, 0.25);
        let (a, b) = (p[0], *p.last().unwrap());
        assert!(a.0.abs() < 1e-4 && (a.1 + 10.0).abs() < 1e-4, "starts at the top: {a:?}");
        assert!((b.0 - 10.0).abs() < 1e-3 && b.1.abs() < 1e-3, "a quarter ends at 3 o'clock: {b:?}");
        assert!(p.len() >= 3);
        assert!(arc_points(0.0, 0.0, 10.0, 0.0).is_empty());
        // Clamped to a full turn.
        let full = arc_points(0.0, 0.0, 10.0, 2.0);
        let e = *full.last().unwrap();
        assert!(e.0.abs() < 1e-3 && (e.1 + 10.0).abs() < 1e-3);
    }
}
