//! The global shortcuts: one chord (modifiers and a key) per action, the
//! defaults, the saved map, recording a new chord in the settings, when
//! each may run, and how a chord reads. Registering them with Windows and
//! the recording state are in `app/hotkeys.rs`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::i18n::t;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Prev,
    PlayPause,
    Next,
    /// The player's lyrics button.
    Lyrics,
    /// Open the settings panel, or close it when open.
    Settings,
    /// The ringing alarm, else the Claude notes.
    Dismiss,
    /// The TodoList page with its input box open.
    NewTodo,
    /// Open the pill for `PEEK_MS`.
    Peek,
}

/// The settings rows, top to bottom; a shortcut's `RegisterHotKey` id is
/// its place here plus one.
pub const ACTIONS: [Action; 8] = [
    Action::Prev,
    Action::PlayPause,
    Action::Next,
    Action::Lyrics,
    Action::Settings,
    Action::Dismiss,
    Action::NewTodo,
    Action::Peek,
];

/// Modifier bits, the same as Win32's `HOT_KEY_MODIFIERS`.
pub const ALT: u8 = 1;
pub const CTRL: u8 = 2;
pub const SHIFT: u8 = 4;
pub const WIN: u8 = 8;

/// Modifiers and a virtual-key code.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub struct Chord {
    pub mods: u8,
    pub vk: u16,
}

impl Action {
    /// Its name in `config.json` (`hotkey_keys`).
    pub fn key(self) -> &'static str {
        match self {
            Action::Prev => "prev",
            Action::PlayPause => "play",
            Action::Next => "next",
            Action::Lyrics => "lyrics",
            Action::Settings => "settings",
            Action::Dismiss => "dismiss",
            Action::NewTodo => "todo",
            Action::Peek => "peek",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Action::Prev => t("上一首", "Previous"),
            Action::PlayPause => t("播放／暫停", "Play / pause"),
            Action::Next => t("下一首", "Next"),
            Action::Lyrics => t("歌詞開關", "Lyrics"),
            Action::Settings => t("設定", "Settings"),
            Action::Dismiss => t("關鬧鐘／通知", "Dismiss alarm / notes"),
            Action::NewTodo => t("新增 Todo", "New todo"),
            Action::Peek => t("看一下", "Peek"),
        }
    }

    pub fn hotkey_id(self) -> i32 {
        ACTIONS.iter().position(|&a| a == self).map_or(0, |i| i as i32 + 1)
    }

    pub fn from_hotkey_id(id: i32) -> Option<Action> {
        usize::try_from(id - 1).ok().and_then(|i| ACTIONS.get(i).copied())
    }

    /// `Ctrl+Alt+` J K L Y S A T I (no arrows: many graphics drivers
    /// rotate the screen with `Ctrl+Alt+` arrows).
    pub fn default_chord(self) -> Chord {
        let vk = match self {
            Action::Prev => b'J',
            Action::PlayPause => b'K',
            Action::Next => b'L',
            Action::Lyrics => b'Y',
            Action::Settings => b'S',
            Action::Dismiss => b'A',
            Action::NewTodo => b'T',
            Action::Peek => b'I',
        };
        Chord { mods: CTRL | ALT, vk: vk.into() }
    }
}

/// The saved chords by `Action::key`: missing = the default, `None` = cleared.
pub type KeyMap = BTreeMap<String, Option<Chord>>;

pub fn chord_of(map: &KeyMap, a: Action) -> Option<Chord> {
    map.get(a.key()).copied().unwrap_or(Some(a.default_chord()))
}

/// Give `a` the chord `c`; another action holding it is left without one.
pub fn assign(map: &mut KeyMap, a: Action, c: Option<Chord>) {
    if let Some(c) = c {
        let holders: Vec<Action> = ACTIONS.into_iter().filter(|&o| o != a && chord_of(map, o) == Some(c)).collect();
        for o in holders {
            map.insert(o.key().into(), None);
        }
    }
    map.insert(a.key().into(), c);
}

/// A key pressed while a shortcut is being recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyOutcome {
    /// A modifier on its own: wait for the key.
    Wait,
    /// Esc: keep the old one.
    Cancel,
    /// Delete or Backspace: no shortcut.
    Clear,
    /// No Ctrl, Alt or Win: typing would trip it.
    NeedModifier,
    Set(Chord),
}

pub fn on_key(vk: u16, mods: u8) -> KeyOutcome {
    match vk {
        0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5 => KeyOutcome::Wait,
        0x1B if mods == 0 => KeyOutcome::Cancel,
        0x2E | 0x08 if mods == 0 => KeyOutcome::Clear,
        _ if mods & (CTRL | ALT | WIN) == 0 => KeyOutcome::NeedModifier,
        _ => KeyOutcome::Set(Chord { mods, vk }),
    }
}

