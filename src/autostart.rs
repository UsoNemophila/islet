//! Start with Windows: the `islet` value under the current user's Run key.
//! The registry is the source of truth; nothing about it goes in config.json.

use std::path::Path;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const VALUE: PCWSTR = w!("islet");

/// The command line stored in the Run key: the exe path, quoted.
fn run_command(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

fn current_command() -> Option<String> {
    std::env::current_exe().ok().map(|p| run_command(&p))
}

/// The Run value, if any.
fn stored() -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut size = std::mem::size_of_val(&buf) as u32;
    let err = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size))
    };
    if err != ERROR_SUCCESS {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// On only when the Run value starts this very exe (a moved exe reads as off).
pub fn enabled() -> bool {
    stored().is_some_and(|s| Some(s) == current_command())
}

/// Write or remove the Run value (written: this very exe).
pub fn set(on: bool) -> windows::core::Result<()> {
    if on {
        let exe = std::env::current_exe().map_err(|_| windows::core::Error::from_win32())?;
        set_exe(&exe)
    } else {
        clear()
    }
}

/// Start `exe` with Windows (the installer points it at the installed copy).
pub fn set_exe(exe: &Path) -> windows::core::Result<()> {
    let data: Vec<u16> = HSTRING::from(run_command(exe).as_str()).as_wide().iter().copied().chain([0]).collect();
    unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE, REG_SZ.0, Some(data.as_ptr().cast()), (data.len() * 2) as u32)
    }
    .ok()
}

/// Remove the Run value. Removing a missing value is fine.
pub fn clear() -> windows::core::Result<()> {
    match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE) } {
        ERROR_FILE_NOT_FOUND => ERROR_SUCCESS,
        e => e,
    }
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_command_quotes_the_path() {
        let p = Path::new(r"C:\Users\Someone\Claude Code\islet\target\release\islet.exe");
        assert_eq!(run_command(p), r#""C:\Users\Someone\Claude Code\islet\target\release\islet.exe""#);
    }
}
