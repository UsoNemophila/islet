//! Meeting-reminder alarms: input parsing, the alarm list (today/tomorrow
//! scheduling, lead time, grace period, beep rhythm) and `alarms.json`.

use crate::layout::IslandState;
use crate::usage::civil_ms;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use windows::Win32::System::SystemInformation::GetLocalTime;

/// Longest label kept, in characters.
pub const MAX_LABEL: usize = 40;

/// A parsed "14:30 label" entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub hour: u8,
    pub minute: u8,
    pub label: String,
}

/// Map full-width digits, colon and ideographic space to their ASCII forms.
fn normalize(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\u{FF10}'..='\u{FF19}' => char::from(b'0' + (c as u32 - 0xFF10) as u8),
            '\u{FF1A}' => ':',
            '\u{3000}' => ' ',
            c => c,
        })
        .collect()
}

/// Parse a time token: `H:MM`, `HH:MM`, or 3-4 plain digits (`HMM`, `HHMM`).
fn parse_time(tok: &str) -> Option<(u32, u32)> {
    let (h, m) = if let Some((h, m)) = tok.split_once(':') {
        if !(1..=2).contains(&h.len()) || m.len() != 2 {
            return None;
        }
        (h, m)
    } else {
        if !(3..=4).contains(&tok.len()) {
            return None;
        }
        tok.split_at_checked(tok.len() - 2)?
    };
    if !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((h.parse().ok()?, m.parse().ok()?))
}

/// `am` / `pm` (any case) as afternoon or not.
fn am_pm(s: &str) -> Option<bool> {
    if s.eq_ignore_ascii_case("am") {
        Some(false)
    } else if s.eq_ignore_ascii_case("pm") {
        Some(true)
    } else {
        None
    }
}

/// Parse "14:30 label", "1430 label", "下午2:30 label" or "2:30 pm label"
/// (am/pm also right after the time) into a time and label.
pub fn parse_input(s: &str) -> Option<Parsed> {
    let norm = normalize(s);
    let mut rest = norm.trim();
    let period = if let Some(r) = rest.strip_prefix("上午") {
        rest = r.trim_start();
        Some(false)
    } else if let Some(r) = rest.strip_prefix("下午") {
        rest = r.trim_start();
        Some(true)
    } else {
        None
    };
    let (mut tok, mut label) = match rest.split_once(char::is_whitespace) {
        Some((t, l)) => (t, l.trim()),
        None => (rest, ""),
    };
    // am / pm: glued to the time, or the next word.
    let mut suffix = None;
    if let Some(i) = tok.len().checked_sub(2).filter(|&i| tok.is_char_boundary(i)) {
        if let Some(pm) = am_pm(&tok[i..]) {
            suffix = Some(pm);
            tok = &tok[..i];
        }
    }
    if suffix.is_none() {
        let (word, after) = label.split_once(char::is_whitespace).unwrap_or((label, ""));
        if let Some(pm) = am_pm(word) {
            suffix = Some(pm);
            label = after.trim();
        }
    }
    let period = match (period, suffix) {
        (Some(_), Some(_)) => return None,
        (p, s) => p.or(s),
    };
    let (mut hour, minute) = parse_time(tok)?;
    if minute > 59 {
        return None;
    }
    match period {
        Some(pm) => {
            if !(1..=12).contains(&hour) {
                return None;
            }
            hour = hour % 12 + if pm { 12 } else { 0 };
        }
        None if hour > 23 => return None,
        None => {}
    }
    Some(Parsed { hour: hour as u8, minute: minute as u8, label: label.chars().take(MAX_LABEL).collect() })
}

/// Minutes after the due time during which an alarm still counts as ringing.
pub const GRACE_MIN: i64 = 15;

/// Shown when an alarm has no label.
pub fn default_label() -> &'static str {
    crate::i18n::t("鬧鐘", "Alarm")
}

/// A local date and time as minutes since the epoch, treating local time as
/// UTC; only meaningful for comparing and subtracting.
pub fn local_min(y: i64, mo: i64, d: i64, h: i64, mi: i64) -> i64 {
    civil_ms(y, mo, d, h, mi, 0, 0) / 60_000
}

