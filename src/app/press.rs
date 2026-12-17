//! Press feedback: while the mouse button is down, the button under it
//! shrinks a little (`DrawCtx::pressable`) and springs back on release.

use super::App;
use crate::layout::IslandState;
use crate::modules::Point;

impl App {
    /// `WM_LBUTTONDOWN` on an open pill or panel: start pressing in.
    pub(super) fn start_press(&mut self, p: Point) {
        if !matches!(self.state, IslandState::Expanded | IslandState::Panel) {
            return;
        }
        self.press = Some(p);
        self.press_k.target = 1.0;
        self.frame();
    }

    /// `WM_LBUTTONUP` (or capture lost): spring back out.
    pub(super) fn end_press(&mut self) {
        if self.press.is_some() {
            self.press_k.target = 0.0;
            self.frame();
        }
    }
}
