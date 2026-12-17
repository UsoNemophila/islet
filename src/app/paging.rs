//! Expanded pages on the App: which module the open pill shows, the wheel,
//! the page indicator (hover opens it into icon chips, clicks pick a page)
//! and the slide when the page changes.

use super::App;
use crate::layout::{IslandState, WINDOW_W};
use crate::modules;
use crate::pages::{self, page_order};

/// How far (DIP) new page content slides in from.
const SLIDE: f32 = 28.0;

/// Debug builds only: `ISLET_DEBUG_PAGE=<module id>` pins the Expanded page
/// and `ISLET_DEBUG_DOTS=open` keeps the indicator open, for screenshots
/// without mouse input.
fn debug_page() -> Option<&'static str> {
    static V: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    V.get_or_init(|| if cfg!(debug_assertions) { std::env::var("ISLET_DEBUG_PAGE").ok() } else { None }).as_deref()
}

fn debug_dots_open() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| cfg!(debug_assertions) && std::env::var("ISLET_DEBUG_DOTS").is_ok_and(|v| v == "open"))
}

impl App {
    /// Pages as the indicator shows them (module indices): urgent ones,
    /// then as arranged in the settings, the gear last.
    pub(super) fn page_list(&self) -> Vec<usize> {
        let ids: Vec<&str> = self.modules.iter().map(|m| m.id()).collect();
        page_order(&ids, &self.prios(), &self.page_order)
    }

    fn prios(&self) -> Vec<Option<u8>> {
        self.modules.iter().map(|m| m.priority()).collect()
    }

    /// The module that owns the pill in `state`: in Expanded the chosen
    /// page while it still has one, else the usual priority pick.
    pub(super) fn owner(&self, state: IslandState) -> Option<usize> {
        if state == IslandState::Panel {
            return self.modules.iter().position(|m| m.id() == "settings");
        }
        if state == IslandState::Expanded {
            if let Some(p) = self.page.filter(|&p| self.modules[p].priority().is_some()) {
                return Some(p);
            }
        }
        // The input method hint is drawn by the clock, over resting lyrics too.
        if state == IslandState::Compact && self.ime_hint_shown() {
            if let Some(c) = self.modules.iter().position(|m| m.id() == "clock") {
                return Some(c);
            }
        }
        if state == IslandState::Expanded {
            // Ties go to the first page as arranged.
            return pages::default_page(&self.page_list(), &self.prios());
        }
        modules::active(&self.modules, state)
    }

    /// Position of the shown page in `list`.
    fn page_pos(&self, list: &[usize]) -> usize {
        self.owner(IslandState::Expanded).and_then(|o| list.iter().position(|&i| i == o)).unwrap_or(0)
    }

    /// Per frame: aim the indicator springs. The chosen page is kept when
    /// the pill closes, so it opens again on the page last shown.
    pub(super) fn update_pages(&mut self) {
        if self.state != IslandState::Expanded {
            self.wheel_acc = 0;
            self.dots_open.target = 0.0;
            return;
        }
        if let Some(id) = debug_page() {
            self.page = self.modules.iter().position(|m| m.id() == id);
        }
        let list = self.page_list();
        let pos = self.page_pos(&list) as f32;
        if self.content_state != IslandState::Expanded {
            // Just opened: no sweep from wherever the capsule was.
            self.page_pos.value = pos;
            self.page_pos.velocity = 0.0;
        }
        self.page_pos.target = pos;
        let near = self.mouse.is_some_and(|(x, y)| {
            let z = pages::zone(list.len(), WINDOW_W / 2.0);
            x >= z.left && x < z.right && y >= z.top && y < z.bottom
        });
        let near = near || debug_dots_open();
        self.dots_open.target = if near && list.len() > 1 { 1.0 } else { 0.0 };
    }

    /// Show page `pos` of the list; `dir` is where it comes from (+1 right).
    fn go_to(&mut self, pos: usize) {
        let list = self.page_list();
        let Some(&module) = list.get(pos) else { return };
        let cur = self.page_pos(&list);
        if pos == cur {
            return;
        }
        // The input box belongs to its page.
        if self.typing() {
            crate::todo_input::cancel();
        }
        self.slide_from = if pos > cur { SLIDE } else { -SLIDE };
        self.page = Some(module);
        self.frame();
    }

    /// `WM_MOUSEWHEEL` / `WM_MOUSEHWHEEL` while open. Wheel down or right
    /// goes to the next page.
    /// Ignored while an alarm rings: the alarm page stays.
    /// On the main settings panel (the gear page grown big) the wheel
    /// leaves it for the neighbouring page.
    pub(super) fn on_wheel(&mut self, delta: i32, horizontal: bool) {
        let on_panel = self.state == IslandState::Panel;
        if !(self.state == IslandState::Expanded || on_panel) || self.alarm_ringing() {
            return;
        }
        // Over rows that do not fit, the wheel scrolls them instead.
        if on_panel && !horizontal && self.panel_wheel(delta) {
            return;
        }
        let toward_next = if horizontal { delta } else { -delta };
        let steps = pages::wheel_steps(&mut self.wheel_acc, toward_next);
        if steps != 0 {
            let list = self.page_list();
            let cur = self.page_pos(&list);
            let pos = pages::step(cur, list.len(), steps);
            if on_panel && (pos == cur || !self.leave_panel_by_wheel()) {
                return;
            }
            self.go_to(pos);
        }
    }

    /// `steps` pages on (back if negative), as the wheel turns them; not
    /// while an alarm rings.
    pub(super) fn step_page(&mut self, steps: i32) {
        if self.state != IslandState::Expanded || self.alarm_ringing() {
            return;
        }
        let list = self.page_list();
        let pos = pages::step(self.page_pos(&list), list.len(), steps);
        self.go_to(pos);
    }

    /// A click on an indicator chip (window DIPs); true if it picked a page.
    pub(super) fn click_indicator(&mut self, x: f32, y: f32) -> bool {
        let list = self.page_list();
        if list.len() < 2 || self.dots_open.value < 0.5 {
            return false;
        }
        let items = pages::indicator(list.len(), self.page_pos.value, self.dots_open.value, WINDOW_W / 2.0);
        match pages::hit(&items, x, y) {
            Some(pos) => {
                self.go_to(pos);
                true
            }
            None => false,
        }
    }
}
