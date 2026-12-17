//! Expanded pages: which modules have a page, wheel/notch stepping, and the
//! page indicator (dots with a capsule for the current page, opening into
//! icons held together in one capsule when the mouse comes near).

use crate::render::{rect, Rect};

/// Indicator centre line, from the top of the Expanded pill.
pub const INDICATOR_Y: f32 = 147.0;
const DOT: f32 = 6.0;
const DOT_GAP: f32 = 6.0;
const CAPSULE: f32 = 18.0;
pub const CHIP: f32 = 20.0;
const CHIP_GAP: f32 = 2.0;
/// Room between the icons and the shared capsule around them.
pub const TRAY_PAD: f32 = 2.0;
/// One wheel notch.
pub const NOTCH: i32 = 120;

/// The pages the settings let you put in order (module ids), in the
/// default order. The gear page stays last; notifications are not a page
/// of their own to arrange (they jump ahead while waiting).
pub const ORDERABLE: [&str; 6] = ["media", "clock", "hardware", "todo", "alarm", "claude"];

/// A priority at or above this jumps ahead of the arranged order (a waiting
/// notification, a ringing alarm).
pub const URGENT: u8 = 15;

/// The saved order made whole: known ids once each, in the saved order,
/// then any missing ones in the default order.
pub fn normalize_order(saved: &[String]) -> Vec<&'static str> {
    let mut v: Vec<&'static str> = Vec::new();
    for s in saved {
        if let Some(&id) = ORDERABLE.iter().find(|&&id| id == s) {
            if !v.contains(&id) {
                v.push(id);
            }
        }
    }
    for id in ORDERABLE {
        if !v.contains(&id) {
            v.push(id);
        }
    }
    v
}

/// Module indices that have a page, in the order the indicator shows them:
/// urgent ones first (highest priority first), then the arranged `order`,
/// then the rest (the gear page) in module order. `ids[i]` and `prios[i]`
/// are module i's id and priority (None = no page).
pub fn page_order(ids: &[&str], prios: &[Option<u8>], order: &[&str]) -> Vec<usize> {
    let rank = |i: usize| order.iter().position(|&o| o == ids[i]).unwrap_or(order.len());
    let mut v: Vec<(usize, u8)> = prios.iter().enumerate().filter_map(|(i, p)| p.map(|p| (i, p))).collect();
    // Stable: ties keep module order.
    v.sort_by_key(|&(i, p)| if p >= URGENT { (0, u8::MAX - p, 0) } else { (1, 0, rank(i)) });
    v.into_iter().map(|(i, _)| i).collect()
}

/// The page the pill opens on when none was picked: the highest priority,
/// the earliest in `list` on ties.
pub fn default_page(list: &[usize], prios: &[Option<u8>]) -> Option<usize> {
    let mut best: Option<(usize, u8)> = None;
    for &i in list {
        if let Some(p) = prios[i] {
            if best.is_none_or(|(_, bp)| p > bp) {
                best = Some((i, p));
            }
        }
    }
    best.map(|(i, _)| i)
}

/// `v` with the item at `from` moved to `to` (both clamped).
pub fn move_item<T>(v: &mut Vec<T>, from: usize, to: usize) {
    if v.is_empty() {
        return;
    }
    let from = from.min(v.len() - 1);
    let item = v.remove(from);
    v.insert(to.min(v.len()), item);
}

/// Add a wheel `delta` to `acc`; returns whole notches (positive = up/right).
pub fn wheel_steps(acc: &mut i32, delta: i32) -> i32 {
    if *acc != 0 && delta != 0 && (*acc > 0) != (delta > 0) {
        *acc = 0;
    }
    *acc = acc.saturating_add(delta);
    let steps = *acc / NOTCH;
    *acc -= steps * NOTCH;
    steps
}

/// Position `pos` moved by `by` pages, clamped to `0..n`.
pub fn step(pos: usize, n: usize, by: i32) -> usize {
    if n == 0 {
        return 0;
    }
    (pos as i64 + by as i64).clamp(0, n as i64 - 1) as usize
}

/// Indicator item rects for `n` pages centred on `cx`. `current` is the
/// (animated) current position; `open` 0 = dots and capsule, 1 = chips.
pub fn indicator(n: usize, current: f32, open: f32, cx: f32) -> Vec<Rect> {
    let open = open.clamp(0.0, 1.0);
    let lerp = |a: f32, b: f32| a + (b - a) * open;
    let sizes: Vec<(f32, f32)> = (0..n)
        .map(|i| {
            let near = (1.0 - (i as f32 - current).abs()).max(0.0);
            (lerp(DOT + (CAPSULE - DOT) * near, CHIP), lerp(DOT, CHIP))
        })
        .collect();
    let gap = lerp(DOT_GAP, CHIP_GAP);
    let total: f32 = sizes.iter().map(|s| s.0).sum::<f32>() + gap * n.saturating_sub(1) as f32;
    let mut x = cx - total / 2.0;
    sizes
        .into_iter()
        .map(|(w, h)| {
            let r = rect(x, INDICATOR_Y - h / 2.0, w, h);
            x += w + gap;
            r
        })
        .collect()
}