/// The keys with a fixed name; the rest are named by Windows.
pub fn key_name(vk: u16) -> Option<&'static str> {
    const LETTERS: [&str; 26] = [
        "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R", "S", "T", "U", "V",
        "W", "X", "Y", "Z",
    ];
    const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
    const F: [&str; 24] = [
        "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12", "F13", "F14", "F15", "F16", "F17",
        "F18", "F19", "F20", "F21", "F22", "F23", "F24",
    ];
    Some(match vk {
        0x41..=0x5A => LETTERS[usize::from(vk - 0x41)],
        0x30..=0x39 => DIGITS[usize::from(vk - 0x30)],
        0x70..=0x87 => F[usize::from(vk - 0x70)],
        0x25 => "←",
        0x26 => "↑",
        0x27 => "→",
        0x28 => "↓",
        0x20 => "Space",
        0x0D => "Enter",
        0x09 => "Tab",
        0x1B => "Esc",
        0x24 => "Home",
        0x23 => "End",
        0x21 => "PgUp",
        0x22 => "PgDn",
        0x2D => "Ins",
        0x2E => "Del",
        0x08 => "Backspace",
        _ => return None,
    })
}

/// `Ctrl+Alt+Shift+Win+` and the key; `fallback` names a key `key_name` does not.
pub fn chord_text(c: Chord, fallback: impl Fn(u16) -> String) -> String {
    let mut s = String::new();
    for (bit, name) in [(CTRL, "Ctrl+"), (ALT, "Alt+"), (SHIFT, "Shift+"), (WIN, "Win+")] {
        if c.mods & bit != 0 {
            s += name;
        }
    }
    match key_name(c.vk) {
        Some(n) => s += n,
        None => s += &fallback(c.vk),
    }
    s
}

pub const PEEK_MS: u64 = 3000;

/// A key while peeking (the island holds the keyboard then).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeekKey {
    Prev,
    Next,
    Close,
    /// Enter: the Todo or alarm page's input box (as its ＋).
    Input,
}

/// J or ← the page before, L or → the next, Esc closes, Enter types on the
/// Todo or alarm page; the rest nothing.
pub fn peek_key(vk: u16) -> Option<PeekKey> {
    match vk {
        0x4A | 0x25 => Some(PeekKey::Prev),
        0x4C | 0x27 => Some(PeekKey::Next),
        0x1B => Some(PeekKey::Close),
        0x0D => Some(PeekKey::Input),
        _ => None,
    }
}

/// The peek's keys, lent to the island while the mouse holds it open
/// (J, ←, L, →, Esc, Enter): registered bare, so only for that long.
pub const HOVER_KEYS: [u16; 6] = [0x4A, 0x25, 0x4C, 0x27, 0x1B, 0x0D];

/// Their `RegisterHotKey` ids: clear of the shortcuts' (`ACTIONS`).
const HOVER_KEY_ID0: i32 = 101;

pub fn hover_key_id(i: usize) -> i32 {
    HOVER_KEY_ID0 + i as i32
}

/// The key a `WM_HOTKEY` id lent while hovering stands for.
pub fn hover_key_vk(id: i32) -> Option<u16> {
    usize::try_from(id - HOVER_KEY_ID0).ok().and_then(|i| HOVER_KEYS.get(i).copied())
}

/// What decides whether the island borrows `HOVER_KEYS`.
#[derive(Clone, Copy, Debug)]
pub struct HoverCtx {
    /// The 「快捷鍵」 switch.
    pub shortcuts_on: bool,
    /// Opened by the mouse, which stays on it (not a note or alarm popping up).
    pub looked_at: bool,
    pub panel_open: bool,
    pub typing: bool,
    /// The island holds the keyboard already.
    pub peeking: bool,
    pub recording: bool,
    pub ringing: bool,
}

/// Only while the mouse holds the pill open and nothing else has the keys:
/// a pill that opened by itself (a note, an alarm) never takes them from
/// whatever is being typed in.
pub fn hover_keys_wanted(c: HoverCtx) -> bool {
    c.shortcuts_on && c.looked_at && !c.panel_open && !c.typing && !c.peeking && !c.recording && !c.ringing
}

/// What the island is doing when a shortcut arrives.
#[derive(Clone, Copy, Debug)]
pub struct Ctx {
    pub fullscreen: bool,
    pub panel_open: bool,
    /// The Todo or alarm input box is open.
    pub typing: bool,
    /// An alarm rings: its page stays on show.
    pub ringing: bool,
}

