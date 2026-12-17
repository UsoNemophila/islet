//! Fullscreen detection: decides whether the pill should hide.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub l: i32,
    pub t: i32,
    pub r: i32,
    pub b: i32,
}

/// quns: QUERY_USER_NOTIFICATION_STATE value (2 busy, 3 D3D fullscreen, 4 presentation mode).
/// `fg_is_framed_maximized`: the foreground window is maximized and has a
/// caption or sizing frame. Such a window covers the monitor when the
/// taskbar auto-hides, but it is an ordinary window, not fullscreen.
pub fn should_hide(
    quns: i32,
    fg: Option<Rect>,
    fg_is_shell: bool,
    fg_is_framed_maximized: bool,
    monitor: Rect,
) -> bool {
    if matches!(quns, 2..=4) {
        return true;
    }
    match fg {
        Some(f) if !fg_is_shell && !fg_is_framed_maximized => {
            f.l <= monitor.l && f.t <= monitor.t && f.r >= monitor.r && f.b >= monitor.b
        }
        _ => false,
    }
}

/// Win32 wrapper: true when the pill should be hidden right now.
pub fn query() -> bool {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
    };
    use windows::Win32::UI::Shell::SHQueryUserNotificationState;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetDesktopWindow, GetForegroundWindow, GetShellWindow, GetWindowLongW,
        GetWindowRect, IsZoomed, GWL_STYLE, WS_CAPTION, WS_THICKFRAME,
    };

    // On failure, fall back to "not hiding" for the notification state (rect check only).
    let quns = unsafe { SHQueryUserNotificationState() }.map(|s| s.0).unwrap_or(0);
    if matches!(quns, 2..=4) {
        return true;
    }

    unsafe {
        let hwnd: HWND = GetForegroundWindow();
        if hwnd.0.is_null() {
            return false;
        }
        let mut wr = RECT::default();
        if GetWindowRect(hwnd, &mut wr).is_err() {
            return false;
        }
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
            return false;
        }
        // The island lives on the primary monitor only (MONITORINFOF_PRIMARY = 1).
        if mi.dwFlags & 1 == 0 {
            return false;
        }
        let mut buf = [0u16; 64];
        let n = GetClassNameW(hwnd, &mut buf).max(0) as usize;
        let class = String::from_utf16_lossy(&buf[..n]);
        let is_shell = hwnd == GetShellWindow()
            || hwnd == GetDesktopWindow()
            || class == "WorkerW"
            || class == "Progman";
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        let framed = style & WS_CAPTION.0 == WS_CAPTION.0 || style & WS_THICKFRAME.0 != 0;
        let framed_maximized = IsZoomed(hwnd).as_bool() && framed;
        let fg = Rect { l: wr.left, t: wr.top, r: wr.right, b: wr.bottom };
        let m = Rect {
            l: mi.rcMonitor.left,
            t: mi.rcMonitor.top,
            r: mi.rcMonitor.right,
            b: mi.rcMonitor.bottom,
        };
        should_hide(0, Some(fg), is_shell, framed_maximized, m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: Rect = Rect { l: 0, t: 0, r: 1920, b: 1080 };

    #[test]
    fn busy_hides() {
        assert!(should_hide(2, None, false, false, M));
        assert!(should_hide(3, None, false, false, M));
        assert!(should_hide(4, None, false, false, M));
    }

    #[test]
    fn normal_shows() {
        assert!(!should_hide(5, None, false, false, M));
        assert!(!should_hide(5, Some(Rect { l: 100, t: 100, r: 500, b: 500 }), false, false, M));
    }

    #[test]
    fn fg_covering_hides() {
        assert!(should_hide(5, Some(M), false, false, M));
    }

    #[test]
    fn fg_partial_shows() {
        let fg = Rect { l: 0, t: 0, r: 1920, b: 1040 };
        assert!(!should_hide(5, Some(fg), false, false, M));
    }

    #[test]
    fn shell_covering_shows() {
        assert!(!should_hide(5, Some(M), true, false, M));
    }

    #[test]
    fn framed_maximized_window_shows() {
        // A maximized, captioned window with an auto-hide taskbar covers
        // the whole monitor, but it is not fullscreen.
        assert!(!should_hide(5, Some(M), false, true, M));
        let fg = Rect { l: -8, t: -8, r: 1928, b: 1088 };
        assert!(!should_hide(5, Some(fg), false, true, M));
        // The notification state still wins (e.g. a D3D game).
        assert!(should_hide(3, Some(M), false, true, M));
    }

    #[test]
    fn fg_larger_than_monitor_hides() {
        let fg = Rect { l: -8, t: -8, r: 1928, b: 1088 };
        assert!(should_hide(5, Some(fg), false, false, M));
    }
}
