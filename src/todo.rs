//! Todo list data: items, ordering for display, and the local JSON file
//! (`%APPDATA%\islet\todo.json`). Nothing leaves the machine.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Longest item text kept (characters).
pub const MAX_TEXT: usize = 200;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Item {
    pub text: String,
    #[serde(default)]
    pub done: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct TodoList {
    #[serde(default)]
    pub items: Vec<Item>,
}

impl TodoList {
    /// Add an item (trimmed, capped at `MAX_TEXT` chars); empty text is
    /// ignored. Returns whether one was added.
    pub fn add(&mut self, text: &str) -> bool {
        let t: String = text.trim().chars().take(MAX_TEXT).collect();
        if t.is_empty() {
            return false;
        }
        self.items.push(Item { text: t, done: false });
        true
    }

    /// Insert an open item after the `n`-th open item, counted as shown
    /// (open items come first): 0 puts it on top, past the open items at
    /// the end of them. Same trimming as `add`.
    pub fn insert_after(&mut self, n: usize, text: &str) -> bool {
        let t: String = text.trim().chars().take(MAX_TEXT).collect();
        if t.is_empty() {
            return false;
        }
        let at = if n == 0 {
            0
        } else {
            let open: Vec<usize> = (0..self.items.len()).filter(|&i| !self.items[i].done).collect();
            match open.get(n - 1) {
                Some(&i) if n < open.len() => i + 1,
                _ => self.items.len(),
            }
        };
        self.items.insert(at, Item { text: t, done: false });
        true
    }

    /// What the input box's Enter does: "N text" inserts after the N-th
    /// item, anything else is added at the end.
    pub fn enter(&mut self, text: &str) -> bool {
        match parse_entry(text) {
            (Some(n), rest) => self.insert_after(n, rest),
            (None, rest) => self.add(rest),
        }
    }

    pub fn toggle(&mut self, i: usize) {
        if let Some(it) = self.items.get_mut(i) {
            it.done = !it.done;
        }
    }

    pub fn remove(&mut self, i: usize) {
        if i < self.items.len() {
            self.items.remove(i);
        }
    }

    /// Item indices in display order: open items (oldest first), then done ones.
    pub fn display_order(&self) -> Vec<usize> {
        let idx = |done: bool| (0..self.items.len()).filter(move |&i| self.items[i].done == done);
        idx(false).chain(idx(true)).collect()
    }

    pub fn open_count(&self) -> usize {
        self.items.iter().filter(|i| !i.done).count()
    }
}

/// Split typed text into an insert position and the item: a leading
/// number (ASCII or full-width digits), whitespace, then some text means
/// "insert after item N". Anything else is plain text (trimmed).
pub fn parse_entry(text: &str) -> (Option<usize>, &str) {
    let t = text.trim();
    let digit = |c: char| match c {
        '0'..='9' => Some(c as usize - '0' as usize),
        '０'..='９' => Some(c as usize - '０' as usize),
        _ => None,
    };
    let mut n: usize = 0;
    let mut end = 0;
    for (i, c) in t.char_indices() {
        match digit(c) {
            Some(d) => {
                n = n.saturating_mul(10).saturating_add(d);
                end = i + c.len_utf8();
            }
            None => break,
        }
    }
    let rest = &t[end..];
    if end > 0 && rest.starts_with(char::is_whitespace) && !rest.trim().is_empty() {
        (Some(n), rest.trim())
    } else {
        (None, t)
    }
}

/// Parse the file's JSON; corrupt input yields an empty list.
pub fn parse(s: &str) -> TodoList {
    serde_json::from_str(s).unwrap_or_default()
}

fn path_in(base: &Path) -> PathBuf {
    base.join("islet").join("todo.json")
}

pub fn load_from(base: &Path) -> TodoList {
    std::fs::read_to_string(path_in(base)).map(|s| parse(&s)).unwrap_or_default()
}

/// Write via a temporary file and a rename, so a crash never leaves half a file.
pub fn save_to(base: &Path, list: &TodoList) -> std::io::Result<()> {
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

pub fn load() -> TodoList {
    appdata().map(|b| load_from(&b)).unwrap_or_default()
}

pub fn save(list: &TodoList) -> std::io::Result<()> {
    let base = appdata().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "APPDATA not set"))?;
    save_to(&base, list)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(l: &TodoList) -> Vec<&str> {
        l.items.iter().map(|i| i.text.as_str()).collect()
    }

    #[test]
    fn add_trims_skips_empty_and_caps_length() {
        let mut l = TodoList::default();
        assert!(l.add("  buy milk \n"));
        assert!(!l.add("   "));
        assert!(!l.add(""));
        assert_eq!(texts(&l), ["buy milk"]);
        assert!(l.add(&"字".repeat(300)));
        assert_eq!(l.items[1].text.chars().count(), MAX_TEXT);
        assert!(!l.items[0].done);
    }

    #[test]
    fn toggle_and_remove_ignore_bad_indices() {
        let mut l = TodoList::default();
        l.add("a");
        l.add("b");
        l.toggle(0);
        assert!(l.items[0].done);
        l.toggle(0);
        assert!(!l.items[0].done);
        l.toggle(9);
        l.remove(9);
        l.remove(0);
        assert_eq!(texts(&l), ["b"]);
    }

    #[test]
    fn open_items_come_first_in_display_order() {
        let mut l = TodoList::default();
        for t in ["a", "b", "c", "d"] {
            l.add(t);
        }
        l.toggle(0);
        l.toggle(2);
        assert_eq!(l.display_order(), vec![1, 3, 0, 2]);
        assert_eq!(l.open_count(), 2);
    }

    #[test]
    fn a_number_and_a_space_ask_to_insert() {
        assert_eq!(parse_entry("1 task"), (Some(1), "task"));
        assert_eq!(parse_entry("  0   早會 "), (Some(0), "早會"));
        assert_eq!(parse_entry("12	call mom"), (Some(12), "call mom"));
        // Full-width digits and space (from a Chinese IME) work too.
        assert_eq!(parse_entry("２　作業"), (Some(2), "作業"));
        // No space after the number, or nothing after it: plain text.
        assert_eq!(parse_entry("3份報告"), (None, "3份報告"));
        assert_eq!(parse_entry("3 "), (None, "3"));
        assert_eq!(parse_entry("meeting"), (None, "meeting"));
        assert_eq!(parse_entry("99999999999999999999999 x"), (Some(usize::MAX), "x"));
    }

    #[test]
    fn insert_goes_after_the_nth_shown_item() {
        let mut l = TodoList::default();
        l.add("meeting");
        l.add("homework");
        assert!(l.insert_after(1, "task"));
        assert_eq!(texts(&l), ["meeting", "task", "homework"]);
        assert!(l.insert_after(0, "first"));
        assert_eq!(texts(&l), ["first", "meeting", "task", "homework"]);
        assert!(l.insert_after(99, "last"));
        assert_eq!(texts(&l)[4], "last");
        assert!(!l.insert_after(1, "  "));
        assert_eq!(l.items.len(), 5);
    }

    #[test]
    fn insert_counts_open_items_as_shown() {
        // Shown: b, d (open), then a, c (done). "1 x" lands after b.
        let mut l = TodoList::default();
        for t in ["a", "b", "c", "d"] {
            l.add(t);
        }
        l.toggle(0);
        l.toggle(2);
        l.insert_after(1, "x");
        let shown: Vec<&str> = l.display_order().into_iter().map(|i| l.items[i].text.as_str()).collect();
        assert_eq!(shown, ["b", "x", "d", "a", "c"]);
        // Past the open items: the end of the open ones.
        l.insert_after(3, "y");
        let shown: Vec<&str> = l.display_order().into_iter().map(|i| l.items[i].text.as_str()).collect();
        assert_eq!(shown, ["b", "x", "d", "y", "a", "c"]);
    }

    #[test]
    fn enter_inserts_or_adds() {
        let mut l = TodoList::default();
        assert!(l.enter("meeting"));
        assert!(l.enter("homework"));
        assert!(l.enter("1 task"));
        assert!(l.enter("3份報告"));
        assert_eq!(texts(&l), ["meeting", "task", "homework", "3份報告"]);
    }

    #[test]
    fn file_roundtrip_and_corrupt_input() {
        let base = std::env::temp_dir().join(format!("islet-todo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(load_from(&base), TodoList::default());
        let mut l = TodoList::default();
        l.add("寫報告");
        l.toggle(0);
        l.add("call mom");
        save_to(&base, &l).unwrap();
        assert_eq!(load_from(&base), l);
        assert!(!path_in(&base).with_extension("json.tmp").exists(), "temp file renamed away");
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(parse("{oops"), TodoList::default());
        assert_eq!(parse(r#"{"items":[{"text":"x"}]}"#).items[0], Item { text: "x".into(), done: false });
    }
}
