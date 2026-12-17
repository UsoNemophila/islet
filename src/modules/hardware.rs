//! Hardware page (sky blue): CPU, GPU, memory, system drive and network, with the CPU
//! package's watts and the whole machine's at the top right. A worker
//! thread samples the PDH counters once a second, only while the pill is
//! open and the page is switched on; otherwise it reads nothing. Each new
//! sample posts `WM_APP_HARDWARE` so the page redraws at once.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{Module, Point};
use crate::config::Prefs;
use crate::i18n::t;
use crate::hardware::{fmt_disk, fmt_mem, fmt_rate, fmt_watts, HwSnapshot, SystemPower};
use crate::pdh::Sampler;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::render::{rect, rgb, Align, Color, DrawCtx, Rect, WEIGHT_MEDIUM, WEIGHT_REGULAR, WEIGHT_SEMIBOLD};

const SKY: Color = rgb(0x6CB8FF, 1.0);
use crate::theme::{FG as WHITE, FG2 as SECONDARY, FG3 as TERTIARY, TRACK};
const PAD: f32 = 20.0;
const ROW_Y: f32 = 41.0;
const ROW_H: f32 = 19.5;
const BAR_X: f32 = 56.0;
const BAR_W: f32 = 130.0;
const VALUE_X: f32 = BAR_X + BAR_W + 12.0;
const PERIOD: Duration = Duration::from_secs(1);
/// A new sample is ready: the App ticks the modules and redraws.
pub const WM_APP_HARDWARE: u32 = WM_APP + 7;

/// How long to wait before the next sample. Right after waking, the first
/// (dropped) sample is only a baseline, so the first real one comes
/// sooner; rates over half a second are still steady.
fn wait_after(baseline: bool) -> Duration {
    if baseline { PERIOD / 2 } else { PERIOD }
}

/// Counters are read only while the pill is open and the page is on.
fn wanted(p: &Prefs, expanded: bool) -> bool {
    p.show_hardware && expanded
}

#[derive(Default)]
struct Shared {
    snap: Mutex<Option<HwSnapshot>>,
    generation: AtomicU64,
    wanted: AtomicBool,
}

impl Shared {
    fn publish(&self, snap: Option<HwSnapshot>) {
        if let Ok(mut g) = self.snap.lock() {
            if *g != snap {
                *g = snap;
                self.generation.fetch_add(1, Ordering::SeqCst);
            }
        }
    }
}

fn spawn(shared: Arc<Shared>, hwnd: HWND) -> Option<std::thread::Thread> {
    let hwnd_raw = hwnd.0 as usize;
    let spawned = std::thread::Builder::new().name("islet-hardware".into()).spawn(move || {
        let mut sampler: Option<Sampler> = None;
        // A first sample since waking has been taken (its rates are stale).
        let mut primed = false;
        let hwnd = HWND(hwnd_raw as *mut _);
        loop {
            if !shared.wanted.load(Ordering::SeqCst) {
                if primed {
                    // Old numbers are not shown when the page opens again.
                    shared.publish(None);
                    primed = false;
                }
                std::thread::park_timeout(PERIOD * 30);
                continue;
            }
            let snap = sampler.get_or_insert_with(Sampler::new).sample();
            let baseline = !primed;
            // Switched off while sampling: don't bring old numbers back.
            if primed && shared.wanted.load(Ordering::SeqCst) {
                shared.publish(Some(snap));
                unsafe {
                    let _ = PostMessageW(hwnd, WM_APP_HARDWARE, WPARAM(0), LPARAM(0));
                }
            }
            primed = true;
            std::thread::park_timeout(wait_after(baseline));
        }
    });
    spawned.ok().map(|h| h.thread().clone())
}

pub struct HardwareModule {
    shared: Arc<Shared>,
    prefs: Rc<Cell<Prefs>>,
    worker: Option<std::thread::Thread>,
    expanded: bool,
    seen_gen: u64,
}

impl HardwareModule {
    pub fn new(prefs: Rc<Cell<Prefs>>, hwnd: HWND) -> Self {
        let shared = Arc::new(Shared::default());
        let worker = spawn(shared.clone(), hwnd);
        HardwareModule { shared, prefs, worker, expanded: false, seen_gen: 0 }
    }
}

