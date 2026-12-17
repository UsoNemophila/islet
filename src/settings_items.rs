//! Everything the settings can change: the items, their labels and kinds,
//! how to read and advance them, and how a change travels to the App as a
//! message. Which panel shows which item is in `settings_layout`.

use crate::config::Config;
use crate::i18n::t;

/// Posted to the island for each change (see `encode`): clicks in the
/// settings panels go through it, so the consent dialog and the lyrics
/// folder run outside the App borrow.
pub const WM_APP_SETTING: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Item {
    Scale,
    OpenDelay,
    AlwaysMinimal,
    ShowTodo,
    ShowClaude,
    ShowHardware,
    ClaudeRing,
    /// Show the input mode next to the time after a switch.
    ImeHint,
    Clock12h,
    DateFormat,
    OnlineLyrics,
    Traditional,
    OpenLyricsDir,
    Autostart,
    /// Windows' own "automatically hide the taskbar".
    HideTaskbar,
    AlarmLead,
    AlarmSound,
    Language,
    /// Official usage from Anthropic's usage endpoint.
    ClaudeOnline,
    /// Claude Code's notifications on the island.
    ClaudeNotify,
    /// One switch per kind of Claude notification.
    NotifyDone,
    NotifyPermission,
    NotifyQuestion,
    NotifyUpdate,
    /// The global `Ctrl+Alt+` shortcuts.
    Hotkeys,
    /// Every shortcut back to its default.
    ResetHotkeys,
    /// The month calendar beside the Expanded clock.
    ClockCalendar,
    /// The island's look: notch or capsule.
    Style,
}

pub const ALL: [Item; 28] = [
    Item::Scale,
    Item::OpenDelay,
    Item::AlwaysMinimal,
    Item::ShowTodo,
    Item::ShowClaude,
    Item::ShowHardware,
    Item::ClaudeRing,
    Item::ImeHint,
    Item::Clock12h,
    Item::DateFormat,
    Item::OnlineLyrics,
    Item::Traditional,
    Item::OpenLyricsDir,
    Item::Autostart,
    Item::HideTaskbar,
    Item::AlarmLead,
    Item::AlarmSound,
    Item::Language,
    Item::ClaudeOnline,
    Item::ClaudeNotify,
    Item::NotifyDone,
    Item::NotifyPermission,
    Item::NotifyQuestion,
    Item::NotifyUpdate,
    Item::Hotkeys,
    Item::ResetHotkeys,
    Item::ClockCalendar,
    Item::Style,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Switch,
    /// A chip; each click moves to the next choice.
    Cycle,
    Slider { min: i32, max: i32, step: i32 },
    Button,
}

/// What the settings show: the saved config plus what is not in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Values {
    pub cfg: Config,
    pub autostart: bool,
    /// The taskbar auto-hides (read from Windows, not saved by islet).
    pub taskbar_autohide: bool,
    pub monitor_label: String,
    /// Scale in effect on the primary monitor, and the most that fits it.
    pub scale_pct: u16,
    pub max_scale_pct: u16,
    /// The line under the shortcuts switch (`hotkeys::taken_text`).
    pub hotkeys_taken: String,
    /// One chip per shortcut, in `hotkeys::ACTIONS` order.
    pub hotkey_chips: Vec<KeyChip>,
}

/// A shortcut's chip in the settings.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyChip {
    pub text: String,
    pub state: ChipState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipState {
    Normal,
    /// No shortcut (「未設定」).
    Unset,
    /// Another app holds it.
    Taken,
    /// Waiting for a new one.
    Recording,
}

