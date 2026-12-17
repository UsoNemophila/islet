//! Settings panel geometry (window DIPs). One panel holds every setting:
//! a list on the left (一般 and 分頁順序, then the pages under 「分頁」) and
//! the selected section's rows on the right, scrolled when they do not fit.
//! The panel keeps one size whatever section is shown, so switching never
//! makes the island jump. Also the slider and page-order drag maths.

use crate::layout::{PANEL_H, PANEL_W, WINDOW_W};
use crate::render::{rect, Rect};
use crate::i18n::t;
use crate::settings_items::Item;

/// A section of the list on the left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    General,
    /// The pages' order on the island.
    Order,
    /// The global shortcuts, each recorded by a click.
    Hotkeys,
    Music,
    Alarm,
    Todo,
    Claude,
    Hardware,
}

/// The list, top to bottom: 一般, 分頁順序, 快捷鍵, then the pages: those always
/// shown first, then those with a 「顯示這個分頁」 switch.
pub const SECTIONS: [Scope; 8] = [
    Scope::General,
    Scope::Order,
    Scope::Hotkeys,
    Scope::Music,
    Scope::Alarm,
    Scope::Todo,
    Scope::Claude,
    Scope::Hardware,
];

/// Index in `SECTIONS` of the first page (under the 「分頁」 header).
const FIRST_PAGE: usize = 3;

/// What the right side holds, top to bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    /// 「目前螢幕：…」 above the scale.
    Monitor,
    Item(Item),
    /// The shortcuts in use elsewhere, or how to record one, under the switch.
    HotkeyNote,
    /// A shortcut's row: its name and its chip.
    Key(crate::hotkeys::Action),
    /// A small heading over the rows after it, which sit indented.
    Header(Group),
    /// Air before a row that heads its own group (「Claude 通知」).
    Gap,
}

/// The headings that group a section's rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Capsule,
    Time,
    System,
    Lyrics,
    Remind,
    Official,
    Keys,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Group::Capsule => t("膠囊", "Island"),
            Group::Time => t("時間", "Time"),
            Group::System => t("系統", "System"),
            Group::Lyrics => t("歌詞", "Lyrics"),
            Group::Remind => t("提醒", "Reminders"),
            Group::Official => t("官方用量", "Official usage"),
            Group::Keys => t("按鍵", "Keys"),
        }
    }
}

use Block::{Header as H, HotkeyNote, Item as It, Monitor};

pub fn content(scope: Scope) -> &'static [Block] {
    match scope {
        Scope::General => {
            &[
                It(Item::Language),
                Monitor,
                It(Item::Scale),
                H(Group::Capsule),
                It(Item::OpenDelay),
                It(Item::AlwaysMinimal),
                It(Item::Style),
                It(Item::ImeHint),
                H(Group::Time),
                It(Item::Clock12h),
                It(Item::DateFormat),
                It(Item::ClockCalendar),
                H(Group::System),
                It(Item::Autostart),
                It(Item::HideTaskbar),
            ]
        }
        Scope::Hotkeys => {
            use crate::hotkeys::Action::*;
            &[
                It(Item::Hotkeys),
                HotkeyNote,
                H(Group::Keys),
                Block::Key(Prev),
                Block::Key(PlayPause),
                Block::Key(Next),
                Block::Key(Lyrics),
                Block::Key(Settings),
                Block::Key(Dismiss),
                Block::Key(NewTodo),
                Block::Key(Peek),
                It(Item::ResetHotkeys),
            ]
        }
        Scope::Music => &[H(Group::Lyrics), It(Item::OnlineLyrics), It(Item::Traditional), It(Item::OpenLyricsDir)],
        Scope::Todo => &[It(Item::ShowTodo)],
        Scope::Claude => &[
            It(Item::ShowClaude),
            It(Item::ClaudeRing),
            H(Group::Official),
            It(Item::ClaudeOnline),
            // Its own heading: the kinds hang under it.
            Block::Gap,
            It(Item::ClaudeNotify),
            It(Item::NotifyDone),
            It(Item::NotifyPermission),
            It(Item::NotifyQuestion),
            It(Item::NotifyUpdate),
        ],
        Scope::Hardware => &[It(Item::ShowHardware)],
        // Its rows are the pages (`order_row`).
        Scope::Order => &[],
        Scope::Alarm => &[H(Group::Remind), It(Item::AlarmLead), It(Item::AlarmSound)],
    }
}

