//! Install / uninstall, the pure part: command-line switches, where things
//! go, the uninstall registry values and the `.ico` encoding. The Win32 side
//! (copying, shortcut, registry) is in `installer.rs`.

use std::path::{Path, PathBuf};

/// What this run of islet.exe should do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cli {
    Run,
    Install,
    Uninstall,
    /// `--notify`: hand a Claude Code hook event (stdin) to the island.
    Notify,
}

impl Cli {
    /// From the arguments after the program name; anything unknown runs.
    pub fn parse<I: IntoIterator<Item = S>, S: AsRef<str>>(args: I) -> Cli {
        match args.into_iter().next().as_ref().map(|s| s.as_ref().to_ascii_lowercase()) {
            Some(a) if a == "--install" => Cli::Install,
            Some(a) if a == "--uninstall" => Cli::Uninstall,
            Some(a) if a == "--notify" => Cli::Notify,
            _ => Cli::Run,
        }
    }
}

pub const EXE: &str = "islet.exe";
pub const ICO: &str = "islet.ico";
pub const SHORTCUT: &str = "islet.lnk";
/// Under HKEY_CURRENT_USER.
pub const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\islet";

/// `%LOCALAPPDATA%\Programs\islet`: per user, no admin rights needed.
pub fn install_dir(local_app_data: &Path) -> PathBuf {
    local_app_data.join("Programs").join("islet")
}

