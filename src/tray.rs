//! Notification-area icon, its right-click menu and the LRCLIB consent dialog.
//!
//! Nothing here touches the app state: callers release any borrow, then
//! show the (modal) menu or dialog.

use windows::core::{w, Result, HSTRING, PCWSTR};

use crate::i18n::t;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NIM_SETVERSION, NOTIFYICONDATAW, NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    MessageBoxW, PostMessageW, RegisterWindowMessageW, SetForegroundWindow, TrackPopupMenu,
    HICON, ICONINFO, IDOK, MB_ICONINFORMATION, MB_OKCANCEL, MB_SETFOREGROUND,
    MF_SEPARATOR, MF_STRING, SW_SHOWNORMAL, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CONTEXTMENU, WM_NULL, WM_RBUTTONUP,
};


/// Callback message the shell sends for icon events.
/// (WM_APP + 1..3 are relayout, media and lyrics; 5 occlusion, 6 todo, 7 hardware, 8 settings, 9 input method.)
pub const WM_APP_TRAY: u32 = WM_APP + 4;
const ICON_ID: u32 = 1;
const ICON_PX: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayCmd {
    OpenLyricsDir = 3,
    Quit = 4,
    /// 1, 2, 5 and 6 were switches; they live in the settings window now.
    OpenSettings = 7,
}

impl TrayCmd {
    fn from_id(id: u32) -> Option<TrayCmd> {
        [TrayCmd::OpenSettings, TrayCmd::OpenLyricsDir, TrayCmd::Quit]
            .into_iter()
            .find(|c| *c as u32 == id)
    }
}

/// The shell's "taskbar (re)created" broadcast; the icon must be re-added on it.
pub fn taskbar_created_msg() -> u32 {
    thread_local!(static MSG: u32 = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
    MSG.with(|m| *m)
}

/// The tray callback asks for the context menu (right click or menu key).
/// Returns the screen anchor (NOTIFYICON_VERSION_4: carried in wParam).
pub fn menu_request(wp: WPARAM, lp: LPARAM) -> Option<(i32, i32)> {
    let ev = (lp.0 & 0xFFFF) as u32;
    (ev == WM_CONTEXTMENU || ev == WM_RBUTTONUP)
        .then(|| ((wp.0 & 0xFFFF) as i16 as i32, ((wp.0 >> 16) & 0xFFFF) as i16 as i32))
}

/// 32×32 premultiplied BGRA: an anti-aliased pill in the island's dark
/// `#0B0B0F`, fully opaque, with a ~2 px light rim (`#FFFFFF` at 70%) so it
/// reads on both light and dark taskbars. Transparent outside.
fn pill_pixels() -> Vec<u32> {
    pill_pixels_at(ICON_PX)
}

/// The same pill on a `size`×`size` canvas (the installed app icon). The
/// shape scales with the canvas; the rim grows more slowly so it stays a rim.
pub fn pill_pixels_at(size: usize) -> Vec<u32> {
    const RIM_ALPHA: f32 = 0.7;
    const FILL: [f32; 3] = [0x0B as f32, 0x0B as f32, 0x0F as f32]; // r, g, b
    let k = size as f32 / ICON_PX as f32;
    let c = size as f32 / 2.0;
    let half = (14.0 * k, 6.0 * k);
    let radius = 6.0 * k;
    let rim_w = 2.0 * k.sqrt();
    let mut px = vec![0u32; size * size];
    for y in 0..size {
        for x in 0..size {
            let qx = (x as f32 + 0.5 - c).abs() - (half.0 - radius);
            let qy = (y as f32 + 0.5 - c).abs() - (half.1 - radius);
            // Signed distance to the pill edge (negative inside).
            let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
            let cover = (0.5 - d).clamp(0.0, 1.0);
            // 1 within RIM px of the edge, fading to 0 over one pixel inside.
            let rim = (d + rim_w + 0.5).clamp(0.0, 1.0) * RIM_ALPHA;
            let [r, g, b] = FILL.map(|c| ((c + (255.0 - c) * rim) * cover).round() as u32);
            let a = (cover * 255.0).round() as u32;
            px[y * size + x] = a << 24 | r << 16 | g << 8 | b;
        }
    }
    px
}

fn create_icon() -> Result<HICON> {
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: ICON_PX as i32,
                biHeight: -(ICON_PX as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let color: HBITMAP = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let px = pill_pixels();
        std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u32, px.len());
        // All-zero AND mask: the colour bitmap's alpha decides transparency.
        let mask_bits = [0u8; ICON_PX * ICON_PX / 8];
        let mask = CreateBitmap(ICON_PX as i32, ICON_PX as i32, 1, 1, Some(mask_bits.as_ptr() as _));
        let info = ICONINFO { fIcon: true.into(), hbmMask: mask, hbmColor: color, ..Default::default() };
        let icon = CreateIconIndirect(&info);
        let _ = DeleteObject(color);
        let _ = DeleteObject(mask);
        icon
    }
}

