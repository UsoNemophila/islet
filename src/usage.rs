//! Claude Code usage from its local logs (`~\.claude\projects\**\*.jsonl`):
//! token counts and timestamps only, read on this machine, never sent.
//! Usage is grouped into 5-hour windows the way the plan limits reset: a
//! window starts at the hour of its first message and lasts 5 hours.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const WINDOW_MS: i64 = 5 * 3600 * 1000;

/// One assistant reply with its token usage.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Unix time, ms.
    pub ts: i64,
    /// Input + output + cache creation + cache read.
    pub tokens: u64,
    /// Message id + request id (streamed replies are logged more than once).
    pub key: String,
}

/// The current 5-hour window.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub start: i64,
    pub end: i64,
    pub tokens: u64,
    pub messages: u32,
}

/// `2026-11-22T09:40:39.142Z` (UTC) to Unix ms.
pub fn parse_iso(s: &str) -> Option<i64> {
    let s = s.strip_suffix('Z').or_else(|| s.strip_suffix("+00:00"))?;
    let (date, time) = s.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, mo, da) = (d.next()??, d.next()??, d.next()??);
    let (hms, frac) = time.split_once('.').unwrap_or((time, ""));
    let mut t = hms.split(':').map(|p| p.parse::<i64>().ok());
    let (h, mi, se) = (t.next()??, t.next()??, t.next()??);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&da) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    let ms = if frac.is_empty() {
        0
    } else {
        let digits: String = frac.chars().take(3).collect();
        if !digits.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        format!("{digits:0<3}").parse::<i64>().ok()?
    };
    Some(civil_ms(y, mo, da, h, mi, se, ms))
}

/// A civil date and time (as if UTC) to Unix ms (Howard Hinnant's
/// days-from-civil algorithm).
pub fn civil_ms(y: i64, mo: i64, da: i64, h: i64, mi: i64, se: i64, ms: i64) -> i64 {
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + da - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    ((days * 24 + h) * 60 + mi) * 60_000 + se * 1000 + ms
}

/// What the Claude page shows.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Snapshot {
    pub window: Option<Window>,
    /// Tokens and replies since local midnight.
    pub today: (u64, u32),
    /// Tokens and replies since the last weekly reset.
    pub week: (u64, u32),
    /// The log folder exists.
    pub found: bool,
}

pub fn snapshot(entries: &[Entry], now: i64, today_start: i64, week_start: i64, found: bool) -> Snapshot {
    Snapshot {
        window: current_window(entries, now),
        today: since(entries, today_start),
        week: since(entries, week_start),
        found,
    }
}

pub const WEEK_MS: i64 = 7 * 24 * 3600 * 1000;

/// Unix ms of the next weekly reset after `now`: local ISO `weekday`
/// (1 = Monday .. 7 = Sunday) at `hour`:00, `offset` = local minus UTC.
pub fn next_weekly_reset(now: i64, weekday: u8, hour: u8, offset: i64) -> i64 {
    const DAY: i64 = 24 * 3600 * 1000;
    let (weekday, hour) = (weekday.clamp(1, 7) as i64, hour.min(23) as i64);
    let local = now + offset;
    let day = local.div_euclid(DAY);
    // 1970-01-01 was a Thursday (ISO 4).
    let today = (day + 3).rem_euclid(7) + 1;
    let mut t = (day + (weekday - today).rem_euclid(7)) * DAY + hour * 3600 * 1000;
    if t <= local {
        t += WEEK_MS;
    }
    t - offset
}

/// Reads the logs incrementally: a file is parsed again only when its size
/// or modification time changed.
#[derive(Default)]
pub struct Scanner {
    files: HashMap<PathBuf, (u64, SystemTime, Vec<Entry>)>,
}

impl Scanner {
    /// Entries from `.jsonl` files under `root` modified after `since`,
    /// deduplicated and sorted.
    pub fn scan(&mut self, root: &Path, since: SystemTime) -> Vec<Entry> {
        let mut paths = Vec::new();
        collect(root, 4, since, &mut paths);
        self.files.retain(|p, _| paths.iter().any(|(q, _, _)| q == p));
        let mut all = Vec::new();
        for (path, len, mtime) in paths {
            let fresh = matches!(self.files.get(&path), Some((l, m, _)) if *l == len && *m == mtime);
            if !fresh {
                let entries = std::fs::read_to_string(&path)
                    .map(|text| text.lines().filter_map(parse_line).collect())
                    .unwrap_or_default();
                self.files.insert(path.clone(), (len, mtime, entries));
            }
            if let Some((_, _, e)) = self.files.get(&path) {
                all.extend(e.iter().cloned());
            }
        }
        dedupe(all)
    }
}