impl Item {
    /// The label in a settings panel.
    pub fn label(self) -> &'static str {
        match self {
            Item::Scale => t("整體縮放", "Scale"),
            Item::OpenDelay => t("展開等待", "Open delay"),
            Item::AlwaysMinimal => t("永遠精簡", "Always minimal"),
            Item::ShowTodo | Item::ShowClaude | Item::ShowHardware => t("顯示", "Show"),
            Item::ClaudeRing => t("時間旁的用量圈圈", "Usage ring by the time"),
            Item::ClaudeOnline => t("線上查官方用量", "Official usage online"),
            Item::ClaudeNotify => t("Claude 通知", "Claude notifications"),
            Item::NotifyDone => t("回覆完成", "Finished responses"),
            Item::NotifyPermission => t("要你允許", "Permission requests"),
            Item::NotifyQuestion => t("問你問題", "Questions"),
            Item::NotifyUpdate => t("工作階段更新", "Session updates"),
            Item::ImeHint => t("輸入法提示", "Input method hint"),
            Item::Hotkeys => t("快捷鍵", "Keyboard shortcuts"),
            Item::ResetHotkeys => t("恢復預設", "Reset to defaults"),
            Item::Clock12h => t("12 小時制", "12-hour clock"),
            Item::DateFormat => t("日期格式", "Date format"),
            Item::ClockCalendar => t("月曆", "Calendar"),
            Item::Style => t("外觀", "Appearance"),
            Item::OnlineLyrics => t("線上歌詞（LRCLIB）", "Online lyrics (LRCLIB)"),
            Item::Traditional => t("轉成繁體", "Traditional Chinese"),
            Item::OpenLyricsDir => t("歌詞資料夾", "Lyrics folder"),
            Item::Autostart => t("開機時啟動", "Start with Windows"),
            Item::HideTaskbar => t("自動隱藏工作列", "Auto-hide taskbar"),
            Item::AlarmLead => t("提前", "Early by"),
            Item::AlarmSound => t("提醒方式", "Alert"),
            // Both, so it can be found in either language.
            Item::Language => "語言 Language",
        }
    }

    pub fn kind(self) -> Kind {
        use crate::config::*;
        match self {
            Item::Scale => Kind::Slider { min: SCALE_MIN.into(), max: SCALE_MAX.into(), step: SCALE_STEP.into() },
            Item::OpenDelay => {
                Kind::Slider { min: OPEN_DELAY_MIN.into(), max: OPEN_DELAY_MAX.into(), step: OPEN_DELAY_STEP.into() }
            }
            Item::DateFormat | Item::AlarmLead | Item::AlarmSound | Item::Language | Item::Style => Kind::Cycle,
            Item::OpenLyricsDir | Item::ResetHotkeys => Kind::Button,
            _ => Kind::Switch,
        }
    }

    /// Switch 0/1, the current choice or slider value; 0 for a button.
    pub fn value(self, v: &Values) -> i32 {
        let c = &v.cfg;
        let on = |b: bool| i32::from(b);
        match self {
            Item::Scale => v.scale_pct.into(),
            Item::OpenDelay => c.open_delay_ms.into(),
            Item::AlwaysMinimal => on(c.always_minimal),
            Item::ShowTodo => on(c.show_todo),
            Item::ShowClaude => on(c.show_claude),
            Item::ShowHardware => on(c.show_hardware),
            Item::ClaudeRing => on(c.claude_ring),
            Item::ClaudeOnline => on(c.claude_online),
            Item::ClaudeNotify => on(c.claude_notify),
            Item::NotifyDone | Item::NotifyPermission | Item::NotifyQuestion | Item::NotifyUpdate => {
                self.notify_kind().map_or(0, |k| on(c.notify_kinds.allows(k)))
            }
            Item::ImeHint => on(c.show_ime),
            Item::Hotkeys => on(c.hotkeys),
            Item::Clock12h => on(c.clock_12h),
            Item::ClockCalendar => on(c.clock_calendar),
            Item::DateFormat => c.date_format.into(),
            Item::OnlineLyrics => on(c.online_lyrics),
            Item::Traditional => on(c.lyrics_traditional),
            Item::OpenLyricsDir | Item::ResetHotkeys => 0,
            Item::Autostart => on(v.autostart),
            Item::HideTaskbar => on(v.taskbar_autohide),
            Item::AlarmLead => c.alarm_lead.into(),
            Item::AlarmSound => c.alarm_sound.into(),
            Item::Language => c.language.into(),
            Item::Style => (crate::layout::Style::from_u8(c.style) as u8).into(),
        }
    }

    /// The kind of Claude notification a per-kind switch lets through.
    pub fn notify_kind(self) -> Option<crate::notify::Kind> {
        use crate::notify::Kind as N;
        match self {
            Item::NotifyDone => Some(N::Done),
            Item::NotifyPermission => Some(N::Permission),
            Item::NotifyQuestion => Some(N::Question),
            Item::NotifyUpdate => Some(N::Update),
            _ => None,
        }
    }

    /// What a click asks for: a switch flipped, the next choice; sliders
    /// and buttons keep their value.
    pub fn next(self, v: &Values) -> i32 {
        let cur = self.value(v);
        match self {
            Item::DateFormat => (cur + 1) % i32::from(crate::modules::clock::DATE_FORMATS),
            Item::AlarmLead => crate::alarm::next_lead(cur as u8).into(),
            Item::AlarmSound => crate::alarm::next_sound(cur as u8).into(),
            Item::Language | Item::Style => i32::from(cur == 0),
            _ if self.kind() == Kind::Switch => 1 - cur,
            _ => cur,
        }
    }

    /// The chip text of a choice, the number next to a slider, a button's caption.
    pub fn text(self, v: &Values) -> String {
        let cur = self.value(v);
        match self {
            Item::Scale => format!("{cur}%"),
            Item::OpenDelay => format!("{cur} ms"),
            Item::DateFormat => {
                let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
                crate::modules::clock::date_text(t.wYear, t.wMonth, t.wDay, t.wDayOfWeek, cur as u8)
            }
            Item::OpenLyricsDir => t("開啟", "Open").to_string(),
            Item::ResetHotkeys => t("恢復", "Reset").to_string(),
            // Each language by its own name.
            Item::Language => if cur == 1 { "English" } else { "中文" }.to_string(),
            Item::AlarmLead => crate::alarm::lead_text(cur as u8),
            Item::AlarmSound => crate::alarm::sound_text(cur as u8).to_string(),
            Item::Style => if cur == 1 { t("膠囊", "Capsule") } else { t("貼邊", "Notch") }.to_string(),
            _ => String::new(),
        }
    }
}