/// Now in the same minute scale as `local_min`.
pub fn now_min() -> i64 {
    let t = unsafe { GetLocalTime() };
    local_min(t.wYear as i64, t.wMonth as i64, t.wDay as i64, t.wHour as i64, t.wMinute as i64)
}

/// Inverse of days-from-civil (Howard Hinnant): days since 1970-01-01 to (y, m, d).
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + if m <= 2 { 1 } else { 0 }, m, d)
}

/// One meeting reminder, on a concrete local date.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Alarm {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    #[serde(default)]
    pub label: String,
    /// Added too late for the lead time: rings at the meeting time itself.
    #[serde(default)]
    pub on_time: bool,
}

impl Alarm {
    /// The meeting time.
    pub fn at_min(&self) -> i64 {
        local_min(self.year as i64, self.month as i64, self.day as i64, self.hour as i64, self.minute as i64)
    }

    /// When the alarm starts ringing: `lead` minutes early, or at the meeting
    /// time for an `on_time` alarm.
    pub fn fire_min(&self, lead: u8) -> i64 {
        if self.on_time { self.at_min() } else { self.at_min() - lead as i64 }
    }

    /// The label, or the default when empty.
    pub fn label(&self) -> &str {
        if self.label.is_empty() { default_label() } else { &self.label }
    }

    fn valid(&self) -> bool {
        let (y, m, d) = (self.year as i64, self.month as i64, self.day as i64);
        (1..=12).contains(&m)
            && (1..=31).contains(&d)
            && self.hour < 24
            && self.minute < 60
            && civil_from_days(civil_ms(y, m, d, 0, 0, 0, 0).div_euclid(86_400_000)) == (y, m, d)
    }
}

