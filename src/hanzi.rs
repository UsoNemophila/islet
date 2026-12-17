//! Simplified ⇄ Traditional Chinese with OpenCC's tables (Apache-2.0, in
//! `assets/opencc/`): the longest phrase that starts at each position, else
//! the character table. To Traditional also applies OpenCC's Taiwan
//! character variants (s2tw: 裡, 著), without regional vocabulary.

use std::collections::HashMap;
use std::sync::OnceLock;

/// One conversion step: phrases (two or more characters) and characters.
struct Table {
    phrases: HashMap<String, String>,
    /// Longest phrase, in characters.
    max_len: usize,
    chars: HashMap<char, String>,
}

/// Lines of `key<TAB>value [value…]`; `#` lines are comments. Each key maps
/// to its first value, the one OpenCC uses.
fn entries(src: &str) -> impl Iterator<Item = (&str, &str)> {
    src.lines().filter(|l| !l.starts_with('#')).filter_map(|l| {
        let (k, v) = l.trim_end_matches('\r').split_once('\t')?;
        let v = v.split(' ').next()?;
        (!k.is_empty() && !v.is_empty()).then_some((k, v))
    })
}

impl Table {
    fn new(phrases: &[&str], chars: &[&str]) -> Table {
        let mut t = Table { phrases: HashMap::new(), max_len: 0, chars: HashMap::new() };
        for src in phrases {
            for (k, v) in entries(src) {
                t.max_len = t.max_len.max(k.chars().count());
                t.phrases.insert(k.to_string(), v.to_string());
            }
        }
        for src in chars {
            for (k, v) in entries(src) {
                let mut it = k.chars();
                if let (Some(c), None) = (it.next(), it.next()) {
                    t.chars.insert(c, v.to_string());
                }
            }
        }
        t
    }

    /// Forward maximum matching: at each position the longest phrase that
    /// starts there, else that character from the table, else as is.
    fn convert(&self, s: &str) -> String {
        let bounds: Vec<usize> = s.char_indices().map(|(i, _)| i).chain([s.len()]).collect();
        let n = bounds.len() - 1;
        let mut out = String::with_capacity(s.len());
        let mut i = 0;
        'outer: while i < n {
            for len in (2..=self.max_len.min(n - i)).rev() {
                if let Some(v) = self.phrases.get(&s[bounds[i]..bounds[i + len]]) {
                    out.push_str(v);
                    i += len;
                    continue 'outer;
                }
            }
            let c = &s[bounds[i]..bounds[i + 1]];
            match c.chars().next().and_then(|c| self.chars.get(&c)) {
                Some(v) => out.push_str(v),
                None => out.push_str(c),
            }
            i += 1;
        }
        out
    }
}

fn s2t() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| {
        Table::new(
            &[include_str!("../assets/opencc/STPhrases.txt")],
            &[include_str!("../assets/opencc/STCharacters.txt")],
        )
    })
}

fn tw_variants() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| Table::new(&[], &[include_str!("../assets/opencc/TWVariants.txt")]))
}

fn t2s() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| {
        Table::new(
            &[include_str!("../assets/opencc/TSPhrases.txt")],
            &[include_str!("../assets/opencc/TSCharacters.txt")],
        )
    })
}

/// Simplified (or mixed) Chinese to Traditional, Taiwan character forms.
pub fn to_traditional(s: &str) -> String {
    tw_variants().convert(&s2t().convert(s))
}

/// Traditional (or mixed) Chinese to Simplified.
pub fn to_simplified(s: &str) -> String {
    t2s().convert(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simplified_to_traditional_by_phrase() {
        assert_eq!(to_traditional("我爱你的头发"), "我愛你的頭髮");
        assert_eq!(to_traditional("发展"), "發展");
        assert_eq!(to_traditional("后来皇后"), "後來皇后");
        assert_eq!(to_traditional("干杯"), "乾杯");
    }

    #[test]
    fn taiwan_variants() {
        assert_eq!(to_traditional("心里"), "心裡");
    }

    #[test]
    fn traditional_and_latin_stay() {
        assert_eq!(to_traditional("我愛你 Love you 123"), "我愛你 Love you 123");
        assert_eq!(to_traditional(""), "");
    }

    #[test]
    fn traditional_to_simplified() {
        assert_eq!(to_simplified("我愛你的頭髮"), "我爱你的头发");
        assert_eq!(to_simplified("告白氣球"), "告白气球");
        assert_eq!(to_simplified("abc"), "abc");
    }
}
