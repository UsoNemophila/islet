//! The Windows taskbar's auto-hide setting (the same one as in Windows
//! Settings), read and changed through the shell's appbar messages.

use windows::Win32::UI::Shell::{SHAppBarMessage, ABM_GETSTATE, ABM_SETSTATE, APPBARDATA};
use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
use windows::core::w;
use windows::Win32::Foundation::LPARAM;

/// `ABS_AUTOHIDE` in the state the shell reports.
const AUTOHIDE: u32 = 0x1;

/// The taskbar state `state` with auto-hide turned `on`, other bits kept.
pub fn with_autohide(state: u32, on: bool) -> u32 {
    if on { state | AUTOHIDE } else { state & !AUTOHIDE }
}

fn data() -> APPBARDATA {
    APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }.unwrap_or_default(),
        ..Default::default()
    }
}

fn state() -> u32 {
    let mut d = data();
    unsafe { SHAppBarMessage(ABM_GETSTATE, &mut d) as u32 }
}

/// Whether the taskbar auto-hides now.
pub fn autohide() -> bool {
    state() & AUTOHIDE != 0
}

/// Turn auto-hide on or off (Windows keeps it, as if set in Settings).
pub fn set_autohide(on: bool) {
    let mut d = data();
    d.lParam = LPARAM(with_autohide(state(), on) as isize);
    unsafe {
        SHAppBarMessage(ABM_SETSTATE, &mut d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autohide_bit_changes_alone() {
        assert_eq!(with_autohide(0x0, true), 0x1);
        assert_eq!(with_autohide(0x1, false), 0x0);
        // Always-on-top (0x2) is kept either way.
        assert_eq!(with_autohide(0x2, true), 0x3);
        assert_eq!(with_autohide(0x3, false), 0x2);
        assert_eq!(with_autohide(0x1, true), 0x1);
    }
}