fn collect(dir: &Path, depth: u32, since: SystemTime, out: &mut Vec<(PathBuf, u64, SystemTime)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for ent in rd.flatten() {
        let Ok(meta) = ent.metadata() else { continue };
        let path = ent.path();
        if meta.is_dir() {
            if depth > 0 {
                collect(&path, depth - 1, since, out);
            }
        } else if path.extension().is_some_and(|e| e == "jsonl") {
            if let Ok(m) = meta.modified() {
                if m >= since {
                    out.push((path, meta.len(), m));
                }
            }
        }
    }
}

/// One log line; None unless it is a reply with usage.
pub fn parse_line(line: &str) -> Option<Entry> {
    // Cheap pre-check: most lines are not replies with usage.
    if !line.contains("\"usage\"") {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    let msg = v.get("message")?;
    let u = msg.get("usage")?;
    let n = |k: &str| u.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
    let tokens = n("input_tokens") + n("output_tokens") + n("cache_creation_input_tokens") + n("cache_read_input_tokens");
    let ts = parse_iso(v.get("timestamp")?.as_str()?)?;
    let id = msg.get("id").and_then(|x| x.as_str()).unwrap_or("");
    let req = v.get("requestId").and_then(|x| x.as_str()).unwrap_or("");
    Some(Entry { ts, tokens, key: format!("{id}:{req}") })
}

/// Sort by time and drop repeats of the same reply.
pub fn dedupe(mut entries: Vec<Entry>) -> Vec<Entry> {
    entries.sort_by_key(|e| e.ts);
    let mut seen = HashSet::new();
    entries.retain(|e| seen.insert(e.key.clone()));
    entries
}

/// The window still running at `now` (entries sorted by time), if any.
pub fn current_window(entries: &[Entry], now: i64) -> Option<Window> {
    const HOUR: i64 = 3600 * 1000;
    let mut cur: Option<Window> = None;
    for e in entries {
        let fits = cur.as_ref().is_some_and(|w| e.ts < w.end);
        if !fits {
            let start = e.ts.div_euclid(HOUR) * HOUR;
            cur = Some(Window { start, end: start + WINDOW_MS, tokens: 0, messages: 0 });
        }
        if let Some(w) = cur.as_mut() {
            w.tokens += e.tokens;
            w.messages += 1;
        }
    }
    cur.filter(|w| now < w.end)
}

/// Tokens and messages since `from` (Unix ms).
pub fn since(entries: &[Entry], from: i64) -> (u64, u32) {
    entries.iter().filter(|e| e.ts >= from).fold((0, 0), |(t, m), e| (t + e.tokens, m + 1))
}

/// `950`, `12.3K`, `1.23M`.
pub fn fmt_tokens(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_949 => format!("{:.1}K", n as f64 / 1e3),
        1_000_000..=9_999_999 => format!("{:.2}M", n as f64 / 1e6),
        _ if n < 999_950_000 => format!("{:.1}M", n as f64 / 1e6),
        _ => format!("{:.2}B", n as f64 / 1e9),
    }
}

/// Time left as `2 小時 14 分` / `38 分` / `不到 1 分` (`2h 14m` / `38m`
/// / `<1m`).
pub fn fmt_left(ms: i64) -> String {
    const MIN: i64 = 60 * 1000;
    let en = crate::i18n::en();
    if ms < MIN {
        return crate::i18n::t("不到 1 分", "<1m").into();
    }
    let (h, m) = (ms / (60 * MIN), ms % (60 * MIN) / MIN);
    match (h > 0, en) {
        (true, false) => format!("{h} 小時 {m} 分"),
        (true, true) => format!("{h}h {m}m"),
        (false, false) => format!("{m} 分"),
        (false, true) => format!("{m}m"),
    }
}