/// The notification-area icon. Dropping it removes the icon.
pub struct Tray {
    hwnd: HWND,
    icon: HICON,
}

impl Tray {
    pub fn new(hwnd: HWND) -> Result<Tray> {
        let tray = Tray { hwnd, icon: create_icon()? };
        // Explorer may not be up yet (e.g. at logon); TaskbarCreated re-adds it.
        let added = tray.add();
        if cfg!(debug_assertions) {
            eprintln!("islet: tray icon added = {added}");
        }
        Ok(tray)
    }

    fn data(&self) -> NOTIFYICONDATAW {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: ICON_ID,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: self.icon,
            ..Default::default()
        };
        for (d, s) in nid.szTip.iter_mut().zip("islet".encode_utf16()) {
            *d = s;
        }
        nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        nid
    }

    /// Add the icon (also after Explorer restarts); true on success.
    pub fn add(&self) -> bool {
        let nid = self.data();
        unsafe {
            let ok = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
            ok && Shell_NotifyIconW(NIM_SETVERSION, &nid).as_bool()
        }
    }

    pub fn remove(&self) {
        let nid = self.data();
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
    }

    /// Show the context menu at `at` (screen px; cursor if `None`) and wait
    /// for a choice. Modal: the caller must not hold the app borrow.
    pub fn show_menu(&self, hwnd: HWND, at: Option<(i32, i32)>) -> Option<TrayCmd> {
        let items: [(TrayCmd, HSTRING); 2] = [
            (TrayCmd::OpenSettings, t("設定…", "Settings…").into()),
            (TrayCmd::OpenLyricsDir, t("開啟歌詞資料夾", "Open lyrics folder").into()),
        ];
        let quit: HSTRING = t("結束", "Quit").into();
        unsafe {
            let menu = CreatePopupMenu().ok()?;
            for (cmd, text) in &items {
                let _ = AppendMenuW(menu, MF_STRING, *cmd as usize, text);
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, TrayCmd::Quit as usize, &quit);

            let (x, y) = at.unwrap_or_else(|| {
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                (p.x, p.y)
            });
            // Documented tray quirk: without foreground the menu won't dismiss
            // on an outside click; the WM_NULL makes the next click behave.
            let _ = SetForegroundWindow(hwnd);
            let id = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
                x,
                y,
                0,
                hwnd,
                None,
            );
            let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);
            TrayCmd::from_id(id.0 as u32)
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
        unsafe {
            let _ = DestroyIcon(self.icon);
        }
    }
}

/// Ask before enabling LRCLIB lookups; true when the user agrees (OK).
/// Modal: the caller must not hold the app borrow.
pub fn confirm_online(hwnd: HWND) -> bool {
    let text: HSTRING = t(
        "開啟線上歌詞後，當本機找不到歌詞時，islet 會把目前正在播放的媒體（包括瀏覽器中的影片）的「歌名、歌手、專輯、長度」傳送到 lrclib.net 查詢歌詞。不會傳送其他任何資料。按「確定」即表示同意。要開啟嗎？",
        "With online lyrics on, when no lyrics are found on this PC, islet sends the title, artist, album and length of the media now playing (including videos in a browser) to lrclib.net to look them up. Nothing else is sent. Choosing OK means you agree. Turn it on?",
    )
    .into();
    unsafe {
        MessageBoxW(hwnd, &text, w!("islet"), MB_OKCANCEL | MB_ICONINFORMATION | MB_SETFOREGROUND)
            == IDOK
    }
}

/// Ask before enabling the Claude usage lookup; true when the user agrees (OK).
/// Modal: the caller must not hold the app borrow.
pub fn confirm_claude_online(hwnd: HWND) -> bool {
    let text: HSTRING = t(
        "開啟後，Claude 用量分頁或圈圈開著時，islet 每 5 分鐘會讀取 Claude Code 存在 %USERPROFILE%\\.claude\\.credentials.json 的登入 token，用它向 api.anthropic.com 查詢你的方案用量（5 小時、每週已用 %，與本週各產品用量）。token 只用在這個請求，不會保存、記錄或傳到別處；過期時 islet 不會自己換新，等 Claude Code 更新。這個查詢介面沒有公開文件，日後可能失效。按「確定」即表示同意。要開啟嗎？",
        "With this on, while the Claude page or ring is on, islet reads the sign-in token Claude Code keeps in %USERPROFILE%\\.claude\\.credentials.json every 5 minutes and uses it to ask api.anthropic.com for your plan usage (5-hour and weekly % used, and this week's usage by product). The token is used only for that request and is never saved, logged or sent anywhere else; when it expires islet does not renew it but waits for Claude Code to. The endpoint is undocumented and may stop working. Choosing OK means you agree. Turn it on?",
    )
    .into();
    unsafe {
        MessageBoxW(hwnd, &text, w!("islet"), MB_OKCANCEL | MB_ICONINFORMATION | MB_SETFOREGROUND)
            == IDOK
    }
}