/// Music, lyrics and dismissing always work; the ones that open the pill
/// wait for fullscreen, the input box (and, but for settings, the panel);
/// a ringing alarm keeps its page from the panel and the Todo input.
pub fn allowed(a: Action, c: Ctx) -> bool {
    match a {
        Action::Settings => !c.fullscreen && !c.typing && !c.ringing,
        Action::NewTodo => !c.fullscreen && !c.panel_open && !c.typing && !c.ringing,
        Action::Peek => !c.fullscreen && !c.panel_open && !c.typing,
        _ => true,
    }
}

/// The line under the settings switch: the shortcuts others hold, or (none
/// taken) how to record one.
pub fn taken_text(taken: &[String]) -> String {
    if taken.is_empty() {
        return t("點一下按鍵格重新錄製；Esc 取消、Delete 清空", "Click a key to record a new one; Esc cancels, Delete clears")
            .to_string();
    }
    if crate::i18n::en() {
        format!("In use by another app: {}", taken.join(", "))
    } else {
        format!("被其他程式使用：{}", taken.join("、"))
    }
}

#[cfg(test)]
mod tests {
    use super::Action::*;
    use super::*;

    fn ch(mods: u8, vk: u16) -> Chord {
        Chord { mods, vk }
    }

    #[test]
    fn defaults() {
        let m = KeyMap::new();
        let want = [(Prev, 0x4A), (PlayPause, 0x4B), (Next, 0x4C), (Lyrics, 0x59), (Settings, 0x53), (Dismiss, 0x41), (NewTodo, 0x54), (Peek, 0x49)];
        for (a, vk) in want {
            assert_eq!(chord_of(&m, a), Some(ch(CTRL | ALT, vk)), "{a:?}");
        }
    }

    #[test]
    fn hotkey_ids_roundtrip() {
        for (i, a) in ACTIONS.into_iter().enumerate() {
            assert_eq!(Action::from_hotkey_id(a.hotkey_id()), Some(a));
            assert!(ACTIONS[i + 1..].iter().all(|o| o.key() != a.key()));
            assert!(!a.label().is_empty());
        }
        assert_eq!(Action::from_hotkey_id(0), None);
        assert_eq!(Action::from_hotkey_id(9), None);
    }

    #[test]
    fn null_is_cleared() {
        let mut m = KeyMap::new();
        m.insert("todo".into(), None);
        assert_eq!(chord_of(&m, NewTodo), None);
        assert_eq!(chord_of(&m, Peek), Some(ch(CTRL | ALT, 0x49)));
    }

    #[test]
    fn assign_moves_from_other() {
        let mut m = KeyMap::new();
        assign(&mut m, Next, Some(ch(CTRL | ALT, 0x4B)));
        assert_eq!(chord_of(&m, Next), Some(ch(CTRL | ALT, 0x4B)));
        assert_eq!(chord_of(&m, PlayPause), None);
        assert_eq!(chord_of(&m, Prev), Some(ch(CTRL | ALT, 0x4A)));
    }

    #[test]
    fn assign_same_is_noop() {
        let mut m = KeyMap::new();
        assign(&mut m, Prev, Some(ch(CTRL | ALT, 0x4A)));
        for a in ACTIONS {
            assert_eq!(chord_of(&m, a), Some(a.default_chord()), "{a:?}");
        }
        assign(&mut m, Prev, None);
        assert_eq!(chord_of(&m, Prev), None);
    }

    #[test]
    fn on_key_rules() {
        assert_eq!(on_key(0x11, CTRL), KeyOutcome::Wait);
        assert_eq!(on_key(0xA4, ALT), KeyOutcome::Wait);
        assert_eq!(on_key(0x5B, WIN), KeyOutcome::Wait);
        assert_eq!(on_key(0x1B, 0), KeyOutcome::Cancel);
        assert_eq!(on_key(0x2E, 0), KeyOutcome::Clear);
        assert_eq!(on_key(0x08, 0), KeyOutcome::Clear);
        assert_eq!(on_key(0x4B, 0), KeyOutcome::NeedModifier);
        assert_eq!(on_key(0x4B, SHIFT), KeyOutcome::NeedModifier);
        assert_eq!(on_key(0x4B, WIN), KeyOutcome::Set(ch(WIN, 0x4B)));
        assert_eq!(on_key(0x1B, CTRL | ALT), KeyOutcome::Set(ch(CTRL | ALT, 0x1B)));
    }