/// Like `fmt_left`, but a day or more reads `3 天 13 小時` (`3d 13h`).
pub fn fmt_left_days(ms: i64) -> String {
    const HOUR: i64 = 3600 * 1000;
    if ms < 24 * HOUR {
        return fmt_left(ms);
    }
    let (d, h) = (ms / (24 * HOUR), ms % (24 * HOUR) / HOUR);
    if crate::i18n::en() { format!("{d}d {h}h") } else { format!("{d} 天 {h} 小時") }
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: i64 = 3600 * 1000;
    const M: i64 = 60 * 1000;

    fn e(ts: i64, tokens: u64, key: &str) -> Entry {
        Entry { ts, tokens, key: key.into() }
    }

    #[test]
    fn iso_timestamps() {
        assert_eq!(parse_iso("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso("1970-01-01T00:00:01.5Z"), Some(1500));
        assert_eq!(parse_iso("2026-11-22T09:40:39.142Z"), Some(1_795_340_439_142));
        assert_eq!(parse_iso("2000-02-29T12:00:00Z"), Some(951_825_600_000));
        assert_eq!(parse_iso("garbage"), None);
        assert_eq!(parse_iso("2026-13-01T00:00:00Z"), None);
    }

    #[test]
    fn lines_with_usage_become_entries() {
        let line = r#"{"type":"assistant","timestamp":"1970-01-01T00:00:02Z","requestId":"req_1","message":{"id":"msg_1","usage":{"input_tokens":2,"cache_creation_input_tokens":100,"cache_read_input_tokens":1000,"output_tokens":30}}}"#;
        assert_eq!(parse_line(line), Some(e(2000, 1132, "msg_1:req_1")));
        assert_eq!(parse_line(r#"{"type":"user","timestamp":"1970-01-01T00:00:02Z","message":{"content":"hi"}}"#), None);
        assert_eq!(parse_line("not json"), None);
        // Missing cache fields count as 0.
        let short = r#"{"timestamp":"1970-01-01T00:00:00Z","message":{"id":"m","usage":{"input_tokens":5,"output_tokens":7}}}"#;
        assert_eq!(parse_line(short).map(|x| x.tokens), Some(12));
    }

    #[test]
    fn repeated_replies_count_once() {
        let v = dedupe(vec![e(5, 10, "a"), e(1, 10, "b"), e(5, 10, "a")]);
        assert_eq!(v, vec![e(1, 10, "b"), e(5, 10, "a")]);
    }

    #[test]
    fn window_starts_on_the_hour_of_the_first_message() {
        // 10:20 and 11:00, now 12:00 -> window 10:00..15:00.
        let v = vec![e(10 * H + 20 * M, 100, "a"), e(11 * H, 50, "b")];
        let w = current_window(&v, 12 * H).unwrap();
        assert_eq!((w.start, w.end, w.tokens, w.messages), (10 * H, 15 * H, 150, 2));
        // At 15:00 it has reset: nothing running.
        assert_eq!(current_window(&v, 15 * H), None);
    }

    #[test]
    fn a_message_after_the_window_starts_a_new_one() {
        // 08:30 (window 08-13), then 13:10 -> new window 13-18.
        let v = vec![e(8 * H + 30 * M, 100, "a"), e(13 * H + 10 * M, 7, "b"), e(14 * H, 3, "c")];
        let w = current_window(&v, 14 * H + M).unwrap();
        assert_eq!((w.start, w.end, w.tokens, w.messages), (13 * H, 18 * H, 10, 2));
        assert_eq!(current_window(&[], 0), None);
    }

    #[test]
    fn scanner_reads_jsonl_under_the_root_and_skips_old_files() {
        let root = std::env::temp_dir().join(format!("islet-usage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("proj").join("sub")).unwrap();
        let line = |id: &str, tokens: u64| {
            format!(r#"{{"timestamp":"1970-01-01T00:00:01Z","requestId":"r","message":{{"id":"{id}","usage":{{"input_tokens":{tokens},"output_tokens":0}}}}}}"#)
        };
        std::fs::write(root.join("proj").join("a.jsonl"), format!("{}
{}
noise
", line("1", 5), line("1", 5))).unwrap();
        std::fs::write(root.join("proj").join("sub").join("b.jsonl"), line("2", 7)).unwrap();
        std::fs::write(root.join("proj").join("c.txt"), line("3", 9)).unwrap();
        let mut sc = Scanner::default();
        let v = sc.scan(&root, SystemTime::UNIX_EPOCH);
        assert_eq!(v.iter().map(|e| e.tokens).sum::<u64>(), 12, "dup in a.jsonl counted once, .txt ignored");
        // Everything is older than "now + 1h": nothing is read.
        let later = SystemTime::now() + std::time::Duration::from_secs(3600);
        assert!(sc.scan(&root, later).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn civil_dates() {
        assert_eq!(civil_ms(1970, 1, 1, 0, 0, 0, 0), 0);
        assert_eq!(civil_ms(2026, 11, 22, 9, 40, 39, 142), 1_795_340_439_142);
    }

    #[test]
    fn weekly_reset_is_the_next_set_weekday_and_hour() {
        let tpe = 8 * H;
        // Sunday 2026-11-22 09:30 Taipei (01:30 UTC).
        let now = civil_ms(2026, 11, 22, 1, 30, 0, 0);
        // Monday 10:00 Taipei = Monday 02:00 UTC.
        assert_eq!(next_weekly_reset(now, 1, 10, tpe), civil_ms(2026, 11, 23, 2, 0, 0, 0));
        // Sunday 10:00 is later today.
        assert_eq!(next_weekly_reset(now, 7, 10, tpe), civil_ms(2026, 11, 22, 2, 0, 0, 0));
        // Sunday 09:00 has passed: next Sunday.
        assert_eq!(next_weekly_reset(now, 7, 9, tpe), civil_ms(2026, 11, 29, 1, 0, 0, 0));
        // Exactly at the reset: the week starts now, the next one is 7 days on.
        let at = civil_ms(2026, 11, 22, 1, 0, 0, 0);
        assert_eq!(next_weekly_reset(at, 7, 9, tpe), at + 7 * 24 * H);
        // Out-of-range settings are clamped (weekday 1..=7, hour 0..=23).
        assert_eq!(next_weekly_reset(now, 0, 99, tpe), next_weekly_reset(now, 1, 23, tpe));
    }

    #[test]
    fn snapshot_counts_the_week() {
        let v = vec![e(1 * H, 10, "a"), e(30 * H, 20, "b"), e(31 * H, 5, "c")];
        let s = snapshot(&v, 32 * H, 29 * H, 2 * H, true);
        assert_eq!(s.today, (25, 2));
        assert_eq!(s.week, (25, 2));
        assert_eq!(snapshot(&v, 32 * H, 29 * H, 0, true).week, (35, 3));
    }

    #[test]
    fn totals_since_a_time() {
        let v = vec![e(1, 10, "a"), e(5, 20, "b"), e(9, 30, "c")];
        assert_eq!(since(&v, 5), (50, 2));
        assert_eq!(since(&v, 10), (0, 0));
    }

    #[test]
    fn token_and_time_formatting() {
        assert_eq!(fmt_tokens(0), "0");
        assert_eq!(fmt_tokens(950), "950");
        assert_eq!(fmt_tokens(12_345), "12.3K");
        assert_eq!(fmt_tokens(999_949), "999.9K");
        assert_eq!(fmt_tokens(1_234_567), "1.23M");
        assert_eq!(fmt_tokens(45_600_000), "45.6M");
        assert_eq!(fmt_left(2 * H + 14 * M + 5_000), "2 小時 14 分");
        assert_eq!(fmt_left(38 * M), "38 分");
        assert_eq!(fmt_left(3 * H), "3 小時 0 分");
        assert_eq!(fmt_left(20_000), "不到 1 分");
        assert_eq!(fmt_left(-5), "不到 1 分");
        // Long waits read in days.
        assert_eq!(fmt_left_days(3 * 24 * H + 13 * H + 20 * M), "3 天 13 小時");
        assert_eq!(fmt_left_days(24 * H), "1 天 0 小時");
        assert_eq!(fmt_left_days(5 * H + 2 * M), "5 小時 2 分");
        crate::i18n::set(crate::i18n::Lang::En);
        assert_eq!(fmt_left(2 * H + 14 * M + 5_000), "2h 14m");
        assert_eq!(fmt_left(38 * M), "38m");
        assert_eq!(fmt_left(20_000), "<1m");
        assert_eq!(fmt_left_days(3 * 24 * H + 13 * H + 20 * M), "3d 13h");
        crate::i18n::set(crate::i18n::Lang::Zh);
    }
}
