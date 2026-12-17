//! `islet.exe --install` / `--uninstall`: copy islet to
//! `%LOCALAPPDATA%\Programs\islet`, add a Start menu shortcut (so Windows
//! search finds it), an "Installed apps" entry and start-with-Windows.
//! Per user, no admin rights. The pure parts are in `install.rs`.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::core::{w, Interface, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, LPARAM, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Registry::{
    RegDeleteTreeW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, REG_SZ,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, MessageBoxW, PostMessageW, IDYES, MB_ICONERROR, MB_ICONINFORMATION,
    MB_ICONQUESTION, MB_OK, MB_SETFOREGROUND, MB_YESNO, MESSAGEBOX_STYLE, WM_CLOSE,
};

use crate::install::{self, RegValue, EXE, ICO, SHORTCUT, UNINSTALL_KEY};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

fn message(text: &str, style: MESSAGEBOX_STYLE) -> i32 {
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("islet"), style | MB_SETFOREGROUND).0 }
}

fn fail(what: &str, e: impl std::fmt::Display) {
    message(&format!("{what}失敗：{e}"), MB_OK | MB_ICONERROR);
}

/// Close a running islet (its island window) and wait for it to go.
fn close_running() {
    let find = || unsafe { FindWindowW(w!("islet.island"), PCWSTR::null()) }.ok();
    let Some(hwnd) = find() else { return };
    unsafe {
        let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    let start = Instant::now();
    while find().is_some() && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(100));
    }
    // The exe stays locked a moment after its window is gone.
    std::thread::sleep(Duration::from_millis(300));
}

fn copy_with_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match std::fs::copy(from, to) {
            Ok(_) => return Ok(()),
            Err(_) if tries < 20 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(250));
            }
            Err(e) => return Err(e),
        }
    }
}

fn write_icon(path: &Path) -> std::io::Result<()> {
    let images: Vec<(u32, Vec<u32>)> =
        [16, 24, 32, 48, 64, 256].into_iter().map(|s| (s as u32, crate::tray::pill_pixels_at(s))).collect();
    std::fs::write(path, install::ico_bytes(&images))
}

fn create_shortcut(lnk: &Path, exe: &Path, icon: &Path, dir: &Path) -> Result<()> {
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let r = (|| -> Result<()> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(exe.as_os_str()))?;
            link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
            link.SetIconLocation(&HSTRING::from(icon.as_os_str()), 0)?;
            link.SetDescription(w!("螢幕頂端的動態島膠囊"))?;
            link.cast::<IPersistFile>()?.Save(&HSTRING::from(lnk.as_os_str()), true)
        })();
        if init.is_ok() {
            CoUninitialize();
        }
        r
    }
}

fn write_uninstall_entry(dir: &Path, exe_bytes: u64) -> Result<()> {
    let key = HSTRING::from(UNINSTALL_KEY);
    for (name, value) in install::uninstall_values(dir, env!("CARGO_PKG_VERSION"), exe_bytes) {
        let name = HSTRING::from(name);
        let err = match value {
            RegValue::Str(s) => {
                let data: Vec<u16> = s.encode_utf16().chain([0]).collect();
                unsafe {
                    RegSetKeyValueW(HKEY_CURRENT_USER, &key, &name, REG_SZ.0, Some(data.as_ptr().cast()), (data.len() * 2) as u32)
                }
            }
            RegValue::Dword(d) => unsafe {
                RegSetKeyValueW(HKEY_CURRENT_USER, &key, &name, REG_DWORD.0, Some((&d as *const u32).cast()), 4)
            },
        };
        err.ok()?;
    }
    Ok(())
}

pub fn install() {
    let (Some(local), Some(roaming)) = (env_dir("LOCALAPPDATA"), env_dir("APPDATA")) else {
        fail("安裝", "找不到使用者資料夾");
        return;
    };
    let dir = install::install_dir(&local);
    let exe = dir.join(EXE);
    let icon = dir.join(ICO);
    let me = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => return fail("安裝", e),
    };
    close_running();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return fail("建立安裝資料夾", e);
    }
    // Re-running the installed copy just repairs the rest.
    let same = std::fs::canonicalize(&me).ok() == std::fs::canonicalize(&exe).ok();
    if !same {
        if let Err(e) = copy_with_retry(&me, &exe) {
            return fail("複製 islet.exe", e);
        }
    }
    if let Err(e) = write_icon(&icon) {
        return fail("寫入圖示", e);
    }
    let lnk = install::start_menu_dir(&roaming).join(SHORTCUT);
    if let Err(e) = create_shortcut(&lnk, &exe, &icon, &dir) {
        return fail("建立開始功能表捷徑", e);
    }
    let size = std::fs::metadata(&exe).map(|m| m.len()).unwrap_or(0);
    if let Err(e) = write_uninstall_entry(&dir, size) {
        return fail("登記到已安裝的應用程式", e);
    }
    if let Err(e) = crate::autostart::set_exe(&exe) {
        return fail("設定開機時啟動", e);
    }
    if let Err(e) = std::process::Command::new(&exe).current_dir(&dir).spawn() {
        return fail("啟動 islet", e);
    }
    message(
        &format!(
            "islet 已安裝到\n{}\n\n・開始功能表／Windows 搜尋可以找到「islet」\n・已設定開機時啟動（設定視窗可關掉）\n・在「設定 → 應用程式 → 已安裝的應用程式」可以解除安裝",
            dir.display()
        ),
        MB_OK | MB_ICONINFORMATION,
    );
}

pub fn uninstall() {
    let (Some(local), Some(roaming)) = (env_dir("LOCALAPPDATA"), env_dir("APPDATA")) else {
        fail("解除安裝", "找不到使用者資料夾");
        return;
    };
    if message("要解除安裝 islet 嗎？", MB_YESNO | MB_ICONQUESTION) != IDYES.0 {
        return;
    }
    close_running();
    let dir = install::install_dir(&local);
    let _ = crate::autostart::clear();
    let _ = std::fs::remove_file(install::start_menu_dir(&roaming).join(SHORTCUT));
    match unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(UNINSTALL_KEY)) } {
        e if e == ERROR_FILE_NOT_FOUND => {}
        e => {
            if let Err(e) = e.ok() {
                fail("移除已安裝的應用程式登記", e);
            }
        }
    }
    let data = roaming.join("islet");
    message(
        &format!("islet 已解除安裝。\n\n設定與待辦清單保留在\n{}\n不需要的話可以自己刪掉。", data.display()),
        MB_OK | MB_ICONINFORMATION,
    );
    // islet.exe may be this very process: started only now (the message box
    // kept it running), a hidden cmd deletes the folder once it has exited.
    let _ = std::process::Command::new("cmd")
        .arg("/c")
        .raw_arg(install::remove_dir_command(&dir))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}
