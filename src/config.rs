use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Config {
    #[serde(default)]
    pub online_lyrics: bool,
    #[serde(default)]
    pub always_minimal: bool,
    /// The one lyrics switch (the player's button): the current line in the
    /// resting pill while music plays, and the player's lyrics page.
    #[serde(default = "yes")]
    pub show_lyrics: bool,
    /// When the Claude plan's weekly limit resets (as claude.ai shows it).
    #[serde(default)]
    pub weekly_reset: WeeklyReset,
    /// Settings page: which pages and cues are on, and the clock format.
    #[serde(default = "yes")]
    pub show_todo: bool,
    #[serde(default = "yes")]
    pub show_claude: bool,
    #[serde(default = "yes")]
    pub claude_ring: bool,
    /// Ask Anthropic's usage endpoint for the official % (consent asked
    /// when switched on; see `claude_api`).
    #[serde(default)]
    pub claude_online: bool,
    /// Show Claude Code's hook notifications on the island.
    #[serde(default = "yes")]
    pub claude_notify: bool,
    /// Which kinds of Claude notifications are shown (each on by default).
    #[serde(default)]
    pub notify_kinds: crate::notify::Kinds,
    #[serde(default)]
    pub clock_12h: bool,
    /// Which date style the clock shows (see `clock::date_text`).
    #[serde(default)]
    pub date_format: u8,
    /// The month calendar beside the Expanded clock.
    #[serde(default = "yes")]
    pub clock_calendar: bool,
    #[serde(default = "yes")]
    pub show_hardware: bool,
    /// Show Chinese lyrics in Traditional characters (tray menu).
    #[serde(default = "yes")]
    pub lyrics_traditional: bool,
    /// Alarm reminder: minutes ahead (see `alarm::LEADS`) and sound mode (0..=2).
    #[serde(default = "default_lead")]
    pub alarm_lead: u8,
    #[serde(default = "default_sound")]
    pub alarm_sound: u8,
    /// Whole-island scale per primary monitor (`monitor::MonitorId::key`), percent.
    #[serde(default)]
    pub monitor_scales: BTreeMap<String, u16>,
    /// Dwell before the pill opens fully, ms (see `clamp_open_delay`).
    #[serde(default = "default_open_delay")]
    pub open_delay_ms: u16,
    /// Briefly show the input mode next to the time after a switch.
    #[serde(default = "yes")]
    pub show_ime: bool,
    /// Interface language (`i18n::Lang`): 0 Chinese, 1 English.
    #[serde(default)]
    pub language: u8,
    /// The pages in the order the settings arranged (module ids; see
    /// `pages::normalize_order`). Empty = the default order.
    #[serde(default)]
    pub page_order: Vec<String>,
    /// The global `Ctrl+Alt+` shortcuts (see `hotkeys`).
    #[serde(default = "yes")]
    pub hotkeys: bool,
    /// Each shortcut's chord by action (`hotkeys::KeyMap`): missing = default.
    #[serde(default)]
    pub hotkey_keys: crate::hotkeys::KeyMap,
    /// The island's look (`layout::Style`): 0 notch, 1 capsule.
    #[serde(default)]
    pub style: u8,
}

/// What the settings page switches, shared by the App and the modules.
/// `autostart` mirrors the registry and is not saved in the config.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Prefs {
    pub show_todo: bool,
    pub show_claude: bool,
    pub claude_ring: bool,
    pub claude_online: bool,
    pub claude_notify: bool,
    pub clock_12h: bool,
    pub date_format: u8,
    pub clock_calendar: bool,
    pub show_hardware: bool,
    pub autostart: bool,
    pub alarm_lead: u8,
    pub alarm_sound: u8,
}

impl Config {
    pub fn prefs(&self, autostart: bool) -> Prefs {
        Prefs {
            show_todo: self.show_todo,
            show_claude: self.show_claude,
            claude_ring: self.claude_ring,
            claude_online: self.claude_online,
            claude_notify: self.claude_notify,
            clock_12h: self.clock_12h,
            date_format: self.date_format,
            clock_calendar: self.clock_calendar,
            show_hardware: self.show_hardware,
            autostart,
            alarm_lead: crate::alarm::sanitize_lead(self.alarm_lead),
            alarm_sound: crate::alarm::sanitize_sound(self.alarm_sound),
        }
    }
}