/// Open `%USERPROFILE%\Music\Lyrics` in Explorer, creating it first if
/// missing (the only place islet creates it).
pub fn open_lyrics_dir(hwnd: HWND) {
    let Some(dir) = crate::lyrics::lyrics_dir() else { return };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        ShellExecuteW(hwnd, w!("open"), PCWSTR(path.as_ptr()), None, None, SW_SHOWNORMAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha(px: &[u32], x: usize, y: usize) -> u32 {
        px[y * ICON_PX + x] >> 24
    }

    #[test]
    fn app_icon_scales_the_tray_pill() {
        assert_eq!(pill_pixels_at(ICON_PX), pill_pixels());
        let big = pill_pixels_at(256);
        let a = |x: usize, y: usize| big[y * 256 + x] >> 24;
        assert_eq!(big.len(), 256 * 256);
        assert_eq!(big[128 * 256 + 128], 0xFF0B_0B0F);
        assert_eq!((a(0, 0), a(128, 24), a(16, 80)), (0, 0, 0));
        assert_eq!(a(24, 128), 255);
    }

    #[test]
    fn icon_pill_centre_opaque_corners_clear() {
        let px = pill_pixels();
        assert_eq!(px.len(), ICON_PX * ICON_PX);
        assert_eq!(alpha(&px, 16, 16), 255);
        assert_eq!(alpha(&px, 3, 16), 255);
        assert_eq!(alpha(&px, 0, 0), 0);
        assert_eq!(alpha(&px, 16, 3), 0);
        assert_eq!(alpha(&px, 16, 28), 0);
        // Rounded ends: the pill's bounding-box corner is outside the shape.
        assert_eq!(alpha(&px, 2, 10), 0);
    }

    /// (r, g, b) of a premultiplied BGRA pixel.
    fn rgb(p: u32) -> [u32; 3] {
        [(p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF]
    }

    #[test]
    fn icon_is_dark_opaque_pill_with_light_rim() {
        let px = pill_pixels();
        // Inside: the island's own dark fill, fully opaque.
        assert_eq!(px[16 * ICON_PX + 16], 0xFF0B_0B0F);
        assert_eq!(px[16 * ICON_PX + 8], 0xFF0B_0B0F);
        // Edge (top row of the pill, and the rounded end): a light rim.
        for (x, y) in [(16, 10), (16, 21), (3, 16), (28, 16)] {
            let p = px[y * ICON_PX + x];
            assert_eq!(p >> 24, 255, "rim at ({x},{y}) is opaque");
            assert!(rgb(p).iter().all(|&c| c >= 0xA0), "rim at ({x},{y}) is light: {p:08X}");
        }
    }

    #[test]
    fn icon_is_premultiplied_and_symmetric() {
        let px = pill_pixels();
        for y in 0..ICON_PX {
            for x in 0..ICON_PX {
                let p = px[y * ICON_PX + x];
                let a = p >> 24;
                let [r, g, b] = rgb(p);
                assert!(r <= a && g <= a && b <= a, "({x},{y}) {p:08X}");
                assert!(r == g && g + 4 >= b, "neutral colours only: {p:08X}");
                assert_eq!(p, px[y * ICON_PX + (ICON_PX - 1 - x)]);
                assert_eq!(p, px[(ICON_PX - 1 - y) * ICON_PX + x]);
            }
        }
        // Anti-aliased edge: some partial coverage exists.
        assert!(px.iter().any(|p| (1..255).contains(&(p >> 24))));
    }

    #[test]
    fn menu_ids_roundtrip() {
        for c in [TrayCmd::OpenSettings, TrayCmd::OpenLyricsDir, TrayCmd::Quit] {
            assert_eq!(TrayCmd::from_id(c as u32), Some(c));
        }
        assert_eq!(TrayCmd::from_id(7), Some(TrayCmd::OpenSettings));
        assert_eq!(TrayCmd::from_id(0), None);
        assert_eq!(TrayCmd::from_id(1), None, "the old switches moved to the settings window");
    }
}