/// Read the entries one by one, so a single malformed one (say a month of
/// 300) is skipped instead of losing the whole file.
fn lenient<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Alarm>, D::Error> {
    let raw = Vec::<serde_json::Value>::deserialize(d)?;
    Ok(raw.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect())
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct AlarmList {
    #[serde(default, deserialize_with = "lenient")]
    pub alarms: Vec<Alarm>,
}

impl AlarmList {
    /// Add an alarm for the next occurrence of the time: today, or tomorrow
    /// when today's moment has already come.
    pub fn add(&mut self, p: &Parsed, now_min: i64, lead: u8) {
        let mut days = now_min.div_euclid(1440);
        let mut at = days * 1440 + p.hour as i64 * 60 + p.minute as i64;
        if at <= now_min {
            days += 1;
            at += 1440;
        }
        let (y, m, d) = civil_from_days(days);
        self.alarms.push(Alarm {
            year: y as u16,
            month: m as u8,
            day: d as u8,
            hour: p.hour,
            minute: p.minute,
            label: p.label.clone(),
            on_time: at - lead as i64 <= now_min,
        });
    }

    pub fn remove(&mut self, i: usize) {
        if i < self.alarms.len() {
            self.alarms.remove(i);
        }
    }

    /// Alarm indices by meeting time; ties keep insertion order.
    pub fn order(&self) -> Vec<usize> {
        let mut v: Vec<usize> = (0..self.alarms.len()).collect();
        v.sort_by_key(|&i| self.alarms[i].at_min());
        v
    }

    /// Indices ringing now: from the fire time until the grace period ends.
    pub fn due(&self, now_min: i64, lead: u8) -> Vec<usize> {
        self.order()
            .into_iter()
            .filter(|&i| {
                let a = &self.alarms[i];
                a.fire_min(lead) <= now_min && now_min < a.at_min() + GRACE_MIN
            })
            .collect()
    }

    /// Drop alarms whose grace period is over. Returns whether any went.
    pub fn prune(&mut self, now_min: i64) -> bool {
        let before = self.alarms.len();
        self.alarms.retain(|a| a.at_min() + GRACE_MIN > now_min);
        self.alarms.len() != before
    }

    /// Dismiss the earliest ringing alarm. Returns whether others still ring.
    pub fn dismiss_first_due(&mut self, now_min: i64, lead: u8) -> bool {
        if let Some(&i) = self.due(now_min, lead).first() {
            self.remove(i);
        }
        !self.due(now_min, lead).is_empty()
    }
}

/// The pill's state with an alarm `ringing`: always open, even over a
/// fullscreen app; otherwise hidden while fullscreen, else `wanted`.
pub fn ring_state(ringing: bool, fullscreen: bool, wanted: IslandState) -> IslandState {
    if ringing {
        IslandState::Expanded
    } else if fullscreen {
        IslandState::Hidden
    } else {
        wanted
    }
}

/// The line under a ringing alarm's name: "5 分鐘後・14:30" before the
/// meeting, "現在・14:30" from its time on.
pub fn ring_text(at_min: i64, now_min: i64, time: &str) -> String {
    match (at_min > now_min, crate::i18n::en()) {
        (true, false) => format!("{} 分鐘後・{time}", at_min - now_min),
        (true, true) => format!("In {} min · {time}", at_min - now_min),
        (false, false) => format!("現在・{time}"),
        (false, true) => format!("Now · {time}"),
    }
}

/// How long after the last lead-chip change a new ring may not start, so
/// cycling the chip past a due lead settles first.
pub const LEAD_SETTLE_MS: u64 = 3_000;
/// How long after ringing starts a click does not dismiss it (a click or
/// drag that began before it rang).
pub const DISMISS_GUARD_MS: u64 = 500;

/// Whether ringing may start now, given when the lead chip last changed.
pub fn ring_may_start(now_ms: u64, lead_changed_ms: Option<u64>) -> bool {
    lead_changed_ms.is_none_or(|c| now_ms.checked_sub(c).is_none_or(|d| d >= LEAD_SETTLE_MS))
}

/// Whether a click may dismiss an alarm ringing since `since_ms`.
pub fn dismiss_allowed(now_ms: u64, since_ms: u64) -> bool {
    now_ms.saturating_sub(since_ms) >= DISMISS_GUARD_MS
}

/// What the once-a-second alarm check does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RingStep {
    /// Nothing rings and nothing starts.
    Idle,
    /// Start ringing.
    Start,
    /// Keep ringing (beep if due).
    Continue,
    /// Nothing is due any more: stop.
    Stop,
}

/// The ringing transition from whether it `was` ringing, whether any
/// alarm is `due`, and whether a new ring `may_start` (`ring_may_start`).
pub fn ring_step(was: bool, due: bool, may_start: bool) -> RingStep {
    match (was, due) {
        (true, true) => RingStep::Continue,
        (true, false) => RingStep::Stop,
        (false, true) if may_start => RingStep::Start,
        (false, _) => RingStep::Idle,
    }
}

/// One breath of the ringing outline: opacity from 0.25 up to 1.0 and back
/// every 1.6 s, `ms` after it started ringing.
pub fn breath(ms: u64) -> f32 {
    let phase = (ms % 1600) as f32 / 1600.0;
    0.25 + 0.75 * (0.5 - 0.5 * (phase * std::f32::consts::TAU).cos())
}

/// Whether the meeting is on a later date than today.
pub fn is_tomorrow(a: &Alarm, now_min: i64) -> bool {
    a.at_min().div_euclid(1440) > now_min.div_euclid(1440)
}

/// Lead-time choices in minutes (0 = at the alarm time).
pub const LEADS: [u8; 5] = [0, 1, 5, 10, 15];

/// A stored lead that is not one of `LEADS` falls back to 5 minutes.
pub fn sanitize_lead(v: u8) -> u8 {
    if LEADS.contains(&v) { v } else { 5 }
}

/// The next lead choice, wrapping from the last back to 0.
pub fn next_lead(v: u8) -> u8 {
    let i = LEADS.iter().position(|&l| l == v).unwrap_or(0);
    LEADS[(i + 1) % LEADS.len()]
}

/// A stored sound mode above 2 falls back to 1 (one beep).
pub fn sanitize_sound(v: u8) -> u8 {
    if v > 2 { 1 } else { v }
}