/// A weekly reset time, local: ISO weekday (1 = Monday .. 7 = Sunday) and hour.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub struct WeeklyReset {
    pub weekday: u8,
    pub hour: u8,
}

impl Default for WeeklyReset {
    fn default() -> Self {
        WeeklyReset { weekday: 1, hour: 0 }
    }
}

fn yes() -> bool {
    true
}

fn default_lead() -> u8 {
    5
}

fn default_sound() -> u8 {
    1
}

fn default_open_delay() -> u16 {
    crate::hover::DEFAULT_OPEN_DELAY_MS as u16
}

pub const SCALE_MIN: u16 = 75;
pub const SCALE_MAX: u16 = 200;
pub const SCALE_STEP: u16 = 5;
pub const OPEN_DELAY_MIN: u16 = 150;
pub const OPEN_DELAY_MAX: u16 = 1500;
pub const OPEN_DELAY_STEP: u16 = 50;

/// `v` rounded to the nearest multiple of `step` (halves up), within `min..=max`.
fn snap(v: u16, min: u16, max: u16, step: u16) -> u16 {
    let v = v.clamp(min, max);
    ((v + step / 2) / step * step).clamp(min, max)
}

/// A scale percent within 75..=200, on a multiple of 5.
pub fn clamp_scale(pct: u16) -> u16 {
    snap(pct, SCALE_MIN, SCALE_MAX, SCALE_STEP)
}

/// The saved scale for monitor `key` in `scales` (100 when never set).
pub fn saved_scale(scales: &BTreeMap<String, u16>, key: &str) -> u16 {
    scales.get(key).map_or(100, |&v| clamp_scale(v))
}

/// An open delay within 150..=1500 ms, on a multiple of 50.
pub fn clamp_open_delay(ms: u16) -> u16 {
    snap(ms, OPEN_DELAY_MIN, OPEN_DELAY_MAX, OPEN_DELAY_STEP)
}

/// The largest scale (multiple of 5, within range) at which a window
/// `window_w_dip` wide still fits a screen `screen_w_px` wide.
pub fn max_scale_pct(dpi_scale: f32, screen_w_px: i32, window_w_dip: f32) -> u16 {
    let mut pct = SCALE_MAX;
    while pct > SCALE_MIN && window_w_dip * dpi_scale * pct as f32 / 100.0 > screen_w_px as f32 {
        pct -= SCALE_STEP;
    }
    pct
}

/// The scale in effect: the saved one, unless the screen cannot fit it.
pub fn effective_scale_pct(saved: u16, max: u16) -> u16 {
    saved.min(max)
}

impl Default for Config {
    fn default() -> Self {
        Config {
            online_lyrics: false,
            always_minimal: false,
            show_lyrics: true,
            weekly_reset: WeeklyReset::default(),
            show_todo: true,
            show_claude: true,
            claude_ring: true,
            claude_online: false,
            claude_notify: true,
            notify_kinds: crate::notify::Kinds::default(),
            clock_12h: false,
            date_format: 0,
            clock_calendar: true,
            show_hardware: true,
            lyrics_traditional: true,
            alarm_lead: default_lead(),
            alarm_sound: default_sound(),
            monitor_scales: BTreeMap::new(),
            open_delay_ms: default_open_delay(),
            show_ime: true,
            language: 0,
            page_order: Vec::new(),
            hotkeys: true,
            hotkey_keys: BTreeMap::new(),
            style: 0,
        }
    }
}

/// Parse config JSON; corrupt input yields the default config.
pub fn parse(s: &str) -> Config {
    serde_json::from_str(s).unwrap_or_default()
}

fn config_path(base: &Path) -> PathBuf {
    base.join("islet").join("config.json")
}

fn load_from(base: &Path) -> Config {
    std::fs::read_to_string(config_path(base))
        .map(|s| parse(&s))
        .unwrap_or_default()
}