impl Module for HardwareModule {
    fn id(&self) -> &'static str {
        "hardware"
    }

    fn set_expanded(&mut self, expanded: bool) {
        self.expanded = expanded;
    }

    /// Start or stop the sampling; redraw on a new sample.
    fn tick(&mut self, _now: Instant) -> bool {
        let on = wanted(&self.prefs.get(), self.expanded);
        if self.shared.wanted.swap(on, Ordering::SeqCst) != on {
            if on {
                if let Some(w) = &self.worker {
                    w.unpark();
                }
            } else {
                // Closed or switched off: the next opening starts at 讀取中….
                self.shared.publish(None);
            }
        }
        let generation = self.shared.generation.load(Ordering::SeqCst);
        let dirty = generation != self.seen_gen;
        self.seen_gen = generation;
        dirty
    }

    fn priority(&self) -> Option<u8> {
        self.prefs.get().show_hardware.then_some(0)
    }

    fn rests_compact(&self) -> bool {
        false
    }

    fn compact_width(&self, _ctx: &mut DrawCtx) -> f32 {
        0.0
    }

    fn draw_compact(&self, _ctx: &mut DrawCtx, _r: Rect) {}

    fn draw_expanded(&self, ctx: &mut DrawCtx, r: Rect) {
        let (l, right) = (r.left + PAD, r.right - PAD);
        self.draw_icon(ctx, rect(l, r.top + 17.0, 16.0, 16.0), SKY);
        ctx.text(t("硬體", "Hardware"), rect(l + 22.0, r.top + 14.0, 120.0, 22.0), 15.0, WEIGHT_SEMIBOLD, WHITE, Align::Left);
        let snap = self.shared.snap.lock().ok().and_then(|g| g.clone());
        let Some(s) = snap else {
            ctx.text(t("讀取中…", "Loading…"), rect(l, r.top + 50.0, right - l, 30.0), 13.0, WEIGHT_REGULAR, TERTIARY, Align::Left);
            return;
        };
        let watts = match s.system {
            Some(SystemPower::Battery(w)) => Some(format!("{} {}", t("整機", "System"), fmt_watts(w))),
            Some(SystemPower::Charging(w)) => Some(fmt_watts(w)),
            Some(SystemPower::Plugged) | None => None,
        };
        let mut x = right;
        if let Some(t) = watts {
            let w = ctx.measure(&t, 11.5, WEIGHT_REGULAR);
            ctx.text(&t, rect(right - w - 2.0, r.top + 16.0, w + 2.0, 20.0), 11.5, WEIGHT_REGULAR, SECONDARY, Align::Right);
            x = right - w - 6.0;
        }
        match s.system {
            Some(SystemPower::Charging(_)) => draw_bolt(ctx, x - 4.0, r.top + 26.0, SECONDARY),
            Some(SystemPower::Plugged) => draw_plug(ctx, x - 5.0, r.top + 26.0, SECONDARY),
            _ => {}
        }
        let row_y = |i: usize| r.top + ROW_Y + i as f32 * ROW_H;

        let pct = |v: Option<f32>| (v.map(|p| p / 100.0), v.map_or("—".into(), |p| format!("{p:.0}%")));
        let (cpu_k, cpu_t) = pct(s.cpu);
        draw_row(ctx, l, row_y(0), "CPU", cpu_k, &cpu_t);
        if let Some(w) = s.cpu_watts {
            let y = row_y(0);
            ctx.text(&fmt_watts(w), rect(right - 80.0, y, 80.0, ROW_H), 12.5, WEIGHT_MEDIUM, SECONDARY, Align::Right);
        }
        let (gpu_k, gpu_t) = pct(s.gpu);
        draw_row(ctx, l, row_y(1), "GPU", gpu_k, &gpu_t);
        let (mem_k, mem_t) = match s.mem {
            Some((used, total)) if total > 0 => (Some(used as f32 / total as f32), fmt_mem(used, total)),
            _ => (None, "—".into()),
        };
        draw_row(ctx, l, row_y(2), t("記憶體", "RAM"), mem_k, &mem_t);
        let (disk_k, disk_t) = match s.disk {
            Some((used, total)) if total > 0 => (Some(used as f32 / total as f32), fmt_disk(used, total)),
            _ => (None, "—".into()),
        };
        draw_row(ctx, l, row_y(3), t("硬碟", "Disk"), disk_k, &disk_t);

        let y = row_y(4);
        ctx.text(t("網路", "Net"), rect(l, y, BAR_X, ROW_H), 12.5, WEIGHT_MEDIUM, SECONDARY, Align::Left);
        let net = s.net.map_or("—".into(), |(down, up)| format!("↓ {}    ↑ {}", fmt_rate(down), fmt_rate(up)));
        ctx.text(&net, rect(l + BAR_X, y, right - l - BAR_X, ROW_H), 12.5, WEIGHT_MEDIUM, WHITE, Align::Left);
    }

    /// A sky-blue chip: a rounded square with two pins on each side.
    fn icon_hue(&self) -> Color {
        SKY
    }

    fn draw_icon(&self, ctx: &mut DrawCtx, r: Rect, color: Color) {
        let c = color;
        let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        ctx.stroke_pill(rect(cx - 5.0, cy - 5.0, 10.0, 10.0), 2.0, 1.8, c, 1.0);
        ctx.fill_pill(rect(cx - 2.0, cy - 2.0, 4.0, 4.0), 0.8, c, 1.0);
        for off in [-2.5f32, 2.5] {
            ctx.fill_pill(rect(cx + off - 0.8, cy - 8.0, 1.6, 2.6), 0.4, c, 1.0);
            ctx.fill_pill(rect(cx + off - 0.8, cy + 5.4, 1.6, 2.6), 0.4, c, 1.0);
            ctx.fill_pill(rect(cx - 8.0, cy + off - 0.8, 2.6, 1.6), 0.4, c, 1.0);
            ctx.fill_pill(rect(cx + 5.4, cy + off - 0.8, 2.6, 1.6), 0.4, c, 1.0);
        }
    }

    fn on_click(&mut self, _p: Point) -> bool {
        false
    }
}

