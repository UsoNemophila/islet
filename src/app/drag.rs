//! Dragging inside the open pill (the media progress bar): button down
//! starts it, moves follow it, button up finishes it. The mouse is captured
//! meanwhile, so the drag keeps going past the pill's edge, and the pill
//! stays open until it ends.

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};

use super::{lparam_xy, App};
use crate::layout::IslandState;
use crate::modules::Point;

impl App {
    fn point(&self, lp: LPARAM) -> Point {
        let (x, y) = lparam_xy(lp);
        self.client_point(x, y)
    }

    /// `WM_LBUTTONDOWN`: let the page start a drag.
    pub(super) fn on_press(&mut self, lp: LPARAM) {
        if self.state != IslandState::Expanded || self.drag.is_some() {
            return;
        }
        let Some(i) = self.owner(IslandState::Expanded) else { return };
        let p = self.point(lp);
        if self.modules[i].on_press(p) {
            self.drag = Some(i);
            unsafe {
                SetCapture(self.hwnd);
            }
            self.frame();
        }
    }

    /// `WM_MOUSEMOVE` while dragging; true if it was taken.
    pub(super) fn on_drag_move(&mut self, lp: LPARAM) -> bool {
        let Some(i) = self.drag else { return false };
        let p = self.point(lp);
        self.modules[i].on_drag(p);
        self.frame();
        true
    }

    /// `WM_LBUTTONUP` while dragging: finish it (instead of a click).
    /// True if it was taken.
    pub(super) fn on_drag_release(&mut self, lp: LPARAM) -> bool {
        let Some(i) = self.drag.take() else { return false };
        let p = self.point(lp);
        self.modules[i].on_release(p);
        unsafe {
            let _ = ReleaseCapture();
        }
        // Carry on as if hovered open, with the mouse where it let go.
        let inside = self.contains(p.x, p.y);
        self.hover.release_open(inside, self.now_ms());
        self.frame();
        true
    }

    /// Drop a drag without finishing it (capture taken away, the pill
    /// closed or another page took over).
    pub(super) fn cancel_drag(&mut self) {
        let Some(i) = self.drag.take() else { return };
        self.modules[i].cancel_drag();
        unsafe {
            let _ = ReleaseCapture();
        }
        let mouse = self.mouse;
        let inside = mouse.is_some_and(|(x, y)| self.contains(x, y));
        self.hover.release_open(inside, self.now_ms());
    }

    /// `WM_CAPTURECHANGED`: someone else took the mouse mid-drag.
    pub(super) fn on_capture_changed(&mut self, new_owner: HWND) {
        if self.drag.is_some() && new_owner != self.hwnd {
            self.cancel_drag();
            self.frame();
        }
    }

    /// Called each frame: a drag only lasts while its page is open.
    pub(super) fn check_drag(&mut self) {
        if let Some(i) = self.drag {
            if self.state != IslandState::Expanded || self.owner(IslandState::Expanded) != Some(i) {
                self.cancel_drag();
            }
        }
    }
}
