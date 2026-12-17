//! Whether the pill covers something you click: a browser tab, a search
//! box (e.g. Spotify's), a button. A worker thread asks the accessibility
//! interface (MSAA, which browsers and Chromium apps such as Spotify answer
//! in full) what lies under the pill; empty title bars and panes don't
//! count. The time then steps aside as the thin line.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// Posted with `wparam` 1 (covering something) or 0 when that changes.
pub const WM_APP_COVERED: u32 = WM_APP + 5;
const PROBE_EVERY: Duration = Duration::from_millis(400);

/// UIA control types you click: button, check box, combo box, edit,
/// hyperlink, list item, menu item, radio button, tab item, split button.
pub fn interactive_control(control_type: i32) -> bool {
    matches!(control_type, 50000 | 50002 | 50003 | 50004 | 50005 | 50007 | 50011 | 50013 | 50019 | 50031)
}

/// MSAA roles you click: menu item, link, list item, page tab, editable
/// text, push button, check/radio button, combo box, drop-down and menu
/// buttons, split button.
pub fn interactive(role: i32) -> bool {
    matches!(role, 0x0C | 0x1E | 0x22 | 0x25 | 0x2A | 0x2B | 0x2C | 0x2D | 0x2E | 0x38 | 0x39 | 0x3E)
}

/// One object under a probe point, as MSAA describes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Node {
    pub role: i32,
    /// It has a name (a label you could read).
    pub named: bool,
    /// Its default action is "click".
    pub click: bool,
}

/// MSAA grouping: what Chromium calls a plain `<div>`.
const ROLE_GROUPING: i32 = 0x14;

/// Something you click: a clickable role, or a named `<div>` that takes
/// clicks, which is how web apps such as Obsidian build their tabs (the
/// empty strip around them takes clicks too, but has no name).
pub fn clickable(n: Node) -> bool {
    interactive(n.role) || (n.role == ROLE_GROUPING && n.named && n.click)
}

/// Points to ask about: across the pill at mid-height, inset from the
/// rounded ends.
pub fn probe_points(pill: Px) -> Vec<(i32, i32)> {
    let y = (pill.t + pill.b) / 2;
    let inset = ((pill.r - pill.l) / 10).max(6);
    let (l, r) = (pill.l + inset, pill.r - inset);
    (0..5).map(|i| (l + (r - l) * i / 4, y)).collect()
}

/// UI side: what to probe (`None` = don't, e.g. while the mouse is on the
/// pill or nothing could be covered).
#[derive(Clone, Default)]
pub struct Request(Arc<Mutex<Option<Px>>>);

impl Request {
    pub fn set(&self, pill: Option<Px>) {
        if let Ok(mut g) = self.0.lock() {
            *g = pill;
        }
    }

    fn get(&self) -> Option<Px> {
        self.0.lock().ok().and_then(|g| *g)
    }
}

/// Start the probe thread for the island window `hwnd`.
pub fn spawn(hwnd: HWND) -> Request {
    let req = Request::default();
    let r = req.clone();
    let raw = hwnd.0 as usize;
    let _ = std::thread::Builder::new()
        .name("islet-covered".into())
        .spawn(move || run(HWND(raw as *mut _), r));
    req
}

fn run(hwnd: HWND, req: Request) {
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::UI::Accessibility::{CUIAutomation8, IUIAutomation};
    let uia: Option<IUIAutomation> = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()
    };
    let mut last = false;
    loop {
        std::thread::sleep(PROBE_EVERY);
        let covered = match req.get() {
            Some(pill) if any_blocks(&top_level_windows(), pill) => probe(uia.as_ref(), hwnd, pill),
            Some(_) => false,
            None => last, // not asked right now: keep the last answer
        };
        if covered != last {
            last = covered;
            let ok = unsafe { PostMessageW(hwnd, WM_APP_COVERED, WPARAM(covered as usize), LPARAM(0)) };
            if ok.is_err() {
                return; // window gone
            }
        }
    }
}

/// Ask what is under the pill: MSAA first (it reaches web content in
/// browsers and Chromium apps), then UI Automation (apps that only speak
/// UIA; asking also wakes up Chromium's accessibility, which apps such as
/// VS Code and Spotify keep off until a client shows up). The island is
/// made click-through for the moment of the probe so the answer is about
/// the window beneath.
fn probe(uia: Option<&windows::Win32::UI::Accessibility::IUIAutomation>, hwnd: HWND, pill: Px) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowLongW, SetWindowLongW, GWL_EXSTYLE, WS_EX_TRANSPARENT};
    unsafe {
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
        SetWindowLongW(hwnd, GWL_EXSTYLE, ex | WS_EX_TRANSPARENT.0 as i32);
        let hit = probe_points(pill)
            .into_iter()
            .any(|(x, y)| {
                nodes_at(x, y).into_iter().take(3).any(clickable)
                    || uia.is_some_and(|u| controls_at(u, x, y).into_iter().any(interactive_control))
            });
        SetWindowLongW(hwnd, GWL_EXSTYLE, ex);
        hit
    }
}

