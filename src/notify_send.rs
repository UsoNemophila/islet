//! `islet.exe --notify`: run by a Claude Code hook. Reads the event from
//! stdin, looks up the conversation title, and hands the note to the
//! running island with `WM_COPYDATA`, with the window that hosts the
//! session (for the card's jump). Quiet in every case: no dialog, no
//! output, exit code 0, so a missing or busy island never holds Claude up.

use std::io::Read;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_COPYDATA};

use crate::notify::{from_hook, COPYDATA_NOTE};

/// Longest wait for the island to take the note, ms.
const SEND_TIMEOUT_MS: u32 = 1000;

pub fn run() {
    let mut input = Vec::new();
    if std::io::stdin().read_to_end(&mut input).is_err() {
        return;
    }
    let json = String::from_utf8_lossy(&input);
    let Some(mut note) = from_hook(&json, |p| std::fs::read_to_string(p).ok()) else { return };
    (note.host, note.app) = crate::jump_win::host_of_self();
    let Ok(bytes) = serde_json::to_vec(&note) else { return };
    let Ok(hwnd) = (unsafe { FindWindowW(w!("islet.island"), PCWSTR::null()) }) else { return };
    let cds = COPYDATASTRUCT { dwData: COPYDATA_NOTE, cbData: bytes.len() as u32, lpData: bytes.as_ptr() as *mut _ };
    unsafe {
        let _ = SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&cds as *const COPYDATASTRUCT as isize),
            SMTO_ABORTIFHUNG,
            SEND_TIMEOUT_MS,
            None,
        );
    }
}