/// Mouse area that opens the indicator: around the open chips.
pub fn zone(n: usize, cx: f32) -> Rect {
    let w = n as f32 * CHIP + n.saturating_sub(1) as f32 * CHIP_GAP;
    let top = INDICATOR_Y - CHIP / 2.0 - 10.0;
    Rect { left: cx - w / 2.0 - 16.0, top, right: cx + w / 2.0 + 16.0, bottom: INDICATOR_Y + CHIP / 2.0 + 1.0 }
}

/// The one capsule that holds all the (open) icons.
pub fn tray(items: &[Rect]) -> Option<Rect> {
    let first = items.first()?;
    let last = items.last()?;
    let (top, bottom) = items.iter().fold((first.top, first.bottom), |(t, b), r| (t.min(r.top), b.max(r.bottom)));
    Some(Rect { left: first.left - TRAY_PAD, top: top - TRAY_PAD, right: last.right + TRAY_PAD, bottom: bottom + TRAY_PAD })
}

/// The highlight behind the current page's icon, sliding between items as
/// the (animated) position `pos` moves.
pub fn highlight(items: &[Rect], pos: f32) -> Option<Rect> {
    let n = items.len();
    if n == 0 {
        return None;
    }
    let pos = pos.clamp(0.0, (n - 1) as f32);
    let i = (pos.floor() as usize).min(n - 1);
    let (a, b) = (&items[i], &items[(i + 1).min(n - 1)]);
    let k = pos - i as f32;
    let l = |x: f32, y: f32| x + (y - x) * k;
    Some(Rect { left: l(a.left, b.left), top: l(a.top, b.top), right: l(a.right, b.right), bottom: l(a.bottom, b.bottom) })
}

