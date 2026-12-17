//! Claude notifications on the App: `WM_COPYDATA` from `islet.exe --notify`
//! and when notes count as seen (the card was open, then the pill closed).
//! Notes show even while the Claude app is in front: it may be showing
//! another conversation, and islet cannot tell which.

use windows::Win32::Foundation::LPARAM;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::SystemInformation::GetLocalTime;

use super::App;
use crate::layout::IslandState;
use crate::notify::{Kind, Note, COPYDATA_NOTE};

/// The note a `WM_COPYDATA` carries, if it is one.
pub(super) fn note_from_copydata(lp: LPARAM) -> Option<Note> {
    let cds = unsafe { (lp.0 as *const COPYDATASTRUCT).as_ref() }?;
    if cds.dwData != COPYDATA_NOTE || cds.lpData.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize) };
    serde_json::from_slice(bytes).ok()
}

/// Debug builds only: `ISLET_DEBUG_NOTIFY` starts with sample notes.
fn debug_notify_on() -> bool {
    cfg!(debug_assertions) && std::env::var("ISLET_DEBUG_NOTIFY").is_ok()
}

fn local_minute() -> u16 {
    let t = unsafe { GetLocalTime() };
    t.wHour * 60 + t.wMinute
}

/// The pill opened: waiting notes show their card first, unless an alarm
/// rings or the Todo input (`Ctrl+Alt+T`) opened it on its own page.
fn card_on_open(pending: bool, ringing: bool, typing: bool) -> bool {
    pending && !ringing && !typing
}

impl App {
    fn notify_index(&self) -> Option<usize> {
        self.modules.iter().position(|m| m.id() == "notify")
    }

    /// A note from a hook; dropped when switched off (all, or its kind).
    pub(super) fn on_note(&mut self, note: Note) {
        if !self.prefs.get().claude_notify || !self.notify_kinds.allows(note.kind) {
            return;
        }
        self.notes.borrow_mut().push(note, local_minute());
        self.note_popup.arrive();
        self.frame();
    }

    pub(super) fn notes_pending(&self) -> bool {
        !self.notes.borrow().is_empty()
    }

    /// The pill opened or closed: open on the card while notes wait (not
    /// over a ringing alarm); on closing, what the card showed is done.
    pub(super) fn notify_open_changed(&mut self, expanded: bool) {
        if expanded {
            if card_on_open(self.notes_pending(), self.alarm_ringing(), self.typing()) {
                self.page = self.notify_index();
            }
        } else {
            self.notes.borrow_mut().clear_shown();
        }
    }

    /// A click the card took: everything is cleared, so close the pill.
    pub(super) fn after_notify_click(&mut self, module: usize) {
        if Some(module) == self.notify_index() && self.state == IslandState::Expanded {
            self.note_popup.dismiss();
            self.hover.close_now();
        }
    }

    /// The 「Claude 通知」 switch went off: nothing waits any more.
    pub(super) fn set_claude_notify(&mut self, on: bool) {
        if !on {
            self.notes.borrow_mut().clear();
        }
    }

    /// A per-kind switch: off also drops the notes of that kind waiting.
    pub(super) fn set_notify_kind(&mut self, kind: Kind, on: bool) {
        self.notify_kinds.set(kind, on);
        if !on {
            self.notes.borrow_mut().drop_kind(kind);
        }
    }

    /// Debug builds only: `ISLET_DEBUG_NOTIFY=1` starts with a note of each kind, for
    /// screenshots without Claude Code.
    pub(super) fn debug_notify(&mut self) {
        if !debug_notify_on() {
            return;
        }
        let mut n = self.notes.borrow_mut();
        let samples = [
            (Kind::Update, "debug-4", "nightly build", "build failed: 2 auth tests"),
            (Kind::Question, "debug-3", "設定頁面整合", "要用哪個圖示？"),
            (Kind::Permission, "debug-1", "other", "Claude needs your permission to use Bash"),
            (
                Kind::Done,
                "debug-2",
                "音樂歌詞模式頁面",
                "歌詞開關合併為一個，換句捲動動畫已 commit 到 main。之後還要更新安裝版與 README，再請你實機看一次。",
            ),
        ];
        for (kind, session, title, body) in samples {
            n.push(Note { kind, session: session.into(), title: title.into(), body: body.into(), host: 0, app: String::new() }, local_minute());
        }
        drop(n);
        self.note_popup.arrive();
    }
}

#[cfg(test)]
mod tests {
    use super::card_on_open;

    #[test]
    fn the_card_takes_the_open_pill_unless_busy() {
        assert!(card_on_open(true, false, false));
        assert!(!card_on_open(false, false, false), "no notes");
        assert!(!card_on_open(true, true, false), "a ringing alarm keeps its page");
        assert!(!card_on_open(true, false, true), "Ctrl+Alt+T opened the Todo input");
    }
}