/// The next sound mode: 0 flash only, 1 beep, 2 repeating ring.
pub fn next_sound(v: u8) -> u8 {
    (sanitize_sound(v) + 1) % 3
}

/// Label for a lead choice.
pub fn lead_text(v: u8) -> String {
    if v == 0 {
        crate::i18n::t("準時", "On time").to_string()
    } else if crate::i18n::en() {
        format!("{v} min early")
    } else {
        format!("提前 {v} 分")
    }
}

/// Label for a sound mode.
pub fn sound_text(v: u8) -> &'static str {
    match v {
        0 => crate::i18n::t("只閃爍", "Flash only"),
        2 => crate::i18n::t("持續鈴聲", "Ring"),
        _ => crate::i18n::t("提示音", "Chime"),
    }
}

/// Whether to beep now. `sound`: 0 flash only, 1 one beep, 2 repeat every 2 s
/// for at most 3 minutes after `since_ms`.
pub fn beep_due(sound: u8, since_ms: u64, last_ms: Option<u64>, now_ms: u64) -> bool {
    match sound {
        1 => last_ms.is_none(),
        2 => {
            now_ms.saturating_sub(since_ms) < 180_000
                && last_ms.is_none_or(|l| now_ms.saturating_sub(l) >= 2_000)
        }
        _ => false,
    }
}

/// Parse the file's JSON; corrupt input yields an empty list, invalid entries
/// are dropped and labels are capped.
pub fn parse(s: &str) -> AlarmList {
    let mut l: AlarmList = serde_json::from_str(s).unwrap_or_default();
    l.alarms.retain(Alarm::valid);
    for a in &mut l.alarms {
        a.label = a.label.chars().take(MAX_LABEL).collect();
    }
    l
}

fn path_in(base: &Path) -> PathBuf {
    base.join("islet").join("alarms.json")
}

pub fn load_from(base: &Path) -> AlarmList {
    std::fs::read_to_string(path_in(base)).map(|s| parse(&s)).unwrap_or_default()
}

/// Write via a temporary file and a rename, so a crash never leaves half a file.
pub fn save_to(base: &Path, list: &AlarmList) -> std::io::Result<()> {
    let path = path_in(base);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_string_pretty(list).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &path)
}

fn appdata() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(PathBuf::from)
}

pub fn load() -> AlarmList {
    appdata().map(|b| load_from(&b)).unwrap_or_default()
}

