//! Claude notifications, the pure part: a Claude Code hook event (the JSON
//! on `islet.exe --notify`'s stdin) as a `Note`, its text tidied for the
//! pill, and the list of notes waiting to be seen. Notes live in memory
//! only. The sending side is `notify_send.rs`, the island side
//! `app/notify.rs` and `modules/notify.rs`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::i18n::{en, t};

/// `COPYDATASTRUCT::dwData` of a note sent to the island ("NOTF").
pub const COPYDATA_NOTE: usize = 0x4E4F_5446;
/// Longest body kept, in characters.
pub const BODY_MAX: usize = 200;
/// Most notes kept waiting.
pub const INBOX_MAX: usize = 5;

/// Notification types that mean "Claude asks you something". Others
/// (`idle_prompt` repeats a finished turn a minute later) are not shown.
const QUESTIONS: [&str; 2] = ["elicitation_dialog", "agent_needs_input"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// The turn finished (`Stop`).
    Done,
    /// Claude needs your OK to use a tool (`Notification` `permission_prompt`).
    Permission,
    /// Claude asks you something (`AskUserQuestion`, an MCP question).
    Question,
    /// Claude pushed an update of its own (`PushNotification`).
    Update,
}

/// Which kinds the settings let through; missing in config.json = on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kinds {
    #[serde(default = "yes")]
    pub done: bool,
    #[serde(default = "yes")]
    pub permission: bool,
    #[serde(default = "yes")]
    pub question: bool,
    #[serde(default = "yes")]
    pub update: bool,
}

fn yes() -> bool {
    true
}

impl Default for Kinds {
    fn default() -> Kinds {
        Kinds { done: true, permission: true, question: true, update: true }
    }
}

impl Kinds {
    fn slot(&mut self, k: Kind) -> &mut bool {
        match k {
            Kind::Done => &mut self.done,
            Kind::Permission => &mut self.permission,
            Kind::Question => &mut self.question,
            Kind::Update => &mut self.update,
        }
    }

    pub fn allows(mut self, k: Kind) -> bool {
        *self.slot(k)
    }