/// A plug, about 10 DIPs wide and 14 tall, centred on `(cx, cy)`: two
/// prongs, a rounded body and a short cord.
fn draw_plug(ctx: &mut DrawCtx, cx: f32, cy: f32, c: Color) {
    for dx in [-2.6f32, 2.6] {
        ctx.fill_pill(rect(cx + dx - 0.8, cy - 7.0, 1.6, 3.6), 0.6, c, 1.0);
    }
    ctx.fill_polygon(
        &[(cx - 4.6, cy - 3.6), (cx + 4.6, cy - 3.6), (cx + 4.6, cy), (cx + 1.6, cy + 3.2), (cx - 1.6, cy + 3.2), (cx - 4.6, cy)],
        1.0,
        c,
        1.0,
    );
    ctx.fill_pill(rect(cx - 0.8, cy + 3.0, 1.6, 4.0), 0.6, c, 1.0);
}

/// A lightning bolt (charging), about 8 DIPs wide and 14 tall, centred on
/// `(cx, cy)`.
fn draw_bolt(ctx: &mut DrawCtx, cx: f32, cy: f32, c: Color) {
    ctx.fill_polygon(
        &[(cx + 1.6, cy - 7.0), (cx - 4.0, cy + 1.0), (cx - 0.2, cy + 1.0), (cx - 1.6, cy + 7.0), (cx + 4.0, cy - 1.0), (cx + 0.2, cy - 1.0)],
        0.4,
        c,
        1.0,
    );
}

/// A label, a thin sky-blue bar filled to `frac` (none when unknown), and the value.
fn draw_row(ctx: &mut DrawCtx, l: f32, y: f32, label: &str, frac: Option<f32>, value: &str) {
    ctx.text(label, rect(l, y, BAR_X, ROW_H), 12.5, WEIGHT_MEDIUM, SECONDARY, Align::Left);
    let bar = rect(l + BAR_X, y + ROW_H / 2.0 - 2.5, BAR_W, 5.0);
    ctx.fill_pill(bar, 2.5, TRACK, 1.0);
    if let Some(k) = frac.map(|k| k.clamp(0.0, 1.0)).filter(|&k| k > 0.0) {
        ctx.fill_pill(rect(bar.left, bar.top, (BAR_W * k).max(5.0), 5.0), 2.5, WHITE, 1.0);
    }
    ctx.text(value, rect(l + VALUE_X, y, 150.0, ROW_H), 12.5, WEIGHT_MEDIUM, WHITE, Align::Left);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_only_while_expanded_and_switched_on() {
        let p = Prefs { show_todo: true, show_claude: true, claude_ring: true, claude_online: false, claude_notify: true, clock_12h: false, date_format: 0, clock_calendar: true, show_hardware: true, autostart: false, alarm_lead: 5, alarm_sound: 1 };
        assert!(wanted(&p, true));
        assert!(!wanted(&p, false));
        assert!(!wanted(&Prefs { show_hardware: false, ..p }, true));
        assert!(!wanted(&Prefs { show_hardware: false, ..p }, false));
    }

    #[test]
    fn first_numbers_come_half_a_second_after_waking() {
        assert_eq!(wait_after(true), Duration::from_millis(500));
        assert_eq!(wait_after(false), Duration::from_secs(1));
    }

    #[test]
    fn rows_fit_above_the_page_indicator() {
        // CPU, GPU, memory, disk, network.
        let bottom = ROW_Y + 5.0 * ROW_H;
        assert!(bottom <= crate::layout::EXPANDED_CONTENT_H, "{bottom}");
    }
}