    #[test]
    fn chord_text_names() {
        let none = |_: u16| String::from("?");
        assert_eq!(chord_text(ch(CTRL | ALT, 0x4A), none), "Ctrl+Alt+J");
        assert_eq!(chord_text(ch(CTRL | SHIFT, 0x27), none), "Ctrl+Shift+→");
        assert_eq!(chord_text(ch(WIN | ALT, 0x70), none), "Alt+Win+F1");
        assert_eq!(chord_text(ch(CTRL, 0x35), none), "Ctrl+5");
        assert_eq!(chord_text(ch(CTRL, 0x20), none), "Ctrl+Space");
        assert_eq!(chord_text(ch(CTRL, 0xBA), |_| ";".into()), "Ctrl+;");
    }

    #[test]
    fn taken_text_hint_or_list() {
        assert_eq!(taken_text(&[]), "點一下按鍵格重新錄製；Esc 取消、Delete 清空");
        assert_eq!(
            taken_text(&["Ctrl+Alt+T".into(), "Win+N".into()]),
            "被其他程式使用：Ctrl+Alt+T、Win+N"
        );
    }

    #[test]
    fn peek_keys() {
        assert_eq!(peek_key(0x4A), Some(PeekKey::Prev), "J");
        assert_eq!(peek_key(0x25), Some(PeekKey::Prev), "←");
        assert_eq!(peek_key(0x4C), Some(PeekKey::Next), "L");
        assert_eq!(peek_key(0x27), Some(PeekKey::Next), "→");
        assert_eq!(peek_key(0x1B), Some(PeekKey::Close), "Esc");
        assert_eq!(peek_key(0x0D), Some(PeekKey::Input), "Enter");
        assert_eq!(peek_key(0x4B), None, "K");
        assert_eq!(peek_key(0x26), None, "↑");
    }

    #[test]
    fn allowed_in_fullscreen() {
        let c = Ctx { fullscreen: true, panel_open: false, typing: false, ringing: false };
        for a in [Settings, NewTodo, Peek] {
            assert!(!allowed(a, c), "{a:?}");
        }
        for a in [Prev, PlayPause, Next, Lyrics, Dismiss] {
            assert!(allowed(a, c), "{a:?}");
        }
    }

    #[test]
    fn allowed_with_panel() {
        let c = Ctx { fullscreen: false, panel_open: true, typing: false, ringing: false };
        assert!(allowed(Settings, c));
        assert!(!allowed(NewTodo, c));
        assert!(!allowed(Peek, c));
        assert!(allowed(Next, c));
    }

    #[test]
    fn allowed_while_typing() {
        let c = Ctx { fullscreen: false, panel_open: false, typing: true, ringing: false };
        assert!(!allowed(NewTodo, c));
        assert!(!allowed(Peek, c));
        assert!(!allowed(Settings, c));
        assert!(allowed(PlayPause, c));
    }

    #[test]
    fn allowed_while_ringing() {
        let c = Ctx { fullscreen: false, panel_open: false, typing: false, ringing: true };
        assert!(!allowed(NewTodo, c), "the alarm page stays");
        assert!(!allowed(Settings, c), "no panel over the ringing pill");
        for a in [Dismiss, Prev, PlayPause, Next, Lyrics, Peek] {
            assert!(allowed(a, c), "{a:?}");
        }
    }


    fn hover_ctx() -> HoverCtx {
        HoverCtx { shortcuts_on: true, looked_at: true, panel_open: false, typing: false, peeking: false, recording: false, ringing: false }
    }

    #[test]
    fn hover_keys_while_looked_at() {
        assert!(hover_keys_wanted(hover_ctx()));
    }

    #[test]
    fn no_hover_keys_otherwise() {
        let cases = [
            HoverCtx { shortcuts_on: false, ..hover_ctx() },
            HoverCtx { looked_at: false, ..hover_ctx() },
            HoverCtx { panel_open: true, ..hover_ctx() },
            HoverCtx { typing: true, ..hover_ctx() },
            HoverCtx { peeking: true, ..hover_ctx() },
            HoverCtx { recording: true, ..hover_ctx() },
            HoverCtx { ringing: true, ..hover_ctx() },
        ];
        for c in cases {
            assert!(!hover_keys_wanted(c), "{c:?}");
        }
    }

    #[test]
    fn hover_key_ids() {
        assert_eq!(HOVER_KEYS.len(), 6);
        for (i, &vk) in HOVER_KEYS.iter().enumerate() {
            let id = hover_key_id(i);
            assert!(Action::from_hotkey_id(id).is_none(), "no clash with the shortcuts");
            assert_eq!(hover_key_vk(id), Some(vk));
            assert!(peek_key(vk).is_some());
        }
        assert_eq!(hover_key_vk(1), None);
    }
}