/// UIA control types at screen point (x, y): the element and its two
/// nearest ancestors.
fn controls_at(uia: &windows::Win32::UI::Accessibility::IUIAutomation, x: i32, y: i32) -> Vec<i32> {
    let mut out = Vec::new();
    unsafe {
        let Ok(mut el) = uia.ElementFromPoint(POINT { x, y }) else { return out };
        let walker = uia.RawViewWalker().ok();
        for _ in 0..3 {
            if let Ok(ct) = el.CurrentControlType() {
                out.push(ct.0);
            }
            match walker.as_ref().and_then(|w| w.GetParentElement(&el).ok()) {
                Some(p) => el = p,
                None => break,
            }
        }
    }
    out
}

/// MSAA objects at screen point (x, y): the deepest object first, then its
/// ancestors. Empty when nothing answers.
fn nodes_at(x: i32, y: i32) -> Vec<Node> {
    use windows::core::{IUnknown, Interface, VARIANT};
    use windows::Win32::UI::Accessibility::{AccessibleObjectFromWindow, IAccessible};
    use windows::Win32::UI::WindowsAndMessaging::{WindowFromPoint, OBJID_CLIENT};
    const VT_I4: u16 = 3;
    const VT_DISPATCH: u16 = 9;
    let role = |a: &IAccessible, child: i32| unsafe {
        let c = VARIANT::from(child);
        let role = a.get_accRole(&c).ok().and_then(|v| i32::try_from(&v).ok())?;
        let named = a.get_accName(&c).is_ok_and(|n| !n.is_empty());
        let click = a.get_accDefaultAction(&c).is_ok_and(|d| d == "click");
        Some(Node { role, named, click })
    };
    let mut roles = Vec::new();
    unsafe {
        let win = WindowFromPoint(POINT { x, y });
        if win.0.is_null() {
            return roles;
        }
        let mut raw = std::ptr::null_mut();
        if AccessibleObjectFromWindow(win, OBJID_CLIENT.0 as u32, &IAccessible::IID, &mut raw).is_err() || raw.is_null() {
            return roles;
        }
        let mut acc = IAccessible::from_raw(raw);
        // Drill down: hit-test returns a child object (go on), a simple
        // child id (stop there), or itself / nothing.
        for _ in 0..32 {
            let Ok(v) = acc.accHitTest(x, y) else { break };
            let r = &v.as_raw().Anonymous.Anonymous;
            match r.vt {
                VT_DISPATCH => {
                    let p = r.Anonymous.pdispVal;
                    match IUnknown::from_raw_borrowed(&p).and_then(|u| u.cast::<IAccessible>().ok()) {
                        Some(next) if next != acc => acc = next,
                        _ => break,
                    }
                }
                VT_I4 if r.Anonymous.lVal != 0 => {
                    roles.extend(role(&acc, r.Anonymous.lVal));
                    break;
                }
                _ => break,
            }
        }
        roles.extend(role(&acc, 0));
        if let Some(parent) = acc.accParent().ok().and_then(|d| d.cast::<IAccessible>().ok()) {
            roles.extend(role(&parent, 0));
        }
    }
    roles
}

/// A screen rectangle in physical pixels (right/bottom exclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Px {
    pub l: i32,
    pub t: i32,
    pub r: i32,
    pub b: i32,
}

/// What matters about one top-level window.
#[derive(Debug, Clone, Copy)]
pub struct Win {
    /// Visible bounds (DWM extended frame, else the window rect).
    pub rect: Px,
    pub visible: bool,
    pub minimized: bool,
    /// Hidden by DWM (e.g. a window on another virtual desktop).
    pub cloaked: bool,
    /// Tool windows and overlays (other islands, widgets) don't count.
    pub tool: bool,
    /// Click-through layered overlays.
    pub transparent: bool,
    /// Desktop and taskbar.
    pub shell: bool,
}

impl Default for Win {
    fn default() -> Self {
        Win {
            rect: Px::default(),
            visible: true,
            minimized: false,
            cloaked: false,
            tool: false,
            transparent: false,
            shell: false,
        }
    }
}

/// Whether `w` is an ordinary, shown window whose area overlaps `pill`.
pub fn blocks(w: &Win, pill: Px) -> bool {
    let shown = w.visible && !w.minimized && !w.cloaked && !w.tool && !w.transparent && !w.shell;
    let r = w.rect;
    shown && r.l < pill.r && r.r > pill.l && r.t < pill.b && r.b > pill.t
}

pub fn any_blocks(wins: &[Win], pill: Px) -> bool {
    wins.iter().any(|w| blocks(w, pill))
}