/// The Start menu folder (`%APPDATA%\Microsoft\Windows\Start Menu\Programs`).
pub fn start_menu_dir(app_data: &Path) -> PathBuf {
    app_data.join(r"Microsoft\Windows\Start Menu\Programs")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegValue {
    Str(String),
    Dword(u32),
}

/// The values of the "Installed apps" entry.
pub fn uninstall_values(dir: &Path, version: &str, exe_bytes: u64) -> Vec<(&'static str, RegValue)> {
    let exe = dir.join(EXE);
    vec![
        ("DisplayName", RegValue::Str("islet".into())),
        ("DisplayVersion", RegValue::Str(version.into())),
        ("DisplayIcon", RegValue::Str(dir.join(ICO).display().to_string())),
        ("InstallLocation", RegValue::Str(dir.display().to_string())),
        ("UninstallString", RegValue::Str(format!("\"{}\" --uninstall", exe.display()))),
        ("NoModify", RegValue::Dword(1)),
        ("NoRepair", RegValue::Dword(1)),
        // In KB, rounded up.
        ("EstimatedSize", RegValue::Dword(exe_bytes.div_ceil(1024).min(u32::MAX.into()) as u32)),
    ]
}

/// The command a hidden `cmd` runs to delete the install folder once the
/// uninstalling islet.exe (which lives in it) has exited.
pub fn remove_dir_command(dir: &Path) -> String {
    format!("ping -n 3 127.0.0.1 >nul & rmdir /s /q \"{}\"", dir.display())
}

/// A 32-bit `.ico` holding each `(size, pixels)` image. Pixels are
/// premultiplied `0xAARRGGBB`, row by row from the top (what the tray icon
/// uses); an icon file wants them straight and bottom-up.
pub fn ico_bytes(images: &[(u32, Vec<u32>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let bodies: Vec<Vec<u8>> = images.iter().map(|(s, px)| bmp_body(*s, px)).collect();
    let mut offset = 6 + 16 * images.len() as u32;
    for ((size, _), body) in images.iter().zip(&bodies) {
        let dim = if *size >= 256 { 0 } else { *size as u8 };
        out.extend_from_slice(&[dim, dim, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += body.len() as u32;
    }
    for body in bodies {
        out.extend_from_slice(&body);
    }
    out
}

/// BITMAPINFOHEADER (height doubled for the mask), the colour rows
/// bottom-up, then an all-zero AND mask (alpha decides transparency).
fn bmp_body(size: u32, px: &[u32]) -> Vec<u8> {
    let s = size as usize;
    let mask_row = (s.div_ceil(32)) * 4;
    let mut b = Vec::with_capacity(40 + s * s * 4 + mask_row * s);
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&(size as i32).to_le_bytes());
    b.extend_from_slice(&(2 * size as i32).to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&32u16.to_le_bytes());
    b.extend_from_slice(&[0; 24]); // BI_RGB, image size, resolution, colours
    for y in (0..s).rev() {
        for &p in &px[y * s..(y + 1) * s] {
            b.extend_from_slice(&unpremultiply(p).to_le_bytes());
        }
    }
    b.resize(b.len() + mask_row * s, 0);
    b
}

fn unpremultiply(p: u32) -> u32 {
    let a = p >> 24;
    if a == 0 {
        return 0;
    }
    let ch = |shift: u32| (((p >> shift) & 0xFF) * 255 + a / 2) / a;
    a << 24 | ch(16).min(255) << 16 | ch(8).min(255) << 8 | ch(0).min(255)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_switches() {
        assert_eq!(Cli::parse(Vec::<String>::new()), Cli::Run);
        assert_eq!(Cli::parse(["--install"]), Cli::Install);
        assert_eq!(Cli::parse(["--UNINSTALL"]), Cli::Uninstall);
        assert_eq!(Cli::parse(["whatever"]), Cli::Run);
    }

    #[test]
    fn notify_switch() {
        assert_eq!(Cli::parse(["--notify"]), Cli::Notify);
        assert_eq!(Cli::parse(["--NOTIFY"]), Cli::Notify);
    }

    #[test]
    fn paths() {
        let d = install_dir(Path::new(r"C:\Users\U\AppData\Local"));
        assert_eq!(d, Path::new(r"C:\Users\U\AppData\Local\Programs\islet"));
        assert_eq!(
            start_menu_dir(Path::new(r"C:\Users\U\AppData\Roaming")),
            Path::new(r"C:\Users\U\AppData\Roaming\Microsoft\Windows\Start Menu\Programs")
        );
        assert_eq!(
            remove_dir_command(&d),
            r#"ping -n 3 127.0.0.1 >nul & rmdir /s /q "C:\Users\U\AppData\Local\Programs\islet""#
        );
    }

    #[test]
    fn uninstall_entry() {
        let v = uninstall_values(Path::new(r"C:\P\islet"), "0.1.0", 2049);
        let get = |k: &str| v.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone()).unwrap();
        assert_eq!(get("DisplayName"), RegValue::Str("islet".into()));
        assert_eq!(get("DisplayIcon"), RegValue::Str(r"C:\P\islet\islet.ico".into()));
        assert_eq!(get("UninstallString"), RegValue::Str(r#""C:\P\islet\islet.exe" --uninstall"#.into()));
        assert_eq!(get("EstimatedSize"), RegValue::Dword(3));
    }

    #[test]
    fn ico_layout() {
        // 2×2: top row opaque red, half-covered white; bottom row clear.
        let px = vec![0xFFFF0000, 0x80808080, 0, 0];
        let ico = ico_bytes(&[(2, px), (256, vec![0; 256 * 256])]);
        assert_eq!(&ico[..6], &[0, 0, 1, 0, 2, 0]);
        // First entry: 2×2, 32 bpp, body after the 6 + 2×16 byte directory.
        assert_eq!(&ico[6..8], &[2, 2]);
        assert_eq!(u16::from_le_bytes([ico[12], ico[13]]), 32);
        let len = u32::from_le_bytes(ico[14..18].try_into().unwrap()) as usize;
        let off = u32::from_le_bytes(ico[18..22].try_into().unwrap()) as usize;
        assert_eq!(off, 38);
        assert_eq!(len, 40 + 2 * 2 * 4 + 4 * 2);
        // 256 is written as 0 in the directory.
        assert_eq!(&ico[22..24], &[0, 0]);
        let body = &ico[off..off + len];
        assert_eq!(i32::from_le_bytes(body[8..12].try_into().unwrap()), 4); // doubled height
        // Bottom-up: the first stored row is the clear one, then red, then
        // the half-covered pixel un-premultiplied to white.
        let pix = |i: usize| u32::from_le_bytes(body[40 + 4 * i..44 + 4 * i].try_into().unwrap());
        assert_eq!((pix(0), pix(1)), (0, 0));
        assert_eq!((pix(2), pix(3)), (0xFFFF0000, 0x80FFFFFF));
        assert_eq!(ico.len(), 38 + len + 40 + 256 * 256 * 4 + 32 * 256);
    }
}
