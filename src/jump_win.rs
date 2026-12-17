//! Bring the playing app to the front (see `jump`): its window, restored if
//! minimized; in a browser, the tab whose name has the song's title first;
//! Spotify closed to the tray is opened again. Tab names are only compared
//! here, never kept or logged. Also a Claude note's host: the window of the
//! process that runs the session (`notify::host_of`), found when the note is
//! sent and brought to the front when its card is clicked.

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, BOOL, ERROR_SUCCESS, FILETIME, HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation, IUIAutomationLegacyIAccessiblePattern, IUIAutomationSelectionItemPattern,
    TreeScope_Descendants, UIA_ControlTypePropertyId, UIA_LegacyIAccessiblePatternId, UIA_SelectionItemPatternId,
    UIA_TabItemControlTypeId,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindow, GetWindowLongW, GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, SetForegroundWindow, ShowWindow, GWL_EXSTYLE, GW_OWNER, SW_RESTORE, SW_SHOWNORMAL,
    WS_EX_TOOLWINDOW,
};

use crate::jump::{exe_for, is_browser, relaunch_uri, tab_matches};
use crate::notify::{ancestors, host_and_app, Proc};

/// Jump to the app behind `app_id`, on a worker thread; returns at once.
pub fn spawn(app_id: String, title: String) {
    std::thread::spawn(move || run(&app_id, &title));
}

fn run(app_id: &str, title: &str) {
    let Some(exe) = exe_for(app_id) else { return };
    let wins = windows_of(&exe);
    let Some(&first) = wins.first() else {
        if let Some(uri) = relaunch_uri(&exe) {
            unsafe {
                ShellExecuteW(None, w!("open"), &HSTRING::from(uri), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
            }
        }
        return;
    };
    let target = if is_browser(&exe) { select_tab(&wins, title).unwrap_or(first) } else { first };
    bring_up(target);
}

fn bring_up(target: HWND) {
    unsafe {
        if IsIconic(target).as_bool() {
            let _ = ShowWindow(target, SW_RESTORE);
        }
        let _ = SetForegroundWindow(target);
    }
}

/// Jump to a note's session, on a worker thread: the host's window; if it
/// has none any more, the packaged app opened as from the Start menu
/// (which brings a window closed to the tray back); else nothing.
pub fn spawn_host(host: u32, app: String) {
    std::thread::spawn(move || {
        if let Some(&w) = main_windows().iter().find(|w| host != 0 && pid_of(**w) == host) {
            bring_up(w);
        } else if !app.is_empty() {
            let target = HSTRING::from(format!(r"shell:AppsFolder\{app}"));
            unsafe {
                ShellExecuteW(None, w!("open"), &target, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
            }
        }
    });
}

/// (host, app) of this process (`islet.exe --notify`, run by a hook): see
/// `notify::host_and_app`.
pub fn host_of_self() -> (u32, String) {
    host_of_pid(unsafe { GetCurrentProcessId() })
}

fn host_of_pid(me: u32) -> (u32, String) {
    let parents = parents();
    let windowed: Vec<u32> = main_windows().into_iter().map(pid_of).collect();
    let parent = |p: u32| {
        let q = *parents.iter().find(|e| e.0 == p).map(|(_, q)| q)?;
        // A parent that exited may have had its id reused by a younger process.
        match (created(q), created(p)) {
            (Some(a), Some(b)) if a <= b => Some(q),
            _ => None,
        }
    };
    let chain: Vec<Proc> = ancestors(me, parent)
        .into_iter()
        .map(|pid| Proc {
            pid,
            exe: exe_of_pid(pid).unwrap_or_default(),
            windowed: windowed.contains(&pid),
            app: aumid(pid),
        })
        .collect();
    host_and_app(&chain)
}

/// A packaged process's AUMID (`Package_hash!App`).
fn aumid(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 256];
        let mut n = buf.len() as u32;
        let err = GetApplicationUserModelId(h, &mut n, windows::core::PWSTR(buf.as_mut_ptr()));
        let _ = CloseHandle(h);
        if err != ERROR_SUCCESS {
            return None;
        }
        let id = String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1)]);
        (!id.is_empty()).then_some(id)
    }
}

/// Every process as (pid, parent pid).
fn parents() -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            out.push((e.th32ProcessID, e.th32ParentProcessID));
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

/// When the process started (FILETIME ticks).
fn created(pid: u32) -> Option<u64> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut c, mut x, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let ok = GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u);
        let _ = CloseHandle(h);
        ok.ok()?;
        Some((c.dwHighDateTime as u64) << 32 | c.dwLowDateTime as u64)
    }
}

fn pid_of(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

/// The app's main windows, topmost first.
fn windows_of(exe: &str) -> Vec<HWND> {
    main_windows().into_iter().filter(|&w| exe_of(w).as_deref() == Some(exe)).collect()
}

/// Every app's main windows, topmost first: visible (or minimized), not
/// cloaked, unowned, titled, not tool windows.
fn main_windows() -> Vec<HWND> {
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: `lp` is the Vec passed to EnumWindows below, alive for the call.
        unsafe {
            let out = &mut *(lp.0 as *mut Vec<HWND>);
            if !IsWindowVisible(hwnd).as_bool()
                || GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid())
                || GetWindowTextLengthW(hwnd) == 0
                || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0
            {
                return BOOL(1);
            }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4);
            if cloaked == 0 {
                out.push(hwnd);
            }
            BOOL(1)
        }
    }
    let mut out: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut out as *mut Vec<HWND> as isize));
    }
    out
}

/// The lowercase executable file name of the window's process.
fn exe_of(hwnd: HWND) -> Option<String> {
    exe_of_pid(pid_of(hwnd))
}

/// The lowercase executable file name of process `pid`.
fn exe_of_pid(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 520];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut n);
        let _ = CloseHandle(h);
        ok.ok()?;
        let path = String::from_utf16_lossy(&buf[..n as usize]);
        path.rsplit('\\').next().map(str::to_lowercase)
    }
}

/// Select the first tab, in any of `wins`, whose name has the title; the
/// window it is in.
fn select_tab(wins: &[HWND], title: &str) -> Option<HWND> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
        let is_tab = uia
            .CreatePropertyCondition(UIA_ControlTypePropertyId, &windows::core::VARIANT::from(UIA_TabItemControlTypeId.0))
            .ok()?;
        for &hwnd in wins {
            let Ok(root) = uia.ElementFromHandle(hwnd) else { continue };
            let Ok(tabs) = root.FindAll(TreeScope_Descendants, &is_tab) else { continue };
            for i in 0..tabs.Length().unwrap_or(0) {
                let Ok(tab) = tabs.GetElement(i) else { continue };
                let name = tab.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                if !tab_matches(&name, title) {
                    continue;
                }
                let selected = match tab.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
                    Ok(p) => p.Select().is_ok(),
                    Err(_) => tab
                        .GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId)
                        .and_then(|p| p.DoDefaultAction())
                        .is_ok(),
                };
                if selected {
                    return Some(hwnd);
                }
            }
        }
        None
    }
}