fn top_level_windows() -> Vec<Win> {
    use windows::Win32::Foundation::{BOOL, RECT};
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, IsIconic,
        IsWindowVisible, GWL_EXSTYLE, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    };

    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: `lp` is the `Vec<Win>` passed to EnumWindows below, alive for the call.
        unsafe {
            let out = &mut *(lp.0 as *mut Vec<Win>);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == GetCurrentProcessId() || !IsWindowVisible(hwnd).as_bool() {
                return BOOL(1);
            }
            let mut rc = RECT::default();
            let frame = DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut rc as *mut RECT as *mut _,
                std::mem::size_of::<RECT>() as u32,
            );
            if frame.is_err() && GetWindowRect(hwnd, &mut rc).is_err() {
                return BOOL(1);
            }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4);
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let mut buf = [0u16; 64];
            let n = GetClassNameW(hwnd, &mut buf).max(0) as usize;
            let class = String::from_utf16_lossy(&buf[..n]);
            out.push(Win {
                rect: Px { l: rc.left, t: rc.top, r: rc.right, b: rc.bottom },
                visible: true,
                minimized: IsIconic(hwnd).as_bool(),
                cloaked: cloaked != 0,
                tool: ex & WS_EX_TOOLWINDOW.0 != 0,
                transparent: ex & WS_EX_TRANSPARENT.0 != 0 && ex & WS_EX_LAYERED.0 != 0,
                shell: matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"),
            });
            BOOL(1)
        }
    }

    let mut out: Vec<Win> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut out as *mut Vec<Win> as isize));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PILL: Px = Px { l: 860, t: 0, r: 1060, b: 32 };

    fn win(l: i32, t: i32, r: i32, b: i32) -> Win {
        Win { rect: Px { l, t, r, b }, ..Win::default() }
    }

    #[test]
    fn a_window_reaching_under_the_pill_blocks() {
        // Maximized browser (frame slightly off-screen).
        assert!(blocks(&win(-8, -8, 1928, 1088), PILL));
        // A window dragged up so its tab strip touches the pill.
        assert!(blocks(&win(900, 10, 1500, 700), PILL));
    }

    #[test]
    fn windows_clear_of_the_pill_do_not_block() {
        assert!(!blocks(&win(100, 100, 900, 800), PILL), "below the pill");
        assert!(!blocks(&win(0, 0, 860, 600), PILL), "left of it, edges touching");
        assert!(!blocks(&win(900, 32, 1500, 700), PILL), "starts right below it");
    }

    #[test]
    fn hidden_or_special_windows_never_block() {
        let full = win(-8, -8, 1928, 1088);
        for w in [
            Win { visible: false, ..full },
            Win { minimized: true, ..full },
            Win { cloaked: true, ..full },
            Win { tool: true, ..full },
            Win { transparent: true, ..full },
            Win { shell: true, ..full },
        ] {
            assert!(!blocks(&w, PILL), "{w:?}");
        }
    }

    #[test]
    fn uia_controls_you_click_count_too() {
        for ct in [50019, 50004, 50003, 50000, 50031, 50005, 50007, 50011] {
            assert!(interactive_control(ct), "{ct}");
        }
        for ct in [50033, 50026, 50021, 50018, 50030, 50020, 50032, 50037] {
            assert!(!interactive_control(ct), "{ct}");
        }
    }

    #[test]
    fn only_controls_you_click_count_as_covered() {
        // MSAA roles: page tab, push button, combo box, editable text, link,
        // list item, menu item, check/radio, split and drop-down buttons.
        for role in [0x25, 0x2B, 0x2E, 0x2A, 0x1E, 0x22, 0x0C, 0x2C, 0x2D, 0x3E, 0x38, 0x39] {
            assert!(interactive(role), "{role:#x}");
        }
        // Title bar, window, client, pane, grouping, document, static text,
        // toolbar, tab list.
        for role in [0x01, 0x09, 0x0A, 0x10, 0x14, 0x0F, 0x29, 0x16, 0x3C] {
            assert!(!interactive(role), "{role:#x}");
        }
    }

    #[test]
    fn named_clickable_groupings_count_like_obsidian_tabs() {
        let n = |role: i32, named: bool, click: bool| Node { role, named, click };
        // Obsidian's tab: a grouping named "New tab" whose action is click.
        assert!(clickable(n(0x14, true, true)));
        // Its empty tab bar: unnamed groupings, though they take clicks too.
        assert!(!clickable(n(0x14, false, true)));
        // A named grouping you don't click, and a named clickable title.
        assert!(!clickable(n(0x14, true, false)));
        assert!(!clickable(n(0x01, true, true)));
        // The usual roles count whatever their name or action.
        assert!(clickable(n(0x25, false, false)));
    }

    #[test]
    fn probe_points_span_the_pill_inside_its_edges() {
        let pts = probe_points(PILL);
        assert!(pts.len() >= 5);
        for &(x, y) in &pts {
            assert!(x > PILL.l && x < PILL.r && y > PILL.t && y < PILL.b, "({x},{y})");
        }
        let xs: Vec<i32> = pts.iter().map(|p| p.0).collect();
        assert!(xs.contains(&((PILL.l + PILL.r) / 2)), "centre");
        assert!(xs.iter().min().unwrap() - PILL.l < 40 && PILL.r - xs.iter().max().unwrap() < 40, "near both ends");
    }

    #[test]
    fn any_window_is_enough() {
        let list = [Win { shell: true, ..win(0, 0, 1920, 1080) }, win(100, 100, 400, 400)];
        assert!(!any_blocks(&list, PILL));
        let list = [win(100, 100, 400, 400), win(0, 0, 1920, 1040)];
        assert!(any_blocks(&list, PILL));
    }
}