pub fn section_label(scope: Scope) -> &'static str {
    match scope {
        Scope::General => t("一般", "General"),
        Scope::Order => t("分頁順序", "Page order"),
        Scope::Hotkeys => t("快捷鍵", "Shortcuts"),
        Scope::Music => page_label("media"),
        Scope::Todo => page_label("todo"),
        Scope::Claude => page_label("claude"),
        Scope::Hardware => page_label("hardware"),
        Scope::Alarm => page_label("alarm"),
    }
}

/// The module id of a page section (its icon in the list).
pub fn page_id(scope: Scope) -> Option<&'static str> {
    Some(match scope {
        Scope::Music => "media",
        Scope::Alarm => "alarm",
        Scope::Todo => "todo",
        Scope::Claude => "claude",
        Scope::Hardware => "hardware",
        _ => return None,
    })
}

/// A page's name (module id) in the list and the page order.
pub fn page_label(id: &str) -> &'static str {
    match id {
        "media" => t("音樂", "Music"),
        "todo" => t("待辦", "To-do"),
        "claude" => "Claude",
        "hardware" => t("硬體", "Hardware"),
        "clock" => t("時鐘", "Clock"),
        "alarm" => t("鬧鐘", "Alarm"),
        _ => "",
    }
}

pub fn title() -> &'static str {
    t("設定", "Settings")
}

/// The header over the pages in the list.
pub fn pages_header() -> &'static str {
    t("分頁", "Pages")
}

/// The heading row (the section's name and ×), and where the rows start
/// below it, with some air between.
const HEAD_H: f32 = 46.0;
pub const TITLE_H: f32 = HEAD_H + 10.0;
pub const ROW_H: f32 = 36.0;
pub const PAD: f32 = 22.0;
const MONITOR_H: f32 = 20.0;

/// A heading: some air above it, then its label.
const HEADER_H: f32 = 30.0;
/// How far rows under a heading sit in. 「Claude 通知」 is a heading with a
/// switch: it sits out, and the kinds of notification sit in under it.
const GROUP_INDENT: f32 = 10.0;
const GAP_H: f32 = 10.0;

fn block_h(b: Block) -> f32 {
    match b {
        Block::Monitor | Block::HotkeyNote => MONITOR_H,
        Block::Item(_) | Block::Key(_) => ROW_H,
        Block::Header(_) => HEADER_H,
        Block::Gap => GAP_H,
    }
}

/// How far `b` sits in, `grouped` = after a heading.
fn indent(b: Block, grouped: bool) -> f32 {
    match b {
        Block::Header(_) | It(Item::ClaudeNotify) => 0.0,
        _ if !grouped => 0.0,
        _ => GROUP_INDENT,
    }
}
/// The list starts near the top (the title row is the heading's, right of it).
pub const LIST_TOP: f32 = 12.0;
/// Pages under 「分頁」: where the guide line runs (from the list's left)
/// and where their pills start.
const GUIDE_X: f32 = 16.0;
const PAGE_PILL_X: f32 = 22.0;
/// The list: inset from the panel's left edge, its width and row height.
const SIDE_INSET: f32 = 12.0;
const SIDE_W: f32 = 140.0;
pub const SIDE_ROW_H: f32 = 30.0;
/// The 「分頁」 header: space above it and its own height.
const SIDE_HEADER_GAP: f32 = 8.0;
const SIDE_HEADER_H: f32 = 22.0;
/// Room kept free under the lowest row (and the bottom of the scrolled view).
const BOTTOM: f32 = 14.0;
/// The up / down buttons of a page-order row, and the gap between them.
const ARROW: f32 = 24.0;
const ARROW_GAP: f32 = 6.0;
/// From the list to the content; the divider is in the middle.
const SIDE_GAP: f32 = 20.0;
/// The close button: big enough to hit without aiming.
const BUTTON: f32 = 32.0;
/// Label width kept left of a slider track.
const LABEL_W: f32 = 82.0;
const TRACK_H: f32 = 4.0;
/// How far past the track ends a press still grabs the thumb.
const THUMB_REACH: f32 = 10.0;
/// Width kept right of a slider track for its value.
pub const VALUE_W: f32 = 56.0;

/// (width, height) of the panel: the same for every section.
pub fn size() -> (f32, f32) {
    (PANEL_W, PANEL_H)
}

/// The panel in window DIPs (centred, hanging from the top edge).
pub fn area() -> Rect {
    rect((WINDOW_W - PANEL_W) / 2.0, 0.0, PANEL_W, PANEL_H)
}

/// 「×」: close the panel.
pub fn close_rect() -> Rect {
    rect(area().right - 14.0 - BUTTON, (HEAD_H - BUTTON) / 2.0, BUTTON, BUTTON)
}

