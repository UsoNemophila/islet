//! The text box for a new todo: a small rounded field (its own popup
//! window, since the island is click-through and can't take focus) laid
//! over the TodoList page's top row. Enter keeps the text (`take_text`),
//! Esc or clicking elsewhere cancels; either way it closes and posts
//! `WM_APP_TODO_DONE` to the island.

use std::cell::{Cell, RefCell};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::Graphics::Gdi::{CreateFontW, CreateSolidBrush, DeleteObject, SetBkColor, SetTextColor, HBRUSH, HDC, HGDIOBJ};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowTextLengthW, GetWindowTextW, PostMessageW,
    RegisterClassW, SendMessageW, SetForegroundWindow, ShowWindow, HMENU, MSG, SW_SHOW, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_ACTIVATE, WM_APP, WM_CHAR, WM_CTLCOLOREDIT, WM_DESTROY, WM_KEYDOWN, WM_SETFONT,
    WNDCLASSW, WS_CHILD, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

/// Posted to the island whenever the box closes (`take_text` has the
/// entered text if Enter was pressed with some).
pub const WM_APP_TODO_DONE: u32 = WM_APP + 6;

const BG: u32 = 0x262626; // COLORREF is 0x00BBGGRR: a field a shade above the island's black
const FG: u32 = 0xFFFFFF;
const EM_SETMARGINS: u32 = 0xD3;

thread_local! {
    static POPUP: Cell<Option<(isize, isize)>> = const { Cell::new(None) }; // (popup, edit)
    static OWNER: Cell<isize> = const { Cell::new(0) };
    static TEXT: RefCell<Option<String>> = const { RefCell::new(None) };
    static GDI: Cell<Option<(isize, isize)>> = const { Cell::new(None) }; // (brush, font)
}

/// Debug builds only: `ISLET_DEBUG_TODO_INPUT=open` opens the box at
/// start, without focus, for screenshots without mouse or keyboard input.
pub fn debug_open() -> bool {
    cfg!(debug_assertions) && std::env::var("ISLET_DEBUG_TODO_INPUT").is_ok_and(|v| v == "open")
}

/// The text entered last (taken once).
pub fn take_text() -> Option<String> {
    TEXT.with(|t| t.borrow_mut().take())
}

/// Close the box (if open) and tell the island.
fn close() {
    if let Some((popup, _)) = POPUP.get() {
        POPUP.set(None);
        unsafe {
            let _ = DestroyWindow(HWND(popup as *mut _));
            let _ = PostMessageW(HWND(OWNER.get() as *mut _), WM_APP_TODO_DONE, WPARAM(0), LPARAM(0));
        }
    }
}

/// Close without adding (the page went away under it).
pub fn cancel() {
    close();
}

/// Open the box over `(left, top, w, h)` on screen (px); `scale` is the
/// DPI scale. Returns whether it is open.
pub fn open(owner: HWND, (left, top, w, h): (i32, i32, i32, i32), scale: f32) -> bool {
    if POPUP.get().is_some() {
        return true;
    }
    OWNER.set(owner.0 as isize);
    unsafe {
        let Ok(hinst) = GetModuleHandleW(None) else { return false };
        let class = w!("islet.todo-input");
        let brush = GDI.get().map(|g| g.0).unwrap_or_else(|| CreateSolidBrush(COLORREF(BG)).0 as isize);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(popup_proc),
            hInstance: hinst.into(),
            lpszClassName: class,
            hbrBackground: HBRUSH(brush as *mut _),
            ..Default::default()
        };
        RegisterClassW(&wc); // fails harmlessly once registered
        let Ok(popup) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class,
            &windows::core::HSTRING::from(crate::i18n::t("新增待辦事項", "Add a to-do")),
            WS_POPUP,
            left,
            top,
            w,
            h,
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        ) else {
            return false;
        };
        // Small rounded corners (Windows 11; ignored elsewhere).
        let round: u32 = 3;
        let _ = DwmSetWindowAttribute(popup, DWMWINDOWATTRIBUTE(33), &round as *const u32 as *const _, 4);
        let pad = (8.0 * scale) as i32;
        let eh = (18.0 * scale) as i32;
        let Ok(edit) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            PCWSTR::null(),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(0x80), // ES_AUTOHSCROLL
            pad,
            (h - eh) / 2,
            w - 2 * pad,
            eh,
            popup,
            HMENU::default(),
            hinst,
            None,
        ) else {
            let _ = DestroyWindow(popup);
            return false;
        };
        let font = GDI.get().map(|g| g.1).unwrap_or_else(|| {
            CreateFontW(-(13.0 * scale) as i32, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, w!("Segoe UI")).0 as isize
        });
        GDI.set(Some((brush, font)));
        SendMessageW(edit, WM_SETFONT, WPARAM(font as usize), LPARAM(1));
        SendMessageW(edit, EM_SETMARGINS, WPARAM(3), LPARAM(0));
        POPUP.set(Some((popup.0 as isize, edit.0 as isize)));
        if debug_open() {
            // Screenshot aid: shown without taking the keyboard.
            let _ = ShowWindow(popup, SW_SHOWNOACTIVATE);
        } else {
            let _ = ShowWindow(popup, SW_SHOW);
            let _ = SetForegroundWindow(popup);
            let _ = SetFocus(edit);
        }
    }
    true
}

/// Called from the message loop before dispatch: Enter and Esc in the box.
/// Returns true when the message was handled here.
pub fn pre_translate(msg: &MSG) -> bool {
    let Some((_, edit)) = POPUP.get() else { return false };
    if msg.hwnd.0 as isize != edit {
        return false;
    }
    match (msg.message, msg.wParam.0 as u16) {
        (WM_KEYDOWN, k) if k == VK_RETURN.0 => {
            let text = unsafe {
                let hwnd = HWND(edit as *mut _);
                let n = GetWindowTextLengthW(hwnd).max(0) as usize;
                let mut buf = vec![0u16; n + 1];
                let got = GetWindowTextW(hwnd, &mut buf).max(0) as usize;
                String::from_utf16_lossy(&buf[..got])
            };
            if !text.trim().is_empty() {
                TEXT.with(|t| *t.borrow_mut() = Some(text));
            }
            close();
            true
        }
        (WM_KEYDOWN, k) if k == VK_ESCAPE.0 => {
            close();
            true
        }
        // No beep for the Enter / Esc characters.
        (WM_CHAR, 13 | 27) => true,
        _ => false,
    }
}

extern "system" fn popup_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_CTLCOLOREDIT => {
                let hdc = HDC(wp.0 as *mut _);
                SetTextColor(hdc, COLORREF(FG));
                SetBkColor(hdc, COLORREF(BG));
                LRESULT(GDI.get().map_or(0, |g| g.0))
            }
            // Clicked elsewhere: cancel.
            WM_ACTIVATE if wp.0 & 0xFFFF == 0 => {
                if POPUP.get().is_some_and(|(p, _)| p == hwnd.0 as isize) {
                    close();
                }
                LRESULT(0)
            }
            WM_DESTROY => LRESULT(0),
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// Free the cached brush and font (at exit).
pub fn cleanup() {
    close();
    if let Some((brush, font)) = GDI.take() {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(brush as *mut _));
            let _ = DeleteObject(HGDIOBJ(font as *mut _));
        }
    }
}
