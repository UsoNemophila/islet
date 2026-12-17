#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricLine {
    pub time_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lyrics {
    pub lines: Vec<LyricLine>,
}

/// Parse a `mm:ss`, `mm:ss.f`, `mm:ss.ff` or `mm:ss.fff` timestamp body into ms.
fn parse_timestamp(s: &str) -> Option<u64> {
    let (min, rest) = s.split_once(':')?;
    let (sec, frac) = match rest.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (rest, None),
    };
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    if !digits(min) || !digits(sec) {
        return None;
    }
    let ms = match frac {
        None => 0,
        Some(f) => {
            if !digits(f) || f.len() > 3 {
                return None;
            }
            let v: u64 = f.parse().ok()?;
            v * 10u64.pow(3 - f.len() as u32)
        }
    };
    // Untrusted input: overflow means "not a timestamp", never a panic.
    min.parse::<u64>()
        .ok()?
        .checked_mul(60_000)?
        .checked_add(sec.parse::<u64>().ok()?.checked_mul(1000)?)?
        .checked_add(ms)
}

pub fn parse_lrc(src: &str) -> Lyrics {
    let src = src.strip_prefix('\u{feff}').unwrap_or(src);
    let mut offset: i64 = 0;
    let mut raw: Vec<(u64, String)> = Vec::new();

    for line in src.lines() {
        let mut rest = line.trim_start();
        let mut times: Vec<u64> = Vec::new();
        while let Some(after) = rest.strip_prefix('[') {
            let Some(end) = after.find(']') else { break };
            let tag = &after[..end];
            if let Some(t) = parse_timestamp(tag) {
                times.push(t);
            } else if let Some(v) = tag.strip_prefix("offset:") {
                if let Ok(o) = v.trim().parse::<i64>() {
                    offset = o;
                }
            }
            // Other metadata tags ([ar:..], [ti:..]) are ignored.
            rest = &after[end + 1..];
        }
        let text = rest.trim();
        for t in times {
            raw.push((t, text.to_string()));
        }
    }

    let mut lines: Vec<LyricLine> = raw
        .into_iter()
        .map(|(t, text)| LyricLine {
            time_ms: i64::try_from(t).unwrap_or(i64::MAX).saturating_sub(offset).max(0) as u64,
            text,
        })
        .collect();
    lines.sort_by_key(|l| l.time_ms); // stable: equal times keep file order
    Lyrics { lines }
}

impl Lyrics {
    /// Last line whose `time_ms <= pos_ms`, or `None` before the first line.
    pub fn line_at(&self, pos_ms: u64) -> Option<&LyricLine> {
        let idx = self.lines.partition_point(|l| l.time_ms <= pos_ms);
        idx.checked_sub(1).map(|i| &self.lines[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(l: &Lyrics) -> Vec<(u64, &str)> {
        l.lines.iter().map(|x| (x.time_ms, x.text.as_str())).collect()
    }

    #[test]
    fn parses_basic() {
        let l = parse_lrc("[00:01.50]a\n[00:03.00]b");
        assert_eq!(pairs(&l), vec![(1500, "a"), (3000, "b")]);
    }

    #[test]
    fn multi_timestamps() {
        let l = parse_lrc("[00:05.00][00:01.00]x");
        assert_eq!(pairs(&l), vec![(1000, "x"), (5000, "x")]);
    }

    #[test]
    fn bom_crlf_and_tags() {
        let l = parse_lrc("\u{feff}[ar:A]\r\n[ti:T]\r\n[00:00.10]hi\r\n");
        assert_eq!(pairs(&l), vec![(100, "hi")]);
    }

    #[test]
    fn offset_tag() {
        let l = parse_lrc("[offset:500]\n[00:02.00]x");
        assert_eq!(pairs(&l), vec![(1500, "x")]);
        let l = parse_lrc("[offset:5000]\n[00:02.00]x");
        assert_eq!(pairs(&l), vec![(0, "x")]);
    }

    #[test]
    fn three_digit_ms() {
        let l = parse_lrc("[01:02.345]x");
        assert_eq!(pairs(&l), vec![(62345, "x")]);
    }

    #[test]
    fn line_at() {
        let l = parse_lrc("[00:01.00]a\n[00:03.00]b");
        assert!(l.line_at(500).is_none());
        assert_eq!(l.line_at(1000).unwrap().text, "a");
        assert_eq!(l.line_at(2999).unwrap().text, "a");
        assert_eq!(l.line_at(9999).unwrap().text, "b");
    }

    #[test]
    fn overflowing_timestamp_skipped() {
        let l = parse_lrc("[99999999999999999:00]x
[00:01.00]ok");
        assert_eq!(pairs(&l), vec![(1000, "ok")]);
        let l = parse_lrc("[307445734561825:59]huge");
        assert!(l.lines.is_empty(), "{l:?}");
    }

    #[test]
    fn extreme_offsets_do_not_overflow() {
        let l = parse_lrc("[offset:-9223372036854775808]
[00:01.00]x");
        assert_eq!(pairs(&l), vec![(i64::MAX as u64, "x")]);
        let l = parse_lrc("[offset:9223372036854775807]
[00:01.00]x");
        assert_eq!(pairs(&l), vec![(0, "x")]);
    }

    #[test]
    fn empty_text_lines_kept() {
        let l = parse_lrc("[00:01.00]");
        assert_eq!(pairs(&l), vec![(1000, "")]);
    }
}