fn side_left() -> f32 {
    area().left + SIDE_INSET
}

/// A section's row in the list.
pub fn section_rect(scope: Scope) -> Rect {
    let i = SECTIONS.iter().position(|&s| s == scope).unwrap_or(0);
    // The pages sit below the 「分頁」 header.
    let header = if i >= FIRST_PAGE { SIDE_HEADER_GAP + SIDE_HEADER_H } else { 0.0 };
    rect(side_left(), LIST_TOP + header + i as f32 * SIDE_ROW_H, SIDE_W, SIDE_ROW_H)
}

/// The soft pill behind a selected row: pages start right of the guide line.
pub fn page_pill(scope: Scope) -> Rect {
    let r = section_rect(scope);
    let left = if is_page(scope) { r.left + PAGE_PILL_X } else { r.left };
    Rect { left, ..r }
}

/// The thin line the pages hang on, below the 「分頁」 header.
pub fn guide_rect() -> Rect {
    let (first, last) = (section_rect(SECTIONS[FIRST_PAGE]), section_rect(SECTIONS[SECTIONS.len() - 1]));
    rect(side_left() + GUIDE_X, first.top + 2.0, 1.0, last.bottom - first.top - 6.0)
}

/// The selected section's heading, in the title row right of the list.
pub fn heading_rect() -> Rect {
    let left = content_left();
    rect(left, LIST_TOP + 8.0, close_rect().left - 8.0 - left, HEAD_H - LIST_TOP - 8.0)
}

/// Whether `scope` is a page (indented under the 「分頁」 header).
pub fn is_page(scope: Scope) -> bool {
    SECTIONS.iter().position(|&s| s == scope).is_some_and(|i| i >= FIRST_PAGE)
}

/// The 「分頁」 header above the pages.
pub fn pages_header_rect() -> Rect {
    let top = LIST_TOP + FIRST_PAGE as f32 * SIDE_ROW_H + SIDE_HEADER_GAP;
    rect(side_left() + 10.0, top, SIDE_W - 10.0, SIDE_HEADER_H)
}

/// The thin line between the list and the content.
pub fn divider_x() -> f32 {
    side_left() + SIDE_W + SIDE_GAP / 2.0
}

fn content_left() -> f32 {
    side_left() + SIDE_W + SIDE_GAP
}

/// The content's visible part: rows scrolled out of it are clipped.
pub fn viewport() -> Rect {
    let (x, w) = (content_left(), area().right - PAD - content_left());
    rect(x, TITLE_H, w, area().bottom - BOTTOM - TITLE_H)
}

/// The height of `scope`'s content, unscrolled.
fn content_h(scope: Scope) -> f32 {
    if scope == Scope::Order {
        return crate::pages::ORDERABLE.len() as f32 * ROW_H;
    }
    content(scope).iter().map(|&b| block_h(b)).sum()
}

/// How far `scope`'s content can scroll (0 when it fits).
pub fn max_scroll(scope: Scope) -> f32 {
    let v = viewport();
    (content_h(scope) - (v.bottom - v.top)).max(0.0)
}

/// `scroll` kept within what `scope` can scroll.
pub fn clamp_scroll(scope: Scope, scroll: f32) -> f32 {
    scroll.clamp(0.0, max_scroll(scope))
}

/// The scroll bar's thumb at the view's right edge, when `scope` scrolls.
pub fn scroll_thumb(scope: Scope, scroll: f32) -> Option<Rect> {
    let max = max_scroll(scope);
    if max <= 0.0 {
        return None;
    }
    let v = viewport();
    let view_h = v.bottom - v.top;
    let h = (view_h * view_h / (view_h + max)).max(24.0);
    let top = v.top + (view_h - h) * clamp_scroll(scope, scroll) / max;
    Some(rect(area().right - PAD / 2.0 - 1.5, top, 3.0, h))
}

/// Every block of `scope`'s content with its rect, moved up by `scroll`.
pub fn blocks(scope: Scope, scroll: f32) -> Vec<(Block, Rect)> {
    let v = viewport();
    let (x, w) = (v.left, v.right - v.left);
    let mut y = TITLE_H - clamp_scroll(scope, scroll);
    let mut grouped = false;
    content(scope)
        .iter()
        .map(|&b| {
            grouped |= matches!(b, Block::Header(_));
            let h = block_h(b);
            let i = indent(b, grouped);
            let r = rect(x + i, y, w - i, h);
            y += h;
            (b, r)
        })
        .collect()
}