/// Which item `(x, y)` is on.
pub fn hit(items: &[Rect], x: f32, y: f32) -> Option<usize> {
    items.iter().position(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(r: &Rect) -> f32 {
        r.right - r.left
    }

    const IDS: [&str; 8] = ["notify", "clock", "hardware", "media", "todo", "alarm", "claude", "settings"];

    #[test]
    fn saved_order_is_made_whole() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(normalize_order(&[]), ORDERABLE.to_vec());
        assert_eq!(
            normalize_order(&s(&["claude", "nope", "clock", "claude"])),
            ["claude", "clock", "media", "hardware", "todo", "alarm"]
        );
    }

    #[test]
    fn pages_follow_the_arranged_order_with_urgent_ones_first() {
        let order = normalize_order(&[]);
        // Nothing waiting, nothing playing: clock, hardware, todo, alarm,
        // claude, then the gear.
        let quiet = [None, Some(0), Some(0), None, Some(0), Some(0), Some(0), Some(0)];
        assert_eq!(page_order(&IDS, &quiet, &order), vec![1, 2, 4, 5, 6, 7]);
        // Music playing keeps its arranged place (first by default).
        let playing = [None, Some(0), Some(0), Some(10), Some(0), Some(0), Some(0), Some(0)];
        assert_eq!(page_order(&IDS, &playing, &order), vec![3, 1, 2, 4, 5, 6, 7]);
        let mine = ["claude", "clock", "media", "hardware", "todo", "alarm"];
        assert_eq!(page_order(&IDS, &playing, &mine), vec![6, 1, 3, 2, 4, 5, 7]);
        // A note waiting and an alarm ringing jump ahead, ringing first.
        let urgent = [Some(15), Some(0), Some(0), Some(10), Some(0), Some(20), Some(0), Some(0)];
        assert_eq!(page_order(&IDS, &urgent, &mine), vec![5, 0, 6, 1, 3, 2, 4, 7]);
        assert!(page_order(&IDS, &[None; 8], &mine).is_empty());
    }

    #[test]
    fn the_pill_opens_on_the_highest_priority_then_the_first_arranged() {
        let mine = ["claude", "clock", "media", "hardware", "todo", "alarm"];
        let quiet = [None, Some(0), Some(0), None, Some(0), Some(0), Some(0), Some(0)];
        let list = page_order(&IDS, &quiet, &mine);
        assert_eq!(default_page(&list, &quiet), Some(6), "first arranged");
        let playing = [None, Some(0), Some(0), Some(10), Some(0), Some(0), Some(0), Some(0)];
        let list = page_order(&IDS, &playing, &mine);
        assert_eq!(default_page(&list, &playing), Some(3), "music while it plays");
        assert_eq!(default_page(&[], &playing), None);
    }

    #[test]
    fn moving_an_item_shifts_the_others() {
        let mut v = vec!['a', 'b', 'c', 'd'];
        move_item(&mut v, 0, 2);
        assert_eq!(v, ['b', 'c', 'a', 'd']);
        move_item(&mut v, 3, 0);
        assert_eq!(v, ['d', 'b', 'c', 'a']);
        move_item(&mut v, 1, 9);
        assert_eq!(v, ['d', 'c', 'a', 'b']);
        let mut e: Vec<u8> = vec![];
        move_item(&mut e, 0, 1);
    }

    #[test]
    fn wheel_counts_whole_notches_and_keeps_the_rest() {
        let mut acc = 0;
        assert_eq!(wheel_steps(&mut acc, 120), 1);
        assert_eq!(wheel_steps(&mut acc, -240), -2);
        // A touchpad sends small deltas: they add up.
        assert_eq!(wheel_steps(&mut acc, 50), 0);
        assert_eq!(wheel_steps(&mut acc, 50), 0);
        assert_eq!(wheel_steps(&mut acc, 30), 1);
        assert_eq!(acc, 10);
        // Turning back drops what was gathered the other way.
        assert_eq!(wheel_steps(&mut acc, -60), 0);
        assert_eq!(acc, -60);
    }

    #[test]
    fn stepping_stays_in_range() {
        assert_eq!(step(0, 3, 1), 1);
        assert_eq!(step(2, 3, 1), 2);
        assert_eq!(step(0, 3, -1), 0);
        assert_eq!(step(1, 3, 5), 2);
        assert_eq!(step(0, 0, 1), 0);
    }

    #[test]
    fn closed_indicator_is_dots_with_a_capsule_for_the_current_page() {
        let items = indicator(3, 1.0, 0.0, 200.0);
        assert_eq!(items.len(), 3);
        assert_eq!(w(&items[0]), DOT);
        assert_eq!(w(&items[1]), CAPSULE);
        assert_eq!(w(&items[2]), DOT);
        // Centred, in order, evenly spaced.
        let (l, r) = (items[0].left, items[2].right);
        assert!(((l + r) / 2.0 - 200.0).abs() < 0.01);
        assert!((items[1].left - items[0].right - DOT_GAP).abs() < 0.01);
        for it in &items {
            assert!(((it.top + it.bottom) / 2.0 - INDICATOR_Y).abs() < 0.01);
        }
        // Between pages the capsule is shared.
        let mid = indicator(3, 0.5, 0.0, 200.0);
        assert!(w(&mid[0]) > DOT && w(&mid[0]) < CAPSULE);
        assert!((w(&mid[0]) - w(&mid[1])).abs() < 0.01);
    }

    #[test]
    fn open_indicator_is_chips_and_they_can_be_hit() {
        let items = indicator(2, 0.0, 1.0, 200.0);
        for it in &items {
            assert_eq!(w(it), CHIP);
            assert_eq!(it.bottom - it.top, CHIP);
        }
        assert!((items[1].left - items[0].right - CHIP_GAP).abs() < 0.01);
        let c = |r: &Rect| ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        let (x, y) = c(&items[1]);
        assert_eq!(hit(&items, x, y), Some(1));
        assert_eq!(hit(&items, 10.0, y), None);
        // The zone holds the open chips with room around them.
        let z = zone(2, 200.0);
        assert!(items.iter().all(|r| r.left > z.left && r.right < z.right && r.top > z.top && r.bottom <= z.bottom));
    }

    #[test]
    fn open_icons_share_one_capsule() {
        let items = indicator(3, 0.0, 1.0, 200.0);
        let t = tray(&items).unwrap();
        assert!((t.left - (items[0].left - TRAY_PAD)).abs() < 0.01);
        assert!((t.right - (items[2].right + TRAY_PAD)).abs() < 0.01);
        assert!((t.bottom - t.top - (CHIP + 2.0 * TRAY_PAD)).abs() < 0.01);
        assert!(((t.left + t.right) / 2.0 - 200.0).abs() < 0.01, "centred");
        // It fits under the Expanded content, inside the 160 DIP pill.
        assert!(t.top >= crate::layout::EXPANDED_CONTENT_H - 6.0 && t.bottom <= 160.0);
        assert!(tray(&[]).is_none());
    }

    #[test]
    fn highlight_slides_between_icons() {
        let items = indicator(3, 0.0, 1.0, 200.0);
        assert_eq!(highlight(&items, 1.0), Some(items[1]));
        assert_eq!(highlight(&items, 2.0), Some(items[2]));
        assert_eq!(highlight(&items, 9.0), Some(items[2]), "clamped");
        let mid = highlight(&items, 0.5).unwrap();
        assert!((mid.left - (items[0].left + items[1].left) / 2.0).abs() < 0.01);
        assert!(highlight(&[], 0.0).is_none());
    }
}