    pub fn set(&mut self, k: Kind, on: bool) {
        *self.slot(k) = on;
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub kind: Kind,
    /// Claude Code's session id: a newer note of the same session replaces the older.
    pub session: String,
    /// The conversation's title, else the project folder.
    pub title: String,
    pub body: String,
    /// Where a click on the card jumps: the process whose window hosts the
    /// session (the Claude app, a terminal); 0 = unknown.
    #[serde(default)]
    pub host: u32,
    /// The packaged app the session runs in (its AUMID), opened when the
    /// host has no window (the Claude app closed to the tray); "" = none.
    #[serde(default)]
    pub app: String,
}

/// Deepest ancestor-chain step looked at.
const CHAIN_MAX: usize = 32;

/// The ancestors of `pid`, nearest first; `parent` gives a live process's
/// parent (`None` once the chain breaks). Ends at a loop or pid 0.
pub fn ancestors(pid: u32, parent: impl Fn(u32) -> Option<u32>) -> Vec<u32> {
    let mut out = Vec::new();
    let mut p = pid;
    while out.len() < CHAIN_MAX {
        match parent(p) {
            Some(q) if q != 0 && q != pid && !out.contains(&q) => {
                out.push(q);
                p = q;
            }
            _ => break,
        }
    }
    out
}

/// One ancestor of the hook, as seen when the note is sent.
pub struct Proc {
    pub pid: u32,
    /// Lowercase file name.
    pub exe: String,
    /// Has a main window now.
    pub windowed: bool,
    /// Its AUMID, if packaged.
    pub app: Option<String>,
}

/// (host, app) of a note from the hook's ancestors, nearest first: the
/// nearest with a window, the nearest packaged app. The desktop shell
/// started everything, so the search stops there.
pub fn host_and_app(chain: &[Proc]) -> (u32, String) {
    let below_shell = chain.iter().take_while(|p| p.exe != "explorer.exe");
    let (mut host, mut app) = (0, String::new());
    for p in below_shell {
        if host == 0 && p.windowed {
            host = p.pid;
        }
        if app.is_empty() {
            app = p.app.clone().unwrap_or_default();
        }
    }
    (host, app)
}

/// A hook event as a note; `None` for events not shown. `read_title` reads
/// the file `title_file` names (the desktop app's conversation title).
pub fn from_hook(json: &str, read_title: impl Fn(&Path) -> Option<String>) -> Option<Note> {
    // Windows PowerShell pipes with a byte order mark.
    let v: Value = serde_json::from_str(json.trim_start_matches('\u{feff}')).ok()?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("");
    let input = |path: &str| v.pointer(&format!("/tool_input{path}")).and_then(Value::as_str).unwrap_or("");
    let (kind, body) = match (s("hook_event_name"), s("tool_name")) {
        ("Stop", _) => (Kind::Done, s("last_assistant_message")),
        ("Notification", _) if s("notification_type") == "permission_prompt" => (Kind::Permission, s("message")),
        ("Notification", _) if QUESTIONS.contains(&s("notification_type")) => (Kind::Question, s("message")),
        ("PreToolUse", "AskUserQuestion") => (Kind::Question, input("/questions/0/question")),
        ("PreToolUse", "PushNotification") => (Kind::Update, input("/message")),
        _ => return None,
    };
    let transcript = s("transcript_path");
    let title = (!transcript.is_empty())
        .then(|| read_title(&title_file(Path::new(transcript))))
        .flatten()
        .and_then(|j| parse_title(&j))
        .unwrap_or_else(|| project_name(s("cwd")));
    Some(Note { kind, session: s("session_id").to_string(), title, body: clean_body(body, BODY_MAX), host: 0, app: String::new() })
}

/// `…\<session>.jsonl` → `…\<session>\custom-title.json`.
pub fn title_file(transcript: &Path) -> PathBuf {
    transcript.with_extension("").join("custom-title.json")
}

/// `customTitle` from `custom-title.json`, if not blank.
pub fn parse_title(json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    let t = v.get("customTitle")?.as_str()?.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// The last folder of `cwd` (either slash).
pub fn project_name(cwd: &str) -> String {
    let p = cwd.trim_end_matches(['\\', '/']);
    match p.rsplit(['\\', '/']).next() {
        Some(last) if !last.is_empty() => last.to_string(),
        _ => "Claude Code".to_string(),
    }
}

/// Markdown marks dropped, whitespace folded into single spaces, at most
/// `max` characters (then an ellipsis).
pub fn clean_body(s: &str, max: usize) -> String {
    let mut words = Vec::new();
    for line in s.lines() {
        let mut l = line.trim_start();
        l = l.trim_start_matches('#');
        for p in ["> ", ">", "- ", "* "] {
            if let Some(r) = l.trim_start().strip_prefix(p) {
                l = r;
                break;
            }
        }
        let l = l.replace("**", "").replace("__", "").replace('`', "");
        words.extend(l.split_whitespace().map(str::to_string));
    }
    let text = words.join(" ");
    if text.chars().count() > max {
        let mut cut: String = text.chars().take(max).collect();
        cut.push('…');
        cut
    } else {
        text
    }
}

pub struct Entry {
    pub note: Note,
    /// Local minute of the day it arrived.
    pub at_min: u16,
    /// Drawn on the open card: cleared when the pill closes.
    pub shown: bool,
}

/// Notes waiting to be seen, oldest first.
#[derive(Default)]
pub struct Inbox {
    items: Vec<Entry>,
}

impl Inbox {
    /// Add `note` as the newest, replacing the same session's older note.
    pub fn push(&mut self, note: Note, at_min: u16) {
        self.drop_session(&note.session);
        self.items.push(Entry { note, at_min, shown: false });
        if self.items.len() > INBOX_MAX {
            self.items.remove(0);
        }
    }

    pub fn drop_session(&mut self, session: &str) {
        self.items.retain(|e| e.note.session != session);
    }

    pub fn drop_kind(&mut self, kind: Kind) {
        self.items.retain(|e| e.note.kind != kind);
    }

    pub fn newest_first(&self) -> impl Iterator<Item = &Entry> {
        self.items.iter().rev()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn mark_all_shown(&mut self) {
        for e in &mut self.items {
            e.shown = true;
        }
    }

    /// The pill closed: what the card showed is done.
    pub fn clear_shown(&mut self) {
        self.items.retain(|e| !e.shown);
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }
}

/// How long a new note holds the pill open by itself, ms.
pub const POPUP_MS: u64 = 8_000;

/// A new note opens the pill by itself for `POPUP_MS`, like a ringing
/// alarm but briefly: it waits while it may not show (fullscreen, an
/// alarm, the settings), restarts on each new note and ends early when
/// dismissed or when no note is left.
#[derive(Default)]
pub struct Popup {
    pending: bool,
    until: Option<u64>,
    /// Where the cursor was when the card popped up: until it moves, it
    /// was just there (the card opened under it), not looking.
    parked: Option<(i32, i32)>,
}

impl Popup {
    pub fn arrive(&mut self) {
        self.pending = true;
    }

    pub fn dismiss(&mut self) {
        self.pending = false;
        self.until = None;
        self.parked = None;
    }

    /// The card popped up with the cursor at `at` (only while showing).
    pub fn park(&mut self, at: (i32, i32)) {
        if self.until.is_some() {
            self.parked = Some(at);
        }
    }

    /// The cursor at `at` has not moved since the card popped up.
    pub fn parked(&mut self, at: (i32, i32)) -> bool {
        if self.until.is_some() && self.parked == Some(at) {
            return true;
        }
        self.parked = None;
        false
    }

    /// Whether the popup holds the pill open now.
    pub fn update(&mut self, now_ms: u64, may_show: bool, has_notes: bool) -> bool {
        if !has_notes {
            self.dismiss();
        }
        if !may_show {
            // Shown and then blocked: closed for good; waiting: still waits.
            self.until = None;
            return false;
        }
        if std::mem::take(&mut self.pending) {
            self.until = Some(now_ms + POPUP_MS);
        }
        if self.until.is_some_and(|t| now_ms >= t) {
            self.until = None;
        }
        self.until.is_some()
    }

    /// When it closes by itself (for the timer).
    pub fn deadline(&self) -> Option<u64> {
        self.until
    }
}

pub fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Done => t("完成了", "Done"),
        Kind::Permission => t("要你允許", "Needs your OK"),
        Kind::Question => t("問你問題", "Has a question"),
        Kind::Update => t("有更新", "Update"),
    }
}

/// The resting pill: the newest note, and how many more wait.
pub fn compact_text(inbox: &Inbox) -> Option<String> {
    let e = inbox.newest_first().next()?;
    let mut s = format!("{} · {}", e.note.title, kind_label(e.note.kind));
    let more = inbox.len() - 1;
    if more > 0 {
        s += &if en() { format!(" · {more} more") } else { format!("・還有 {more} 個") };
    }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    const STOP: &str = r#"{"session_id":"s1","transcript_path":"C:\\Users\\User\\.claude\\projects\\p\\abc.jsonl","cwd":"C:\\Users\\User\\work\\islet","hook_event_name":"Stop","last_assistant_message":"**歌詞開關**合併為一個。\n\n- 已 commit 到 `main`"}"#;

    #[test]
    fn from_hook_keeps_chinese_title_and_project() {
        let n = from_hook(STOP, |p| {
            assert_eq!(p, Path::new(r"C:\Users\User\.claude\projects\p\abc\custom-title.json"));
            Some(r#"{"customTitle":"音樂歌詞模式頁面"}"#.into())
        })
        .unwrap();
        assert_eq!(
            n,
            Note {
                kind: Kind::Done,
                session: "s1".into(),
                title: "音樂歌詞模式頁面".into(),
                body: "歌詞開關合併為一個。 已 commit 到 main".into(),
                host: 0,
                app: String::new()
            }
        );
        let n = from_hook(STOP, |_| None).unwrap();
        assert_eq!(n.title, "islet");
    }

    #[test]
    fn notification_types() {
        let j = |t: &str| {
            format!(
                r#"{{"session_id":"s","cwd":"C:/x/proj","hook_event_name":"Notification","message":"Claude needs your permission to use Bash","notification_type":"{t}"}}"#
            )
        };
        for (t, k) in [
            ("permission_prompt", Kind::Permission),
            ("elicitation_dialog", Kind::Question),
            ("agent_needs_input", Kind::Question),
        ] {
            let n = from_hook(&j(t), |_| None).unwrap();
            assert_eq!(
                (n.kind, n.body.as_str(), n.title.as_str()),
                (k, "Claude needs your permission to use Bash", "proj")
            );
        }
        for t in ["idle_prompt", "auth_success", "agent_completed"] {
            assert_eq!(from_hook(&j(t), |_| None), None);
        }
        assert_eq!(from_hook(r#"{"hook_event_name":"SessionStart","session_id":"s","cwd":"x"}"#, |_| None), None);
        assert_eq!(from_hook("not json", |_| None), None);
    }

    fn pre_tool(tool: &str, input: &str) -> String {
        format!(r#"{{"session_id":"s","cwd":"C:/x/proj","hook_event_name":"PreToolUse","tool_name":"{tool}","tool_input":{input}}}"#)
    }

    #[test]
    fn ask_user_question_is_a_question() {
        let j = pre_tool(
            "AskUserQuestion",
            r#"{"questions":[{"question":"要用 **哪個** 圖示？","header":"圖示"},{"question":"第二題"}]}"#,
        );
        let n = from_hook(&j, |_| None).unwrap();
        assert_eq!((n.kind, n.body.as_str(), n.title.as_str()), (Kind::Question, "要用 哪個 圖示？", "proj"));
        // No question text: still a question, empty body.
        let n = from_hook(&pre_tool("AskUserQuestion", "{}"), |_| None).unwrap();
        assert_eq!((n.kind, n.body.as_str()), (Kind::Question, ""));
    }

    #[test]
    fn a_byte_order_mark_is_ignored() {
        let j = format!("\u{feff}{}", pre_tool("PushNotification", r#"{"message":"m"}"#));
        assert_eq!(from_hook(&j, |_| None).map(|n| n.kind), Some(Kind::Update));
    }

    #[test]
    fn push_notification_is_an_update() {
        let n = from_hook(&pre_tool("PushNotification", r#"{"message":"build failed: 2 auth tests"}"#), |_| None).unwrap();
        assert_eq!((n.kind, n.body.as_str()), (Kind::Update, "build failed: 2 auth tests"));
    }

    #[test]
    fn other_tools_are_not_notes() {
        assert_eq!(from_hook(&pre_tool("Bash", r#"{"command":"ls"}"#), |_| None), None);
        let post = r#"{"session_id":"s","cwd":"x","hook_event_name":"PostToolUse","tool_name":"PushNotification","tool_input":{"message":"m"}}"#;
        assert_eq!(from_hook(post, |_| None), None);
    }

    #[test]
    fn kinds_switch_each_kind() {
        let mut k = Kinds::default();
        assert!([Kind::Done, Kind::Permission, Kind::Question, Kind::Update].into_iter().all(|x| k.allows(x)));
        k.set(Kind::Update, false);
        assert!(!k.allows(Kind::Update) && k.allows(Kind::Done));
        // Missing fields in config.json are on.
        let k: Kinds = serde_json::from_str(r#"{"question":false}"#).unwrap();
        assert!(!k.allows(Kind::Question) && k.allows(Kind::Permission) && k.allows(Kind::Done) && k.allows(Kind::Update));
    }

    #[test]
    fn ancestors_nearest_first_until_the_chain_breaks() {
        let tree = |p: u32| [(1, 2), (2, 3), (3, 4)].iter().find(|e| e.0 == p).map(|e| e.1);
        assert_eq!(ancestors(1, tree), [2, 3, 4]);
        // A loop (back to itself or to one seen) or pid 0 ends it.
        assert_eq!(ancestors(1, |p| Some(if p == 1 { 2 } else { 1 })), [2]);
        assert_eq!(ancestors(1, |p| Some(if p == 3 { 2 } else { p + 1 })), [2, 3]);
        assert_eq!(ancestors(1, |_| Some(0)), [] as [u32; 0]);
        assert_eq!(ancestors(1, |p| Some(p + 1)).len(), CHAIN_MAX);
    }

    fn proc(pid: u32, exe: &str, windowed: bool, app: Option<&str>) -> Proc {
        Proc { pid, exe: exe.into(), windowed, app: app.map(str::to_string) }
    }

    #[test]
    fn host_is_the_nearest_window_and_app_the_nearest_package() {
        const CLAUDE: &str = "Claude_pzs8sxrjxfjjc!Claude";
        // bash ← claude code ← Claude utility ← Claude (window) ← explorer
        let mut chain = vec![
            proc(2, "bash.exe", false, None),
            proc(3, "claude.exe", false, None),
            proc(4, "claude.exe", false, Some(CLAUDE)),
            proc(5, "claude.exe", true, Some(CLAUDE)),
            proc(9, "explorer.exe", true, None),
        ];
        assert_eq!(host_and_app(&chain), (5, CLAUDE.to_string()));
        // Closed to the tray: no window short of the desktop shell, which never counts.
        chain[3].windowed = false;
        assert_eq!(host_and_app(&chain), (0, CLAUDE.to_string()));
        // A terminal without a package; the chain broke (a parent exited).
        let chain = [proc(2, "bash.exe", false, None), proc(3, "claude.exe", false, None)];
        assert_eq!(host_and_app(&chain), (0, String::new()));
        // Past the desktop shell nothing counts.
        let chain = [proc(9, "explorer.exe", false, None), proc(10, "x.exe", true, Some("A!b"))];
        assert_eq!(host_and_app(&chain), (0, String::new()));
    }

    #[test]
    fn notes_without_host_still_parse() {
        let n: Note = serde_json::from_str(r#"{"kind":"Done","session":"s","title":"t","body":"b"}"#).unwrap();
        assert_eq!((n.host, n.app.as_str()), (0, ""));
    }

    #[test]
    fn stop_without_message_has_empty_body() {
        let n = from_hook(r#"{"session_id":"s","cwd":"C:\\a\\b\\","hook_event_name":"Stop"}"#, |_| None).unwrap();
        assert_eq!((n.title.as_str(), n.body.as_str()), ("b", ""));
    }

    #[test]
    fn project_name_handles_slashes() {
        assert_eq!(project_name(r"C:\a\islet"), "islet");
        assert_eq!(project_name("C:/a/islet/"), "islet");
        assert_eq!(project_name(r"C:\"), "C:");
        assert_eq!(project_name(""), "Claude Code");
    }

    #[test]
    fn parse_title_ignores_blank() {
        assert_eq!(parse_title(r#"{"customTitle":"  x  "}"#), Some("x".into()));
        assert_eq!(parse_title(r#"{"customTitle":"  "}"#), None);
        assert_eq!(parse_title("{}"), None);
    }

    #[test]
    fn clean_body_cuts_by_chars() {
        assert_eq!(clean_body("# 標題\n> 引言\n* 項目  **粗**", 200), "標題 引言 項目 粗");
        let long = "字".repeat(300);
        let c = clean_body(&long, BODY_MAX);
        assert_eq!(c.chars().count(), BODY_MAX + 1);
        assert!(c.ends_with('…'));
    }

    fn note(s: &str, k: Kind) -> Note {
        Note { kind: k, session: s.into(), title: format!("t{s}"), body: String::new(), host: 0, app: String::new() }
    }

    #[test]
    fn same_session_replaces_and_moves_to_newest() {
        let mut b = Inbox::default();
        b.push(note("a", Kind::Question), 1);
        b.push(note("b", Kind::Done), 2);
        b.push(note("a", Kind::Done), 3);
        let v: Vec<_> = b.newest_first().map(|e| (e.note.session.as_str(), e.note.kind, e.at_min)).collect();
        assert_eq!(v, [("a", Kind::Done, 3), ("b", Kind::Done, 2)]);
    }

    #[test]
    fn keeps_at_most_five() {
        let mut b = Inbox::default();
        for i in 0..7 {
            b.push(note(&i.to_string(), Kind::Done), i);
        }
        assert_eq!(b.len(), INBOX_MAX);
        assert_eq!(b.newest_first().last().unwrap().note.session, "2");
    }

    #[test]
    fn push_after_mark_is_not_shown() {
        let mut b = Inbox::default();
        b.push(note("a", Kind::Done), 1);
        b.push(note("b", Kind::Done), 1);
        b.mark_all_shown();
        b.push(note("c", Kind::Done), 2);
        b.push(note("a", Kind::Question), 2); // replaced: new, not shown
        b.clear_shown();
        let v: Vec<_> = b.newest_first().map(|e| e.note.session.clone()).collect();
        assert_eq!(v, ["a", "c"]);
    }

    #[test]
    fn popup_opens_for_a_while_when_it_may() {
        let mut p = Popup::default();
        assert!(!p.update(0, true, true));
        p.arrive();
        // Fullscreen (or an alarm, the settings): waits.
        assert!(!p.update(100, false, true));
        assert_eq!(p.deadline(), None);
        assert!(p.update(1_000, true, true));
        assert_eq!(p.deadline(), Some(1_000 + POPUP_MS));
        assert!(p.update(1_000 + POPUP_MS - 1, true, true));
        assert!(!p.update(1_000 + POPUP_MS, true, true));
        assert_eq!(p.deadline(), None);
    }

    #[test]
    fn popup_restarts_on_a_new_note_and_ends_when_dismissed_or_empty() {
        let mut p = Popup::default();
        p.arrive();
        assert!(p.update(0, true, true));
        p.arrive();
        assert!(p.update(5_000, true, true));
        assert_eq!(p.deadline(), Some(5_000 + POPUP_MS));
        p.dismiss();
        assert!(!p.update(5_001, true, true));
        p.arrive();
        // The notes went (the card was clicked): no popup.
        assert!(!p.update(6_000, true, false));
        assert!(!p.update(6_001, true, true));
    }

    #[test]
    fn a_parked_cursor_is_not_looking() {
        let mut p = Popup::default();
        p.arrive();
        assert!(p.update(0, true, true));
        p.park((900, 0));
        // The card opened under a cursor that has not moved: not looking.
        assert!(p.parked((900, 0)));
        // Moved: looking from now on, even back at the same spot.
        assert!(!p.parked((901, 0)));
        assert!(!p.parked((900, 0)));
        // No popup: never parked.
        let mut q = Popup::default();
        q.park((5, 5));
        assert!(!q.parked((5, 5)));
    }

    #[test]
    fn popup_shown_then_blocked_closes() {
        let mut p = Popup::default();
        p.arrive();
        assert!(p.update(0, true, true));
        // Fullscreen came up meanwhile: closed, not resumed later.
        assert!(!p.update(10, false, true));
        assert!(!p.update(20, true, true));
    }

    #[test]
    fn drop_kind_only_that_kind() {
        let mut b = Inbox::default();
        b.push(note("a", Kind::Update), 1);
        b.push(note("b", Kind::Done), 1);
        b.push(note("c", Kind::Update), 1);
        b.drop_kind(Kind::Update);
        assert_eq!(b.newest_first().map(|e| e.note.session.as_str()).collect::<Vec<_>>(), ["b"]);
    }

    #[test]
    fn drop_session_only_that_one() {
        let mut b = Inbox::default();
        b.push(note("a", Kind::Question), 1);
        b.push(note("b", Kind::Question), 1);
        b.drop_session("a");
        assert_eq!(b.newest_first().map(|e| e.note.session.as_str()).collect::<Vec<_>>(), ["b"]);
    }

    #[test]
    fn compact_text_counts_the_rest() {
        let mut b = Inbox::default();
        assert_eq!(compact_text(&b), None);
        b.push(note("a", Kind::Permission), 1);
        assert_eq!(compact_text(&b).unwrap(), "ta · 要你允許");
        b.push(note("b", Kind::Done), 2);
        assert_eq!(compact_text(&b).unwrap(), "tb · 完成了・還有 1 個");
        crate::i18n::set(crate::i18n::Lang::En);
        assert_eq!(compact_text(&b).unwrap(), "tb · Done · 1 more");
    }
}