/// The row of `item` in `scope`'s content.
pub fn item_row(scope: Scope, item: Item, scroll: f32) -> Option<Rect> {
    blocks(scope, scroll).into_iter().find(|&(b, _)| b == It(item)).map(|(_, r)| r)
}

/// Row `i` of the page order (its usual place, not dragged).
pub fn order_row(i: usize) -> Rect {
    let v = viewport();
    rect(v.left, TITLE_H + i as f32 * ROW_H, v.right - v.left, ROW_H)
}

/// The up and down buttons in a page-order `row`.
pub fn order_arrows(row: Rect) -> (Rect, Rect) {
    let top = (row.top + row.bottom - ARROW) / 2.0;
    let down = rect(row.right - ARROW, top, ARROW, ARROW);
    (rect(down.left - ARROW_GAP - ARROW, top, ARROW, ARROW), down)
}

/// Where a page-order row being dragged is drawn: its top follows the
/// mouse (`y` minus where it was grabbed), kept within the list.
pub fn order_drag_top(y: f32, grab: f32, n: usize) -> f32 {
    let last = order_row(n.saturating_sub(1)).top;
    (y - grab).clamp(TITLE_H, last)
}

/// The place a row dragged to `top` would drop into.
pub fn order_drop(top: f32, n: usize) -> usize {
    let i = ((top - TITLE_H) / ROW_H).round().max(0.0) as usize;
    i.min(n.saturating_sub(1))
}

/// The place row `k` shows in while row `from` is dragged to place `to`:
/// the rows in between make room.
pub fn order_slot(k: usize, from: usize, to: usize) -> usize {
    if from < to && k > from && k <= to {
        k - 1
    } else if to < from && k >= to && k < from {
        k + 1
    } else {
        k
    }
}

/// A slider's track in its row, with its value to the right.
pub fn slider_track(row: Rect) -> Rect {
    let cy = (row.top + row.bottom) / 2.0;
    let right = row.right - VALUE_W;
    let left = row.left + LABEL_W;
    rect(left, cy - TRACK_H / 2.0, right - left, TRACK_H)
}

/// Whether a press at `x` in a slider's `row` grabs it: on the track or
/// its thumb, not on the label or the value text.
pub fn slider_grabs(row: Rect, x: f32) -> bool {
    let t = slider_track(row);
    x >= t.left - THUMB_REACH && x <= t.right + THUMB_REACH
}

/// The value at `x` on `track`: within `min..=max`, on a multiple of `step` from `min`.
pub fn slider_value(track: Rect, x: f32, min: i32, max: i32, step: i32) -> i32 {
    let t = ((x - track.left) / (track.right - track.left)).clamp(0.0, 1.0);
    let raw = min as f32 + t * (max - min) as f32;
    let steps = ((raw - min as f32) / step as f32).round() as i32;
    (min + steps * step).clamp(min, max)
}

/// Where `value` sits on `track`.
pub fn slider_x(track: Rect, value: i32, min: i32, max: i32) -> f32 {
    let t = ((value - min) as f32 / (max - min) as f32).clamp(0.0, 1.0);
    track.left + t * (track.right - track.left)
}

/// Where page-order row `k` is drawn while `drag` (the row dragged and its
/// top) is going on, or in its place without one.
pub fn order_place(k: usize, n: usize, drag: Option<(usize, f32)>) -> Rect {
    match drag {
        Some((from, top)) if from == k => {
            let r = order_row(k);
            rect(r.left, top, r.right - r.left, ROW_H)
        }
        Some((from, top)) => order_row(order_slot(k, from, order_drop(top, n))),
        None => order_row(k),
    }
}

/// The grip (three short lines) at the left of a page-order row, and the
/// page's icon after it.
pub fn order_grip(row: Rect) -> Rect {
    rect(row.left + 2.0, (row.top + row.bottom) / 2.0 - 6.0, 12.0, 12.0)
}

pub fn order_icon(row: Rect) -> Rect {
    rect(row.left + 24.0, (row.top + row.bottom) / 2.0 - 10.0, 20.0, 20.0)
}

/// Where the page's name starts in a page-order row.
pub const ORDER_LABEL_X: f32 = 54.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Close,
    /// A section in the list.
    Section(Scope),
    Item(Item),
    /// A shortcut's row (its chip records a new one).
    Key(crate::hotkeys::Action),
    /// Page-order row i: its up, its down, or the rest of it (dragged).
    OrderUp(usize),
    OrderDown(usize),
    OrderRow(usize),
    None,
}

