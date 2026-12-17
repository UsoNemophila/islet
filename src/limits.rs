//! The plan's official usage (% used of the 5-hour and weekly limits),
//! as Claude Code hands it to a status line script. The script in
//! `tools/claude-statusline.ps1` copies only these numbers into
//! `%APPDATA%\islet\limits.json`; islet only reads that file. Only the
//! terminal `claude` runs status lines, so the numbers are as fresh as the
//! last reply there.

use std::path::PathBuf;

/// One limit: % used and when it resets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limit {
    /// 0..100 (may pass 100).
    pub used: f32,
    /// Unix ms.
    pub resets_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Limits {
    /// When the script wrote the file, Unix ms.
    pub written_at: i64,
    pub five_hour: Option<Limit>,
    pub seven_day: Option<Limit>,
}

impl Limits {
    /// The 5-hour limit, unless it has already reset (the % is then stale).
    pub fn five_hour_at(&self, now: i64) -> Option<Limit> {
        self.five_hour.filter(|l| now < l.resets_at)
    }

    /// The weekly limit, unless it has already reset.
    pub fn seven_day_at(&self, now: i64) -> Option<Limit> {
        self.seven_day.filter(|l| now < l.resets_at)
    }
}

/// The file's text to limits; None if it is not the script's format.
pub fn parse(text: &str) -> Option<Limits> {
    let v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let secs = |x: &serde_json::Value| x.as_f64().filter(|s| s.is_finite() && *s > 0.0).map(|s| (s * 1000.0) as i64);
    let limit = |k: &str| {
        let w = v.get(k)?;
        let used = w.get("used_percentage")?.as_f64().filter(|u| u.is_finite() && *u >= 0.0)?;
        Some(Limit { used: used as f32, resets_at: secs(w.get("resets_at")?)? })
    };
    Some(Limits { written_at: secs(v.get("written_at")?)?, five_hour: limit("five_hour"), seven_day: limit("seven_day") })
}

pub fn path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("islet").join("limits.json"))
}

/// Read and parse the file; None if it is missing or unreadable.
pub fn read() -> Option<Limits> {
    parse(&std::fs::read_to_string(path()?).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"{
    "written_at":  1795488871,
    "version":  "2.1.331",
    "has_rate_limits":  true,
    "five_hour":  { "used_percentage":  12, "resets_at":  1795504800 },
    "seven_day":  { "used_percentage":  40.5, "resets_at":  1795856400 }
}"#;

    #[test]
    fn reads_the_status_line_file() {
        let l = parse(FILE).unwrap();
        assert_eq!(l.written_at, 1_795_488_871_000);
        assert_eq!(l.five_hour, Some(Limit { used: 12.0, resets_at: 1_795_504_800_000 }));
        assert_eq!(l.seven_day, Some(Limit { used: 40.5, resets_at: 1_795_856_400_000 }));
    }

    #[test]
    fn a_missing_window_is_none_and_a_bom_is_fine() {
        let l = parse("\u{feff}{\"written_at\": 10, \"has_rate_limits\": false}").unwrap();
        assert_eq!(l, Limits { written_at: 10_000, five_hour: None, seven_day: None });
        let l = parse(r#"{"written_at": 10, "five_hour": {"used_percentage": null, "resets_at": 20}}"#).unwrap();
        assert_eq!(l.five_hour, None);
    }

    #[test]
    fn other_text_is_rejected() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("not json"), None);
        assert_eq!(parse(r#"{"five_hour": {"used_percentage": 1, "resets_at": 2}}"#), None);
    }

    #[test]
    fn a_limit_past_its_reset_is_dropped() {
        let l = parse(FILE).unwrap();
        let reset = 1_795_504_800_000;
        assert!(l.five_hour_at(reset - 1).is_some());
        assert_eq!(l.five_hour_at(reset), None);
        assert!(l.seven_day_at(reset).is_some());
        assert_eq!(l.seven_day_at(1_795_856_400_000), None);
    }
}
