//! Input method hint: which input mode the foreground window is in (注音
//! Chinese or English, Japanese, an English keyboard...). A worker thread
//! samples it a few times a second and tells the island when the user
//! switched, so the time pill can briefly show the new mode. Only the
//! mode is read: never what is typed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::Ime::ImmGetDefaultIMEWnd;
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, PostMessageW, SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_APP,
    WM_IME_CONTROL,
};

/// Posted to the island on a switch; WPARAM is the index in `MODES`.
pub const WM_APP_IME: u32 = WM_APP + 9;
/// How long the hint stays next to the time.
pub const SHOW_MS: u64 = 2000;
const SAMPLE_MS: u64 = 200;
const IMC_GETCONVERSIONMODE: usize = 0x1;
const IMC_GETOPENSTATUS: usize = 0x5;
const IME_CMODE_NATIVE: usize = 0x1;

/// What the hint shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Chinese input (注音, 倉頡, 拼音...) typing Chinese.
    Zhong,
    /// A Chinese input method in its English mode.
    Ying,
    /// Japanese input typing kana.
    Kana,
    /// Korean input typing Hangul.
    Hangul,
    /// A Japanese or Korean input method in its Latin mode, or another keyboard.
    Alpha,
    /// An English keyboard layout.
    En,
}

pub const MODES: [Mode; 6] = [Mode::Zhong, Mode::Ying, Mode::Kana, Mode::Hangul, Mode::Alpha, Mode::En];

impl Mode {
    pub fn text(self) -> &'static str {
        match self {
            Mode::Zhong => "中",
            Mode::Ying => "英",
            Mode::Kana => "あ",
            Mode::Hangul => "한",
            Mode::Alpha => "A",
            Mode::En => "EN",
        }
    }

    /// From the keyboard layout's language id and the IME's open status and
    /// native (not alphanumeric) conversion mode.
    pub fn from(lang: u16, open: bool, native: bool) -> Mode {
        let typing_native = open && native;
        // The primary language is the low 10 bits of the language id.
        match lang & 0x3FF {
            0x04 if typing_native => Mode::Zhong,
            0x04 => Mode::Ying,
            0x11 if typing_native => Mode::Kana,
            0x12 if typing_native => Mode::Hangul,
            0x09 => Mode::En,
            _ => Mode::Alpha,
        }
    }
}

/// Turns samples into "the user switched" events.
#[derive(Default)]
pub struct Tracker {
    last: Option<(isize, Mode)>,
}

impl Tracker {
    /// A sample of the foreground window `fg` in mode `m`: Some when the mode
    /// changed in the same window (the user switched). The first sample and
    /// moving to another window are silent.
    pub fn sample(&mut self, fg: isize, m: Mode) -> Option<Mode> {
        let prev = self.last.replace((fg, m));
        match prev {
            Some((w, old)) if w == fg && old != m => Some(m),
            _ => None,
        }
    }
}

/// Ask the foreground window's IME window (`cmd` is an `IMC_GET*`);
/// None if it does not answer quickly.
fn ime_query(ime: HWND, cmd: usize) -> Option<usize> {
    let mut out = 0usize;
    let ok = unsafe {
        SendMessageTimeoutW(ime, WM_IME_CONTROL, WPARAM(cmd), LPARAM(0), SMTO_ABORTIFHUNG, 50, Some(&mut out))
    };
    (ok.0 != 0).then_some(out)
}

/// The foreground window and its input mode, if it can be read.
pub fn current() -> Option<(isize, Mode)> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return None;
        }
        let lang = (GetKeyboardLayout(GetWindowThreadProcessId(fg, None)).0 as usize & 0xFFFF) as u16;
        let ime = ImmGetDefaultIMEWnd(fg);
        let (open, conv) = if ime.0.is_null() {
            (0, 0)
        } else {
            (ime_query(ime, IMC_GETOPENSTATUS)?, ime_query(ime, IMC_GETCONVERSIONMODE)?)
        };
        Some((fg.0 as isize, Mode::from(lang, open != 0, conv & IME_CMODE_NATIVE != 0)))
    }
}

/// Start sampling for the island window `hwnd`; sampling runs only while
/// the returned flag is set (the 「輸入法提示」 switch).
pub fn spawn(hwnd: HWND, on: bool) -> Arc<AtomicBool> {
    let enabled = Arc::new(AtomicBool::new(on));
    let flag = enabled.clone();
    let raw = hwnd.0 as usize;
    let _ = std::thread::Builder::new().name("islet-ime".into()).spawn(move || {
        let hwnd = HWND(raw as *mut _);
        let mut tracker = Tracker::default();
        loop {
            std::thread::sleep(Duration::from_millis(SAMPLE_MS));
            if !flag.load(Ordering::Relaxed) {
                // Turned back on later: its first sample is silent again.
                tracker = Tracker::default();
                continue;
            }
            let Some((fg, m)) = current() else { continue };
            if let Some(m) = tracker.sample(fg, m) {
                let i = MODES.iter().position(|&x| x == m).unwrap_or(0);
                unsafe {
                    let _ = PostMessageW(hwnd, WM_APP_IME, WPARAM(i), LPARAM(0));
                }
            }
        }
    });
    enabled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_from_language_and_ime_state() {
        assert_eq!(Mode::from(0x0404, true, true), Mode::Zhong); // zh-TW 注音
        assert_eq!(Mode::from(0x0404, true, false), Mode::Ying);
        assert_eq!(Mode::from(0x0404, false, true), Mode::Ying, "IME closed types English");
        assert_eq!(Mode::from(0x0804, true, true), Mode::Zhong); // zh-CN
        assert_eq!(Mode::from(0x0411, true, true), Mode::Kana);
        assert_eq!(Mode::from(0x0411, true, false), Mode::Alpha);
        assert_eq!(Mode::from(0x0412, true, true), Mode::Hangul);
        assert_eq!(Mode::from(0x0409, false, false), Mode::En); // en-US
        assert_eq!(Mode::from(0x0809, false, false), Mode::En); // en-GB
        assert_eq!(Mode::from(0x0407, false, false), Mode::Alpha); // de-DE
        let texts: Vec<_> = MODES.iter().map(|m| m.text()).collect();
        assert_eq!(texts, ["中", "英", "あ", "한", "A", "EN"]);
    }

    #[test]
    fn only_a_switch_in_the_same_window_counts() {
        let mut t = Tracker::default();
        assert_eq!(t.sample(1, Mode::Zhong), None, "first sample");
        assert_eq!(t.sample(1, Mode::Zhong), None);
        assert_eq!(t.sample(1, Mode::Ying), Some(Mode::Ying));
        assert_eq!(t.sample(2, Mode::En), None, "another window");
        assert_eq!(t.sample(2, Mode::Zhong), Some(Mode::Zhong));
        assert_eq!(t.sample(1, Mode::Zhong), None);
    }
}