fn save_to(base: &Path, c: &Config) -> std::io::Result<()> {
    let path = config_path(base);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_string_pretty(c).map_err(std::io::Error::other)?;
    std::fs::write(path, json)
}

fn appdata() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(PathBuf::from)
}

pub fn load() -> Config {
    appdata().map(|b| load_from(&b)).unwrap_or_default()
}

pub fn save(c: &Config) -> std::io::Result<()> {
    let base = appdata()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "APPDATA not set"))?;
    save_to(&base, c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip() {
        let base = std::env::temp_dir().join(format!("islet-cfg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(load_from(&base), Config::default());
        let c = Config {
            online_lyrics: true,
            always_minimal: true,
            show_lyrics: false,
            weekly_reset: WeeklyReset { weekday: 3, hour: 18 },
            show_todo: false,
            show_claude: false,
            claude_ring: false,
            claude_online: true,
            claude_notify: false,
            notify_kinds: crate::notify::Kinds { done: true, permission: false, question: true, update: false },
            clock_12h: true,
            date_format: 3,
            clock_calendar: false,
            show_hardware: false,
            lyrics_traditional: false,
            alarm_lead: 10,
            alarm_sound: 2,
            monitor_scales: [("m".to_string(), 130)].into(),
            open_delay_ms: 400,
            show_ime: false,
            language: 1,
            page_order: vec!["claude".into(), "clock".into()],
            hotkeys: false,
            hotkey_keys: BTreeMap::new(),
            style: 1,
        };
        save_to(&base, &c).unwrap();
        assert_eq!(load_from(&base), c);
        assert_eq!(parse(&serde_json::to_string(&c).unwrap()), c);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn style_defaults_to_notch() {
        assert_eq!(Config::default().style, 0);
        assert_eq!(parse("{}").style, 0, "old configs keep the notch");
        assert_eq!(parse(r#"{"style":1}"#).style, 1);
    }

    #[test]
    fn alarm_options_default_for_old_configs() {
        let c = parse("{}");
        assert_eq!((c.alarm_lead, c.alarm_sound), (5, 1));
        let p = parse(r#"{"alarm_lead":7,"alarm_sound":9}"#).prefs(false);
        assert_eq!((p.alarm_lead, p.alarm_sound), (5, 1), "out-of-range values fall back");
    }

    #[test]
    fn calendar_beside_the_clock_by_default() {
        assert!(Config::default().clock_calendar);
        assert!(parse("{}").clock_calendar, "old configs get the calendar");
        assert!(!parse(r#"{"clock_calendar":false}"#).clock_calendar);
        assert!(parse("{}").prefs(false).clock_calendar);
    }

    #[test]
    fn input_hint_defaults_on() {
        assert!(Config::default().show_ime);
        assert!(parse("{}").show_ime, "configs from before the hint");
        assert!(!parse(r#"{"show_ime":false}"#).show_ime);
    }

    #[test]
    fn a_saved_lyrics_mode_from_the_first_build_is_ignored() {
        let c = parse(r#"{"show_lyrics":false,"lyrics_mode":true}"#);
        assert!(!c.show_lyrics);
        assert_eq!(c, Config { show_lyrics: false, ..Config::default() });
    }

    #[test]
    fn traditional_lyrics_default_on() {
        assert!(Config::default().lyrics_traditional);
        assert!(parse("{}").lyrics_traditional, "configs from before the switch");
    }

    #[test]
    fn config_corrupt_defaults() {
        assert_eq!(parse("{"), Config::default());
    }

    #[test]
    fn config_missing_field_defaults() {
        let c = parse(r#"{"online_lyrics":true}"#);
        assert!(c.online_lyrics);
        assert!(!c.always_minimal);
        assert!(c.show_lyrics, "older configs keep lyrics in the pill");
        assert!(Config::default().show_lyrics);
        assert!(!Config::default().online_lyrics, "never online by default");
        assert!(!parse(r#"{"show_lyrics":false}"#).show_lyrics);
    }

    #[test]
    fn settings_fields_default_on_for_old_configs() {
        let c = parse(r#"{"online_lyrics":true}"#);
        assert!(c.show_todo && c.show_claude && c.claude_ring && c.show_hardware && c.claude_notify);
        assert!(!c.clock_12h, "24-hour clock by default");
        assert_eq!(c.date_format, 0, "11月23日 週一 by default");
        assert_eq!(c, Config { online_lyrics: true, ..Config::default() });
        let p = parse(r#"{"show_todo":false,"clock_12h":true,"date_format":2}"#).prefs(true);
        assert_eq!(p, Prefs { show_todo: false, show_claude: true, claude_ring: true, claude_online: false, claude_notify: true, clock_12h: true, date_format: 2, clock_calendar: true, show_hardware: true, autostart: true, alarm_lead: 5, alarm_sound: 1 });
        assert!(!parse(r#"{"show_hardware":false}"#).prefs(false).show_hardware);
    }

    #[test]
    fn hotkey_keys_roundtrip() {
        use crate::hotkeys::{chord_of, Action, Chord};
        assert!(parse("{}").hotkey_keys.is_empty());
        let c = parse(r#"{"hotkey_keys":{"todo":null,"next":{"mods":3,"vk":78}}}"#);
        assert_eq!(chord_of(&c.hotkey_keys, Action::NewTodo), None);
        assert_eq!(chord_of(&c.hotkey_keys, Action::Next), Some(Chord { mods: 3, vk: 78 }));
        assert_eq!(chord_of(&c.hotkey_keys, Action::Prev), Some(Action::Prev.default_chord()));
    }

    #[test]
    fn missing_hotkeys_defaults_on() {
        assert!(parse("{}").hotkeys);
        assert!(!parse(r#"{"hotkeys":false}"#).hotkeys);
    }

    #[test]
    fn notify_kinds_default_on() {
        use crate::notify::Kind;
        assert_eq!(parse("{}").notify_kinds, crate::notify::Kinds::default());
        let c = parse(r#"{"notify_kinds":{"update":false}}"#);
        assert!(!c.notify_kinds.allows(Kind::Update) && c.notify_kinds.allows(Kind::Done));
    }

    #[test]
    fn weekly_reset_is_configurable() {
        assert_eq!(Config::default().weekly_reset, WeeklyReset { weekday: 1, hour: 0 });
        assert_eq!(parse("{}").weekly_reset, WeeklyReset::default());
        let c = parse(r#"{"weekly_reset":{"weekday":4,"hour":9}}"#);
        assert_eq!(c.weekly_reset, WeeklyReset { weekday: 4, hour: 9 });
    }

    #[test]
    fn scale_and_delay_clamp_to_range_and_step() {
        assert_eq!(clamp_scale(0), 75);
        assert_eq!(clamp_scale(999), 200);
        assert_eq!(clamp_scale(123), 125);
        assert_eq!(clamp_scale(122), 120);
        assert_eq!(clamp_open_delay(5), 150);
        assert_eq!(clamp_open_delay(60000), 1500);
        assert_eq!(clamp_open_delay(724), 700);
        assert_eq!(clamp_open_delay(725), 750);
    }

    #[test]
    fn per_monitor_scale_defaults_and_old_configs() {
        let c = parse("{}");
        assert_eq!(c.open_delay_ms, 700);
        assert!(c.monitor_scales.is_empty());
        assert_eq!(saved_scale(&c.monitor_scales, r"MONITOR\DEL4321\x"), 100);
        let c = parse(r#"{"monitor_scales":{"a":120,"b":3},"open_delay_ms":5}"#);
        let s = |k: &str| saved_scale(&c.monitor_scales, k);
        assert_eq!((s("a"), s("b"), s("zz")), (120, 75, 100));
        assert_eq!(clamp_open_delay(c.open_delay_ms), 150);
    }

    #[test]
    fn scale_never_makes_the_window_wider_than_the_screen() {
        // 600 DIP window, 150% DPI = 900 px at 100%.
        assert_eq!(max_scale_pct(1.5, 1920, 600.0), 200);
        assert_eq!(max_scale_pct(1.5, 1280, 600.0), 140);
        assert_eq!(max_scale_pct(2.0, 800, 600.0), 75);
        assert_eq!(effective_scale_pct(180, 140), 140);
        assert_eq!(effective_scale_pct(120, 200), 120);
    }
}