pub fn save(l: &AlarmList) -> std::io::Result<()> {
    let base = appdata().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "APPDATA not set"))?;
    save_to(&base, l)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(h: u8, m: u8, l: &str) -> Option<Parsed> { Some(Parsed { hour: h, minute: m, label: l.into() }) }

    #[test]
    fn option_cycles() {
        let mut v = 0; let mut seen = vec![];
        for _ in 0..5 { seen.push(lead_text(v)); v = next_lead(v); }
        assert_eq!(seen, ["準時", "提前 1 分", "提前 5 分", "提前 10 分", "提前 15 分"]);
        assert_eq!(v, 0);
        assert_eq!([sound_text(0), sound_text(1), sound_text(2)], ["只閃爍", "提示音", "持續鈴聲"]);
        assert_eq!(next_sound(2), 0);
    }

    #[test]
    fn parses_24h_forms() {
        assert_eq!(parse_input("14:30 週會"), p(14, 30, "週會"));
        assert_eq!(parse_input("  14：30  週會 "), p(14, 30, "週會"));
        assert_eq!(parse_input("1430"), p(14, 30, ""));
        assert_eq!(parse_input("930 晨會"), p(9, 30, "晨會"));
        assert_eq!(parse_input("9:05"), p(9, 5, ""));
        assert_eq!(parse_input("0:00"), p(0, 0, ""));
    }

    #[test]
    fn parses_full_width_input() {
        assert_eq!(parse_input("１４：３０\u{3000}週會"), p(14, 30, "週會"));
    }

    #[test]
    fn parses_period_prefix() {
        assert_eq!(parse_input("下午2:30 對稿"), p(14, 30, "對稿"));
        assert_eq!(parse_input("下午 2:30"), p(14, 30, ""));
        assert_eq!(parse_input("上午9:30"), p(9, 30, ""));
        assert_eq!(parse_input("上午12:10"), p(0, 10, ""));
        assert_eq!(parse_input("下午12:10"), p(12, 10, ""));
        assert_eq!(parse_input("下午13:00"), None);
        assert_eq!(parse_input("上午0:30"), None);
        // am / pm after the time, in any language.
        assert_eq!(parse_input("2:30 pm 對稿"), p(14, 30, "對稿"));
        assert_eq!(parse_input("2:30pm"), p(14, 30, ""));
        assert_eq!(parse_input("9:30 AM standup"), p(9, 30, "standup"));
        assert_eq!(parse_input("12:10am"), p(0, 10, ""));
        assert_eq!(parse_input("1230 PM lunch"), p(12, 30, "lunch"));
        assert_eq!(parse_input("14:30 pmeeting"), p(14, 30, "pmeeting"));
        assert_eq!(parse_input("13:00 pm"), None);
        assert_eq!(parse_input("下午 2:30 pm"), None, "one period only");
    }

    #[test]
    fn label_keeps_inner_spaces_and_is_capped() {
        assert_eq!(parse_input("10:00 跟 設計 對稿"), p(10, 0, "跟 設計 對稿"));
        let long = "會".repeat(50);
        assert_eq!(parse_input(&format!("10:00 {long}")).unwrap().label.chars().count(), MAX_LABEL);
    }

    #[test]
    fn rejects_bad_times() {
        for s in ["", "   ", "abc", "25:00", "12:60", "12:5", "12345", "1:2:3", "週會 14:30", "14:30週會"] {
            assert_eq!(parse_input(s), None, "{s:?}");
        }
    }

    fn at(y: i64, mo: i64, d: i64, h: i64, mi: i64) -> i64 { local_min(y, mo, d, h, mi) }
    fn parsed(h: u8, m: u8) -> Parsed { Parsed { hour: h, minute: m, label: "會".into() } }

    #[test]
    fn add_uses_today_or_tomorrow() {
        let mut l = AlarmList::default();
        l.add(&parsed(14, 30), at(2026, 11, 24, 10, 0), 5);
        l.add(&parsed(10, 0), at(2026, 11, 24, 10, 0), 5); // same minute → tomorrow
        l.add(&parsed(0, 10), at(2026, 12, 31, 23, 58), 5); // year rolls over
        let d: Vec<_> = l.alarms.iter().map(|a| (a.year, a.month, a.day)).collect();
        assert_eq!(d, [(2026, 11, 24), (2026, 11, 25), (2027, 1, 1)]);
    }

    #[test]
    fn too_late_for_the_lead_rings_on_time() {
        let mut l = AlarmList::default();
        l.add(&parsed(14, 30), at(2026, 11, 24, 14, 28), 5);
        assert!(l.alarms[0].on_time);
        assert_eq!(l.alarms[0].fire_min(15), at(2026, 11, 24, 14, 30), "on_time ignores later lead changes");
        l.add(&parsed(14, 30), at(2026, 11, 24, 14, 20), 5);
        assert!(!l.alarms[1].on_time);
        assert_eq!(l.alarms[1].fire_min(5), at(2026, 11, 24, 14, 25));
    }

    #[test]
    fn lead_can_cross_midnight() {
        let mut l = AlarmList::default();
        l.add(&parsed(0, 3), at(2026, 11, 24, 20, 0), 5);
        assert_eq!(l.alarms[0].fire_min(5), at(2026, 11, 24, 23, 58));
        assert_eq!(l.due(at(2026, 11, 24, 23, 58), 5), vec![0]);
    }

    #[test]
    fn due_window_and_order() {
        let mut l = AlarmList::default();
        l.add(&parsed(14, 5), at(2026, 11, 24, 9, 0), 5);
        l.add(&parsed(14, 0), at(2026, 11, 24, 9, 0), 5);
        assert_eq!(l.order(), vec![1, 0]);
        assert!(l.due(at(2026, 11, 24, 13, 54), 5).is_empty());
        assert_eq!(l.due(at(2026, 11, 24, 14, 10), 5), vec![1, 0]);
        assert_eq!(l.due(at(2026, 11, 24, 14, 15), 5), vec![0], "14:00 is past its 15-minute grace");
    }

    #[test]
    fn prune_drops_only_stale() {
        let mut l = AlarmList::default();
        l.add(&parsed(14, 0), at(2026, 11, 24, 9, 0), 5);
        l.add(&parsed(16, 0), at(2026, 11, 24, 9, 0), 5);
        assert!(!l.prune(at(2026, 11, 24, 14, 14)));
        assert!(l.prune(at(2026, 11, 24, 14, 15)));
        assert_eq!(l.alarms.len(), 1);
        assert_eq!(l.alarms[0].hour, 16);
    }

    #[test]
    fn tomorrow_flag() {
        let mut l = AlarmList::default();
        l.add(&parsed(9, 0), at(2026, 11, 24, 10, 0), 5);
        assert!(is_tomorrow(&l.alarms[0], at(2026, 11, 24, 10, 0)));
        assert!(!is_tomorrow(&l.alarms[0], at(2026, 11, 25, 0, 0)));
    }

    #[test]
    fn beep_rhythm() {
        assert!(!beep_due(0, 0, None, 0), "flash only: silent");
        assert!(beep_due(1, 0, None, 0));
        assert!(!beep_due(1, 0, Some(0), 5_000), "one beep only");
        assert!(beep_due(2, 0, Some(0), 2_000));
        assert!(!beep_due(2, 0, Some(0), 1_999));
        assert!(!beep_due(2, 0, Some(178_000), 180_000), "rings at most 3 minutes");
    }

    #[test]
    fn ringing_forces_expanded_even_over_fullscreen() {
        use crate::layout::IslandState::*;
        assert_eq!(ring_state(true, true, Minimal), Expanded);
        assert_eq!(ring_state(true, false, Compact), Expanded);
        assert_eq!(ring_state(false, true, Compact), Hidden);
        assert_eq!(ring_state(false, false, Compact), Compact);
    }

    #[test]
    fn ring_text_counts_down() {
        let t = local_min(2026, 11, 24, 14, 30);
        assert_eq!(ring_text(t, t - 5, "14:30"), "5 分鐘後・14:30");
        assert_eq!(ring_text(t, t, "14:30"), "現在・14:30");
        assert_eq!(ring_text(t, t + 3, "14:30"), "現在・14:30", "late start after sleep");
        crate::i18n::set(crate::i18n::Lang::En);
        assert_eq!(ring_text(t, t - 5, "2:30 PM"), "In 5 min · 2:30 PM");
        assert_eq!(ring_text(t, t, "14:30"), "Now · 14:30");
        assert_eq!([sound_text(0), sound_text(1), sound_text(2)], ["Flash only", "Chime", "Ring"]);
        assert_eq!((lead_text(0), lead_text(5)), ("On time".to_string(), "5 min early".to_string()));
        crate::i18n::set(crate::i18n::Lang::Zh);
    }

    #[test]
    fn dismiss_removes_the_earliest_due_and_reports_the_rest() {
        let mut l = AlarmList::default();
        l.add(&parsed(14, 5), at(2026, 11, 24, 9, 0), 5);
        l.add(&parsed(14, 0), at(2026, 11, 24, 9, 0), 5);
        l.add(&parsed(16, 0), at(2026, 11, 24, 9, 0), 5);
        let now = at(2026, 11, 24, 14, 1);
        assert!(l.dismiss_first_due(now, 5), "14:05 still rings");
        assert_eq!(l.alarms.iter().map(|a| (a.hour, a.minute)).collect::<Vec<_>>(), [(14, 5), (16, 0)]);
        assert!(!l.dismiss_first_due(now, 5));
        assert_eq!(l.alarms.len(), 1);
        assert!(!l.dismiss_first_due(now, 5), "nothing due: nothing removed");
        assert_eq!(l.alarms.len(), 1);
    }

    #[test]
    fn breath_cycles_between_quarter_and_full() {
        assert!((breath(0) - 0.25).abs() < 1e-4);
        assert!((breath(800) - 1.0).abs() < 1e-4);
        assert!((breath(1600) - 0.25).abs() < 1e-4);
        for ms in (0..4000).step_by(37) {
            let a = breath(ms);
            assert!((0.25..=1.0).contains(&a), "{ms}: {a}");
        }
    }

    #[test]
    fn ring_waits_for_the_lead_chip_to_settle() {
        assert!(ring_may_start(10_000, None));
        assert!(!ring_may_start(10_000, Some(10_000)));
        assert!(!ring_may_start(12_999, Some(10_000)));
        assert!(ring_may_start(13_000, Some(10_000)));
        assert!(ring_may_start(5_000, Some(10_000)), "a clock going backwards never blocks for long");
    }

    #[test]
    fn dismiss_ignored_right_after_ringing_starts() {
        assert!(!dismiss_allowed(1_000, 1_000));
        assert!(!dismiss_allowed(1_499, 1_000));
        assert!(dismiss_allowed(1_500, 1_000));
        assert!(dismiss_allowed(90_000, 1_000));
    }

    #[test]
    fn ring_step_transitions() {
        assert_eq!(ring_step(false, true, true), RingStep::Start);
        assert_eq!(ring_step(false, true, false), RingStep::Idle, "settling: not yet");
        assert_eq!(ring_step(true, true, false), RingStep::Continue, "already ringing keeps ringing");
        assert_eq!(ring_step(true, true, true), RingStep::Continue);
        assert_eq!(ring_step(true, false, true), RingStep::Stop);
        assert_eq!(ring_step(true, false, false), RingStep::Stop);
        assert_eq!(ring_step(false, false, true), RingStep::Idle);
        assert_eq!(ring_step(false, false, false), RingStep::Idle);
    }

    #[test]
    fn one_bad_field_drops_only_that_entry() {
        let s = r#"{"alarms":[{"year":2026,"month":300,"day":1,"hour":9,"minute":0},
                              {"year":2026,"month":11,"day":24,"hour":-1,"minute":256},
                              {"year":2026,"month":11,"day":24,"hour":9,"minute":5,"label":"ok"}]}"#;
        let l = parse(s);
        assert_eq!(l.alarms.len(), 1);
        assert_eq!(l.alarms[0].label(), "ok");
    }

    #[test]
    fn impossible_dates_are_dropped() {
        let e = |y: u16, m: u8, d: u8| format!(r#"{{"year":{y},"month":{m},"day":{d},"hour":9,"minute":0}}"#);
        let s = format!(r#"{{"alarms":[{},{},{}]}}"#, e(2026, 11, 31), e(2026, 2, 29), e(2028, 2, 29));
        let l = parse(&s);
        assert_eq!(l.alarms.len(), 1);
        assert_eq!((l.alarms[0].year, l.alarms[0].month, l.alarms[0].day), (2028, 2, 29));
    }

    #[test]
    fn storage_roundtrip_and_corruption() {
        let base = std::env::temp_dir().join(format!("islet-alarm-test-{}", std::process::id()));
        let mut l = AlarmList::default();
        l.add(&parsed(14, 30), at(2026, 11, 24, 9, 0), 5);
        save_to(&base, &l).unwrap();
        assert_eq!(load_from(&base), l);
        std::fs::remove_dir_all(&base).unwrap();
        assert_eq!(parse("{"), AlarmList::default());
        let bad = r#"{"alarms":[{"year":2026,"month":13,"day":1,"hour":9,"minute":0},
                                 {"year":2026,"month":11,"day":24,"hour":9,"minute":0,"label":"ok"}]}"#;
        let l = parse(bad);
        assert_eq!(l.alarms.len(), 1, "invalid entries are dropped");
        assert_eq!(l.alarms[0].label(), "ok");
    }
}