/// A change as `WM_APP_SETTING` parameters (WPARAM, LPARAM): the item in
/// the low byte and the commit flag above it; the value in LPARAM.
pub fn encode(item: Item, value: i32, commit: bool) -> (usize, isize) {
    (item as usize | usize::from(commit) << 8, value as isize)
}

pub fn decode(wp: usize, lp: isize) -> Option<(Item, i32, bool)> {
    let item = *ALL.get(wp & 0xFF)?;
    if wp >> 9 != 0 {
        return None;
    }
    Some((item, lp as i32, wp >> 8 & 1 == 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_switch_round_trips() {
        assert_eq!(Item::ClockCalendar.kind(), Kind::Switch);
        assert_eq!(Item::ClockCalendar.label(), "月曆");
        let (wp, lp) = encode(Item::ClockCalendar, 0, true);
        assert_eq!(decode(wp, lp), Some((Item::ClockCalendar, 0, true)));
        for (i, it) in ALL.iter().enumerate() {
            assert_eq!(*it as usize, i, "ALL follows the enum order");
        }
    }

    fn vals() -> Values {
        Values {
            cfg: Config::default(),
            autostart: false,
            taskbar_autohide: true,
            monitor_label: "螢幕".into(),
            scale_pct: 100,
            max_scale_pct: 200,
            hotkeys_taken: String::new(),
            hotkey_chips: Vec::new(),
        }
    }

    #[test]
    fn claude_notify_is_a_switch_on_by_default() {
        let v = vals();
        assert_eq!(Item::ClaudeNotify.kind(), Kind::Switch);
        assert_eq!(Item::ClaudeNotify.value(&v), 1);
        assert_eq!(Item::ClaudeNotify.next(&v), 0);
        let (wp, lp) = encode(Item::ClaudeNotify, 0, true);
        assert_eq!(decode(wp, lp), Some((Item::ClaudeNotify, 0, true)));
    }

    #[test]
    fn each_notification_kind_has_a_switch() {
        use crate::notify::Kind as N;
        let mut v = vals();
        for it in [Item::NotifyDone, Item::NotifyPermission, Item::NotifyQuestion, Item::NotifyUpdate] {
            assert_eq!(it.kind(), Kind::Switch);
            assert_eq!(it.value(&v), 1, "on by default");
            let (wp, lp) = encode(it, 0, true);
            assert_eq!(decode(wp, lp), Some((it, 0, true)));
        }
        v.cfg.notify_kinds.set(N::Question, false);
        assert_eq!(Item::NotifyQuestion.value(&v), 0);
        assert_eq!(Item::NotifyQuestion.next(&v), 1);
        assert_eq!(Item::NotifyQuestion.notify_kind(), Some(N::Question));
        assert_eq!(Item::NotifyUpdate.notify_kind(), Some(N::Update));
        assert_eq!(Item::ClaudeNotify.notify_kind(), None);
    }

    #[test]
    fn reset_is_button() {
        let v = vals();
        assert_eq!(Item::ResetHotkeys.kind(), Kind::Button);
        assert_eq!(Item::ResetHotkeys.text(&v), "恢復");
        assert_eq!(Item::ResetHotkeys.label(), "恢復預設");
    }

    #[test]
    fn hotkeys_is_a_switch_on_by_default() {
        let v = vals();
        assert_eq!(Item::Hotkeys.kind(), Kind::Switch);
        assert_eq!(Item::Hotkeys.value(&v), 1);
        assert_eq!(Item::Hotkeys.next(&v), 0);
        let (wp, lp) = encode(Item::Hotkeys, 0, true);
        assert_eq!(decode(wp, lp), Some((Item::Hotkeys, 0, true)));
    }

    #[test]
    fn all_is_in_enum_order() {
        for (i, it) in ALL.into_iter().enumerate() {
            assert_eq!(it as usize, i, "messages carry the index");
            assert!(!it.label().is_empty());
        }
    }

    #[test]
    fn switches_flip_and_cycles_advance() {
        let v = vals();
        assert_eq!(Item::ShowTodo.value(&v), 1);
        assert_eq!(Item::ShowTodo.next(&v), 0);
        assert_eq!(Item::OnlineLyrics.next(&v), 1);
        assert_eq!(Item::ClaudeOnline.value(&v), 0, "never online by default");
        assert_eq!(Item::ClaudeOnline.kind(), Kind::Switch);
        assert_eq!(Item::Autostart.next(&v), 1);
        assert_eq!(Item::ImeHint.value(&v), 1, "on by default");
        assert_eq!(Item::ImeHint.next(&v), 0);
        assert_eq!(Item::HideTaskbar.value(&v), 1);
        assert_eq!(Item::HideTaskbar.next(&v), 0);
        assert_eq!(Item::AlwaysMinimal.next(&v), 1);
        assert_eq!(Item::DateFormat.next(&v), 1);
        assert_eq!(Item::OpenLyricsDir.kind(), Kind::Button);
        assert_eq!(Item::ShowTodo.kind(), Kind::Switch);
        assert_eq!(Item::DateFormat.kind(), Kind::Cycle);
        assert_eq!(Item::AlarmLead.next(&v), 10, "default 5 -> 10");
        assert_eq!(Item::AlarmSound.next(&v), 2, "default 1 -> 2");
        assert_eq!(Item::AlarmLead.text(&v), "提前 5 分");
        assert_eq!(Item::AlarmSound.text(&v), "提示音");
        assert_eq!(Item::AlarmSound.kind(), Kind::Cycle);
        assert_eq!((Item::Language.value(&v), Item::Language.next(&v)), (0, 1), "Chinese by default");
        assert_eq!(Item::Language.text(&v), "中文");
        assert_eq!(Item::Style.kind(), Kind::Cycle);
        assert_eq!(Item::Style.label(), "外觀");
        assert_eq!((Item::Style.value(&v), Item::Style.next(&v)), (0, 1), "notch by default");
        assert_eq!(Item::Style.text(&v), "貼邊");
        let mut c = vals();
        c.cfg.style = 1;
        assert_eq!((Item::Style.next(&c), Item::Style.text(&c).as_str()), (0, "膠囊"));
        let mut e = vals();
        e.cfg.language = 1;
        assert_eq!((Item::Language.next(&e), Item::Language.text(&e)), (0, "English".to_string()));
    }

    #[test]
    fn labels_follow_the_language() {
        crate::i18n::set(crate::i18n::Lang::En);
        assert_eq!(Item::Scale.label(), "Scale");
        assert_eq!(Item::Language.label(), "語言 Language");
        crate::i18n::set(crate::i18n::Lang::Zh);
        assert_eq!(Item::Scale.label(), "整體縮放");
    }

    #[test]
    fn sliders_report_their_range_and_text() {
        let v = vals();
        assert!(matches!(Item::Scale.kind(), Kind::Slider { min: 75, max: 200, step: 5 }));
        assert!(matches!(Item::OpenDelay.kind(), Kind::Slider { min: 150, max: 1500, step: 50 }));
        assert_eq!((Item::Scale.text(&v), Item::OpenDelay.text(&v)), ("100%".to_string(), "700 ms".to_string()));
        assert_eq!((Item::Scale.value(&v), Item::OpenDelay.value(&v)), (100, 700));
        assert_eq!(Item::Scale.next(&v), 100);
    }

    #[test]
    fn messages_round_trip() {
        for it in ALL {
            for (val, commit) in [(0, true), (1, false), (1500, true), (75, false)] {
                let (wp, lp) = encode(it, val, commit);
                assert_eq!(decode(wp, lp), Some((it, val, commit)));
            }
        }
        assert_eq!(decode(999, 0), None);
    }
}