fn inside(r: Rect, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

/// What is under (x, y) while `scope` is shown, scrolled by `scroll`.
pub fn hit(scope: Scope, scroll: f32, x: f32, y: f32) -> Hit {
    if inside(close_rect(), x, y) {
        return Hit::Close;
    }
    if let Some(&s) = SECTIONS.iter().find(|&&s| inside(section_rect(s), x, y)) {
        return Hit::Section(s);
    }
    // Rows scrolled out of view are not there.
    if !inside(viewport(), x, y) {
        return Hit::None;
    }
    if scope == Scope::Order {
        let n = crate::pages::ORDERABLE.len();
        let Some(i) = (0..n).find(|&i| inside(order_row(i), x, y)) else { return Hit::None };
        let (up, down) = order_arrows(order_row(i));
        return if inside(up, x, y) && i > 0 {
            Hit::OrderUp(i)
        } else if inside(down, x, y) && i + 1 < n {
            Hit::OrderDown(i)
        } else {
            Hit::OrderRow(i)
        };
    }
    blocks(scope, scroll)
        .into_iter()
        .find_map(|(b, r)| match b {
            It(it) if inside(r, x, y) => Some(Hit::Item(it)),
            Block::Key(a) if inside(r, x, y) => Some(Hit::Key(a)),
            _ => None,
        })
        .unwrap_or(Hit::None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_items::{Kind, ALL};

    fn centre(r: Rect) -> (f32, f32) {
        ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0)
    }

    fn within(r: Rect, a: Rect) -> bool {
        r.left >= a.left - 0.01 && r.right <= a.right + 0.01 && r.top >= a.top - 0.01 && r.bottom <= a.bottom + 0.01
    }

    fn apart(r: Rect, o: Rect) -> bool {
        r.right <= o.left || o.right <= r.left || r.bottom <= o.top + 0.01 || o.bottom <= r.top + 0.01
    }

    #[test]
    fn list_is_general_order_then_fixed_pages_then_switchable_ones() {
        let labels: Vec<_> = SECTIONS.iter().map(|&s| section_label(s)).collect();
        assert_eq!(labels, ["一般", "分頁順序", "快捷鍵", "音樂", "鬧鐘", "待辦", "Claude", "硬體"]);
        crate::i18n::set(crate::i18n::Lang::En);
        let labels: Vec<_> = SECTIONS.iter().map(|&s| section_label(s)).collect();
        assert_eq!(labels, ["General", "Page order", "Shortcuts", "Music", "Alarm", "To-do", "Claude", "Hardware"]);
        crate::i18n::set(crate::i18n::Lang::Zh);
        let h = pages_header_rect();
        assert!(section_rect(Scope::Order).bottom <= h.top && h.bottom <= section_rect(Scope::Music).top);
        assert!(!is_page(Scope::General) && !is_page(Scope::Order) && is_page(Scope::Music));
        // Pages with a 「顯示這個分頁」 switch come after all those without.
        let switchable = |s: Scope| {
            content(s).iter().any(|b| matches!(b, It(Item::ShowTodo | Item::ShowClaude | Item::ShowHardware)))
        };
        let pages: Vec<bool> = SECTIONS.iter().filter(|&&s| is_page(s)).map(|&s| switchable(s)).collect();
        assert_eq!(pages, [false, false, true, true, true]);
    }

    #[test]
    fn pages_hang_indented_on_a_guide_line() {
        let g = guide_rect();
        let (first, last) = (section_rect(Scope::Music), section_rect(Scope::Hardware));
        // The line runs beside the pages, from the first to the last.
        assert!(g.top >= pages_header_rect().bottom - 0.01 && g.top <= first.top + 4.0);
        assert!(g.bottom <= last.bottom && g.bottom >= last.bottom - 6.0);
        assert!(g.right - g.left <= 1.0);
        // A page's pill starts right of the line; the top rows' pills don't.
        assert!(page_pill(Scope::Music).left > g.right + 2.0);
        assert_eq!(page_pill(Scope::General).left, section_rect(Scope::General).left);
        assert!(page_pill(Scope::Claude).right <= section_rect(Scope::Claude).right);
    }

    #[test]
    fn heading_sits_in_the_title_row_right_of_the_list() {
        let h = heading_rect();
        assert!(h.left >= divider_x() && h.top >= 0.0 && h.bottom <= TITLE_H);
        assert!(h.right <= close_rect().left, "clear of ×");
        // The list starts at the top; the heading sits a little lower.
        assert!(LIST_TOP < TITLE_H);
        // Some air between the heading and the first row.
        assert!(viewport().top - h.bottom >= 10.0);
        assert!(close_rect().bottom <= viewport().top);
        assert!((h.top + h.bottom) / 2.0 > (section_rect(Scope::General).top + section_rect(Scope::General).bottom) / 2.0);
    }

    #[test]
    fn hotkeys_section_after_order() {
        assert_eq!(SECTIONS[2], Scope::Hotkeys);
        assert!(!is_page(Scope::Hotkeys) && is_page(Scope::Music));
    }

    #[test]
    fn sections_group_their_rows_under_small_headings() {
        use Group::*;
        let heads = |s: Scope| -> Vec<Group> {
            content(s).iter().filter_map(|b| if let Block::Header(g) = b { Some(*g) } else { None }).collect()
        };
        assert_eq!(heads(Scope::General), [Capsule, Time, System]);
        assert_eq!(heads(Scope::Music), [Lyrics]);
        assert_eq!(heads(Scope::Alarm), [Remind]);
        assert_eq!(heads(Scope::Claude), [Official], "「Claude 通知」is its own heading");
        assert_eq!(heads(Scope::Hotkeys), [Keys]);
        assert!(heads(Scope::Todo).is_empty() && heads(Scope::Hardware).is_empty());
        // Rows under a heading sit indented; the switches a heading-less
        // top part holds don't.
        let row = |s, it| item_row(s, it, 0.0).unwrap();
        assert!(row(Scope::General, Item::OpenDelay).left > row(Scope::General, Item::Scale).left);
        assert_eq!(row(Scope::Claude, Item::ShowClaude).left, viewport().left);
        // The kinds of Claude notification hang one more step in, under
        // their main switch.
        assert!(row(Scope::Claude, Item::NotifyDone).left > row(Scope::Claude, Item::ClaudeNotify).left);
        assert_eq!(row(Scope::Claude, Item::ClaudeNotify).left, viewport().left);
        // ...with the same air above it as a heading has.
        let gap = row(Scope::Claude, Item::ClaudeNotify).top - row(Scope::Claude, Item::ClaudeOnline).bottom;
        assert!(gap >= 8.0, "{gap}");
        assert_eq!(row(Scope::Claude, Item::NotifyDone).left, row(Scope::Claude, Item::ClaudeOnline).left);
        // All rows end at the same right edge.
        assert_eq!(row(Scope::Claude, Item::NotifyDone).right, viewport().right);
        // A heading is not a button.
        let (h, r) = blocks(Scope::Music, 0.0)[0];
        assert_eq!(h, Block::Header(Lyrics));
        assert_eq!(hit(Scope::Music, 0.0, (r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0), Hit::None);
    }

    #[test]
    fn hotkeys_content() {
        use crate::hotkeys::ACTIONS;
        let c = content(Scope::Hotkeys);
        assert_eq!(c[0], It(Item::Hotkeys));
        assert_eq!(c[1], Block::HotkeyNote);
        assert_eq!(c[2], Block::Header(Group::Keys));
        let keys: Vec<_> = c[3..11].to_vec();
        assert_eq!(keys, ACTIONS.map(Block::Key).to_vec());
        assert_eq!(c[11], It(Item::ResetHotkeys));
        assert_eq!(c.len(), 12);
        assert!(!content(Scope::General).contains(&It(Item::Hotkeys)));
        assert!(!content(Scope::General).contains(&Block::HotkeyNote));
    }

    #[test]
    fn hit_key_row() {
        use crate::hotkeys::Action;
        let (_, r) = blocks(Scope::Hotkeys, 0.0).into_iter().find(|&(b, _)| b == Block::Key(Action::Next)).unwrap();
        let (x, y) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        assert_eq!(hit(Scope::Hotkeys, 0.0, x, y), Hit::Key(Action::Next));
    }

    #[test]
    fn every_item_is_in_exactly_one_section() {
        for it in ALL {
            let n: usize = SECTIONS.iter().map(|&s| content(s).iter().filter(|&&b| b == It(it)).count()).sum();
            assert_eq!(n, 1, "{it:?}");
        }
        assert_eq!(content(Scope::General)[0], It(Item::Language), "language first");
        for it in [
            Item::Scale,
            Item::OpenDelay,
            Item::AlwaysMinimal,
            Item::Style,
            Item::Clock12h,
            Item::DateFormat,
            Item::ClockCalendar,
            Item::ImeHint,
            Item::Autostart,
            Item::HideTaskbar,
        ] {
            assert!(content(Scope::General).contains(&It(it)), "{it:?}");
        }
        assert!(content(Scope::Todo).contains(&It(Item::ShowTodo)));
        assert!(content(Scope::Hardware).contains(&It(Item::ShowHardware)));
        assert!(content(Scope::Claude).contains(&It(Item::ShowClaude)));
        assert!(content(Scope::Alarm).contains(&It(Item::AlarmLead)));
        assert!(content(Scope::Music).contains(&It(Item::OnlineLyrics)));
    }

    #[test]
    fn list_and_content_fit_the_panel_apart_and_are_hit() {
        let a = area();
        let v = viewport();
        assert_eq!(size(), (a.right - a.left, a.bottom - a.top));
        assert!(within(v, a) && v.top >= TITLE_H && v.bottom <= a.bottom - BOTTOM && v.left > divider_x());
        for s in SECTIONS {
            let r = section_rect(s);
            assert!(within(r, a) && r.top >= LIST_TOP && r.bottom <= a.bottom - BOTTOM, "{s:?} {r:?}");
            assert!(r.right <= divider_x(), "list left of the divider");
            let (x, y) = centre(r);
            for shown in SECTIONS {
                assert_eq!(hit(shown, 0.0, x, y), Hit::Section(s));
            }
            // Scrolled to the top and to the bottom, rows stay apart and are hit.
            for scroll in [0.0, max_scroll(s)] {
                let blocks = blocks(s, scroll);
                for (i, &(b, r)) in blocks.iter().enumerate() {
                    assert!(r.left >= v.left && r.right <= v.right, "{s:?} {b:?} {r:?}");
                    for &(_, o) in &blocks[i + 1..] {
                        assert!(apart(r, o), "{r:?} overlaps {o:?}");
                    }
                    if let It(it) = b {
                        assert_eq!(item_row(s, it, scroll), Some(r));
                        if within(r, v) {
                            let (x, y) = centre(r);
                            assert_eq!(hit(s, scroll, x, y), Hit::Item(it));
                        }
                    }
                }
            }
            // Each row is fully in view at one end of the scroll or the other.
            for &(b, _) in &blocks(s, 0.0) {
                let seen = [0.0, max_scroll(s)]
                    .iter()
                    .any(|&sc| blocks(s, sc).iter().any(|&(o, r)| o == b && within(r, v)));
                assert!(seen, "{s:?} {b:?}");
            }
        }
        let (x, y) = centre(close_rect());
        assert_eq!(hit(Scope::Music, 0.0, x, y), Hit::Close);
        assert!(within(close_rect(), a));
        let (x, y) = centre(heading_rect());
        assert_eq!(hit(Scope::General, 0.0, x, y), Hit::None, "the heading");
    }

    #[test]
    fn general_claude_and_hotkeys_scroll_the_others_fit() {
        assert!(max_scroll(Scope::General) > 0.0, "一般 holds the clock now");
        assert!(max_scroll(Scope::Claude) > 0.0, "Claude holds a switch per notification kind");
        assert!(max_scroll(Scope::Hotkeys) > 0.0, "a row per shortcut");
        for s in SECTIONS.into_iter().filter(|&s| !matches!(s, Scope::General | Scope::Claude | Scope::Hotkeys)) {
            assert_eq!(max_scroll(s), 0.0, "{s:?}");
            assert!(scroll_thumb(s, 0.0).is_none());
        }
        let max = max_scroll(Scope::General);
        assert_eq!(clamp_scroll(Scope::General, -5.0), 0.0);
        assert_eq!(clamp_scroll(Scope::General, max + 50.0), max);
        // The last row is in view at the bottom of the scroll.
        let last = item_row(Scope::General, Item::HideTaskbar, max).unwrap();
        assert!((last.bottom - viewport().bottom).abs() < 0.01);
        // A row scrolled out of view is not hit.
        let lang = item_row(Scope::General, Item::Language, max).unwrap();
        let (x, _) = centre(lang);
        assert_eq!(hit(Scope::General, max, x, lang.bottom - 2.0), Hit::None);
        // The thumb runs from the top of the view to its bottom.
        let v = viewport();
        let (t0, t1) = (scroll_thumb(Scope::General, 0.0).unwrap(), scroll_thumb(Scope::General, max).unwrap());
        assert!((t0.top - v.top).abs() < 0.01 && (t1.bottom - v.bottom).abs() < 0.01);
        assert!(t0.left > v.right && t0.right <= area().right);
    }

    #[test]
    fn page_order_rows_have_arrows_and_are_hit() {
        let n = crate::pages::ORDERABLE.len();
        let v = viewport();
        for i in 0..n {
            let r = order_row(i);
            assert!(within(r, v), "{i}");
            let (up, down) = order_arrows(r);
            assert!(within(up, r) && within(down, r) && up.right <= down.left);
            let (ux, uy) = centre(up);
            let (dx, dy) = centre(down);
            // No up on the first, no down on the last.
            assert_eq!(hit(Scope::Order, 0.0, ux, uy), if i > 0 { Hit::OrderUp(i) } else { Hit::OrderRow(i) });
            assert_eq!(hit(Scope::Order, 0.0, dx, dy), if i + 1 < n { Hit::OrderDown(i) } else { Hit::OrderRow(i) });
            assert_eq!(hit(Scope::Order, 0.0, r.left + 30.0, uy), Hit::OrderRow(i));
        }
        for id in crate::pages::ORDERABLE {
            assert!(!page_label(id).is_empty(), "{id}");
        }
    }

    #[test]
    fn a_dragged_row_follows_the_mouse_and_the_others_make_room() {
        let n = 6;
        let r1 = order_row(1);
        // Grabbed 10 below its top, moved down by two rows.
        let top = order_drag_top(r1.top + 10.0 + 2.0 * ROW_H, 10.0, n);
        assert!((top - order_row(3).top).abs() < 0.01);
        assert_eq!(order_drop(top, n), 3);
        // Kept within the list.
        assert_eq!(order_drag_top(-100.0, 10.0, n), order_row(0).top);
        assert_eq!(order_drag_top(9999.0, 10.0, n), order_row(n - 1).top);
        assert_eq!(order_drop(order_row(0).top + 0.4 * ROW_H, n), 0);
        assert_eq!(order_drop(order_row(0).top + 0.6 * ROW_H, n), 1);
        // Row 1 to place 3: rows 2 and 3 move up, the rest stay.
        assert_eq!((0..n).map(|k| order_slot(k, 1, 3)).collect::<Vec<_>>(), [0, 1, 1, 2, 4, 5]);
        // Row 4 to place 1: rows 1..=3 move down.
        assert_eq!((0..n).map(|k| order_slot(k, 4, 1)).collect::<Vec<_>>(), [0, 2, 3, 4, 4, 5]);
        assert_eq!((0..n).map(|k| order_slot(k, 2, 2)).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5]);
        // Drawn: the dragged row at its top, the others in their slots.
        assert_eq!(order_place(1, n, Some((1, top))).top, top);
        assert_eq!(order_place(3, n, Some((1, top))), order_row(2));
        assert_eq!(order_place(5, n, Some((1, top))), order_row(5));
        assert_eq!(order_place(4, n, None), order_row(4));
        let r = order_row(0);
        let (up, _) = order_arrows(r);
        assert!(within(order_grip(r), r) && order_grip(r).right <= order_icon(r).left);
        assert!(order_icon(r).right <= r.left + ORDER_LABEL_X && r.left + ORDER_LABEL_X < up.left);
    }

    #[test]
    fn only_the_track_and_its_thumb_grab_a_slider() {
        let row = item_row(Scope::General, Item::Scale, 0.0).unwrap();
        let t = slider_track(row);
        assert!(t.right - t.left >= 90.0, "long enough to drag");
        assert!(!slider_grabs(row, row.left + 20.0), "the label does not move the value");
        assert!(slider_grabs(row, t.left - 8.0), "the thumb at the minimum");
        assert!(slider_grabs(row, (t.left + t.right) / 2.0));
        assert!(slider_grabs(row, t.right + 8.0));
        assert!(!slider_grabs(row, t.right + 30.0), "the value text");
        for s in SECTIONS {
            for (b, _) in blocks(s, 0.0) {
                if let It(it) = b {
                    let general_slider = s == Scope::General && matches!(it, Item::Scale | Item::OpenDelay);
                    assert_eq!(matches!(it.kind(), Kind::Slider { .. }), general_slider);
                }
            }
        }
    }

    #[test]
    fn slider_maps_position_to_stepped_value_and_back() {
        let t = slider_track(item_row(Scope::General, Item::Scale, 0.0).unwrap());
        assert_eq!(slider_value(t, t.left - 50.0, 75, 200, 5), 75);
        assert_eq!(slider_value(t, t.right + 50.0, 75, 200, 5), 200);
        for v in [75, 100, 135, 200] {
            assert_eq!(slider_value(t, slider_x(t, v, 75, 200), 75, 200, 5), v);
        }
        assert_eq!(slider_value(t, slider_x(t, 700, 150, 1500), 150, 1500, 50), 700);
    }
}
