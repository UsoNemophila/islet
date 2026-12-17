//! Now-playing module: Compact cover + line + equalizer, Expanded player.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::Instant;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::SystemInformation::GetLocalTime;

use super::{Module, Point};
use crate::layout::{target_size, IslandState, EXPANDED_CONTENT_H, PANEL_W, WINDOW_W};
use crate::lyrics::{self, LyricsBody, TrackKey};
use crate::media::{MediaCommand, MediaSnapshot};
use crate::render::{
    rect, rgb, Align, Bitmap, Color, DrawCtx, Rect, WEIGHT_MEDIUM, WEIGHT_REGULAR, WEIGHT_SEMIBOLD,
};
use crate::timeline::mono_ms;

use crate::theme::{FG as WHITE, FG2 as SECONDARY, FG3 as TERTIARY, TRACK};
const HAIRLINE: Color = rgb(0xFFFFFF, 0x14 as f32 / 255.0);
/// The page-indicator note.
const NOTE_RED: Color = rgb(0xFF453A, 1.0);
const DEFAULT_ACCENT: [f32; 3] = [0x8A as f32 / 255.0, 0xB4 as f32 / 255.0, 0xFF as f32 / 255.0];

// Compact (height 32): [pad][disc][gap][line, centred][gap][bars][pad]
/// The disc takes the same room as the bars, keeping the line centred.
const C_PAD_L: f32 = C_PAD_R + BARS_W - C_DISC;
const C_DISC: f32 = 20.0;
/// One turn of the disc, in track time (stops when paused).
const DISC_PERIOD_MS: u64 = 3_600;
const C_GAP: f32 = 10.0;
const C_TEXT: f32 = 13.0;
/// Extra room for the line beyond its measured width: sized exactly,
/// DirectWrite's rounding can still trim the last glyph to an ellipsis.
const C_TEXT_SLACK: f32 = 6.0;
/// Equalizer bars: 2 DIP wide and apart, whole pixels at 150 %.
const BARS: usize = 5;
const BAR_W: f32 = 2.0;
const BAR_GAP: f32 = 2.0;
pub const BARS_W: f32 = BARS as f32 * BAR_W + (BARS - 1) as f32 * BAR_GAP;
const C_PAD_R: f32 = 14.0;
const BAR_MIN: f32 = 3.0;
const BAR_MAX: f32 = 13.0;
const BARS_PAUSED: [f32; BARS] = [4.0, 5.0, 7.0, 5.0, 4.0];
/// The resting lyrics pill: narrowest width, and the steps it grows in.
const LYRIC_PILL_MIN: f32 = 320.0;
const LYRIC_PILL_STEP: f32 = 40.0;

// Expanded (400×140), relative to the content area.
const PAD: f32 = 16.0;
const COVER: f32 = 64.0;
const COVER_R: f32 = 12.0;
const TEXT_X: f32 = PAD + COVER + 14.0;
const PROGRESS_Y: f32 = 96.0;
const TIME_W: f32 = 34.0;
const CONTROLS_Y: f32 = 119.0;
const CONTROL_DX: f32 = 52.0;
const CONTROL_HIT: (f32, f32) = (44.0, 32.0);
/// Progress bar grab area around the bar (the transport buttons start 7 below it).
const PROGRESS_GRAB_X: f32 = 6.0;
const PROGRESS_GRAB_UP: f32 = 9.0;
const PROGRESS_GRAB_DOWN: f32 = 7.0;
/// The knob on a seekable bar, and while it is dragged.
const KNOB_R: f32 = 4.5;
const KNOB_R_DRAG: f32 = 6.0;
/// Lyrics mode: rows on show, their height, and the first row's top.
const LYRIC_ROWS: usize = 5;
const LYRIC_ROW_H: f32 = 22.0;
const LYRIC_TOP: f32 = 15.0;
/// The new layout's fade-in after the lyrics button.
const MODE_FADE_MS: f32 = 220.0;
/// Lyrics mode (560 wide): the player's width on the left.
const PLAYER_W: f32 = 290.0;

/// Shared between the App (writer) and the MediaModule (reader).
#[derive(Default)]
pub struct MediaState {
    pub snapshot: Option<MediaSnapshot>,
    /// Bumped whenever the cover changes, so cached bitmaps can tell.
    pub art_id: u64,
    /// The track lyrics were last requested for (`None` = no session).
    track: Option<TrackKey>,
    /// Lyrics for `track`, once the worker has found some, as shown
    /// (in Traditional characters when `traditional` is on).
    pub lyrics: Option<LyricsBody>,
    /// The lyrics as found, so switching `traditional` off brings them back.
    raw_lyrics: Option<LyricsBody>,
    /// User setting (config `lyrics_traditional`).
    traditional: bool,
    /// Bumped whenever the track key or the lyrics change (what the
    /// Compact width depends on), so cached widths can tell.
    pub content_rev: u64,
    /// The one lyrics switch (config `show_lyrics`, the player's button):
    /// lyrics in the resting pill and the wide lyrics page in the player.
    pub show_lyrics: bool,
    /// Set by the App each frame: playing, or paused within the grace period.
    pub music_active: bool,
    /// The resting lyrics pill's width so far this song (it only grows).
    pub pill_floor: f32,
    /// While the progress bar is being dragged: the position under the cursor (ms).
    scrub: Option<u64>,
}

/// The rows the lyrics page shows. `current` is the lit row: the line
/// being sung. Before the first line and in gaps nothing is lit and the
/// next line waits in the row the current one would take.
///
/// The last change (a new line, or a gap) animates over `LYRIC_SCROLL_MS`:
/// `progress` goes 0 -> 1. When `shifted`, the rows scroll up one (they
/// start a row lower and `above` leaves over the top); `was` is the row
/// that was lit before the change, which fades back.
#[derive(Debug, Default, PartialEq)]
pub struct LyricRows<'a> {
    pub rows: Vec<&'a str>,
    pub current: Option<usize>,
    /// The row the current line takes (or the next line waits in).
    pub focus: usize,
    pub above: Option<&'a str>,
    pub shifted: bool,
    pub was: Option<usize>,
    pub progress: f32,
}

/// Scroll and highlight animation after each lyrics change.
pub const LYRIC_SCROLL_MS: u64 = 360;

/// Lyrics lookup key for a snapshot; duration from the timeline end.
pub fn track_key(s: &MediaSnapshot) -> TrackKey {
    TrackKey {
        artist: s.artist.clone(),
        title: s.title.clone(),
        album: s.album.clone(),
        duration_s: s.timeline.end_ms.filter(|&e| e > 0).map(|e| e / 1000),
    }
}

impl MediaState {
    /// Take the latest snapshot from the worker (`None` = no session).
    /// Returns the key to look up when it changed: on a new track (artist or
    /// title) the old lyrics are dropped; when only the album or duration
    /// changed (e.g. the duration arrives late) the lyrics stay up while the
    /// better key is looked up again.
    pub fn apply(&mut self, snap: Option<MediaSnapshot>) -> Option<TrackKey> {
        let old = self.snapshot.as_ref().and_then(|s| s.art.as_ref());
        if old != snap.as_ref().and_then(|s| s.art.as_ref()) {
            self.art_id += 1;
        }
        let key = snap.as_ref().map(track_key);
        self.snapshot = snap;
        if !self.can_seek() {
            self.scrub = None;
        }
        if key == self.track {
            return None;
        }
        let same_song = matches!(
            (&self.track, &key),
            (Some(a), Some(b)) if a.artist == b.artist && a.title == b.title
        );
        if !same_song {
            self.lyrics = None;
            self.raw_lyrics = None;
            self.pill_floor = 0.0;
        }
        self.track = key;
        self.content_rev += 1;
        self.track.clone()
    }

    /// Store a lookup result if it is for the current track; returns whether it was taken.
    pub fn accept_lyrics(&mut self, key: TrackKey, body: Option<LyricsBody>) -> bool {
        if self.track.as_ref() != Some(&key) {
            return false;
        }
        self.raw_lyrics = body;
        self.refresh_lyrics();
        true
    }

    pub fn traditional(&self) -> bool {
        self.traditional
    }

    /// Show Chinese lyrics in Traditional characters, or as found.
    pub fn set_traditional(&mut self, on: bool) {
        self.traditional = on;
        self.refresh_lyrics();
    }

    fn refresh_lyrics(&mut self) {
        self.lyrics = match &self.raw_lyrics {
            Some(b) if self.traditional => Some(lyrics::traditional_body(b)),
            other => other.clone(),
        };
        self.content_rev += 1;
    }

    /// The current synced lyric line, if it has text.
    fn synced_line(&self, now_ms: u64) -> Option<&str> {
        let Some(LyricsBody::Synced(l)) = &self.lyrics else { return None };
        let pos = self.snapshot.as_ref()?.timeline.current(now_ms);
        l.line_at(pos).map(|l| l.text.as_str()).filter(|t| !t.is_empty())
    }

    /// The track lyrics were last requested for (for re-requesting after opt-in).
    pub fn track(&self) -> Option<&TrackKey> {
        self.track.as_ref()
    }

    /// Whether the resting Compact pill shows lyrics (else the clock does):
    /// switched on, music active, and synced lyrics with some text.
    pub fn lyrics_at_rest(&self) -> bool {
        self.show_lyrics
            && self.music_active
            && self.snapshot.is_some()
            && matches!(&self.lyrics, Some(LyricsBody::Synced(l)) if l.lines.iter().any(|l| !l.text.trim().is_empty()))
    }

    /// Up to `max` rows for the lyrics page at `now_ms`: synced lyrics
    /// around the current line (one line above it), plain lyrics from the
    /// top. Blank lines are left out.
    pub fn lyric_rows(&self, now_ms: u64, max: usize) -> LyricRows<'_> {
        let Some(snap) = self.snapshot.as_ref() else { return LyricRows::default() };
        match &self.lyrics {
            Some(LyricsBody::Synced(l)) => {
                let lines: Vec<_> = l.lines.iter().map(|l| (l.time_ms, l.text.trim())).filter(|(_, t)| !t.is_empty()).collect();
                if lines.is_empty() {
                    return LyricRows::default();
                }
                // The focus row's line and whether it is being sung, at `pos`.
                let focus_at = |pos: u64| {
                    let started = lines.partition_point(|&(t, _)| t <= pos);
                    let singing = l.line_at(pos).is_some_and(|l| !l.text.trim().is_empty());
                    (if singing { started - 1 } else { started.min(lines.len() - 1) }, singing)
                };
                let pos = snap.timeline.current(now_ms);
                let (focus, singing) = focus_at(pos);
                let start = focus.saturating_sub(1);
                let rows = lines[start..(start + max).min(lines.len())].iter().map(|&(_, t)| t).collect();
                let mut out = LyricRows {
                    rows,
                    current: singing.then_some(focus - start),
                    focus: focus - start,
                    above: start.checked_sub(1).map(|i| lines[i].1),
                    progress: 1.0,
                    ..LyricRows::default()
                };
                // The last change: the line (blank or not) that began last.
                if let Some(changed) = l.line_at(pos).map(|l| l.time_ms).filter(|&t| t > 0) {
                    let (was, was_singing) = focus_at(changed - 1);
                    out.shifted = was.saturating_sub(1) != start;
                    out.was = was.checked_sub(start).filter(|_| was_singing);
                    out.progress = ((pos - changed) as f32 / LYRIC_SCROLL_MS as f32).min(1.0);
                }
                out
            }
            Some(LyricsBody::Plain(p)) => LyricRows {
                rows: p.lines().map(str::trim).filter(|t| !t.is_empty()).take(max).collect(),
                progress: 1.0,
                ..LyricRows::default()
            },
            None => LyricRows::default(),
        }
    }

    /// How soon the lyrics (page or pill) need their next frame: every
    /// `LYRIC_FRAME_MS` while a change animates, right at the next change
    /// when it is under the usual 100 ms away, else `None` (the usual cadence).
    pub fn lyrics_frame_ms(&self, now_ms: u64) -> Option<u32> {
        let (true, Some(LyricsBody::Synced(l)), Some(snap)) = (self.show_lyrics, &self.lyrics, &self.snapshot) else { return None };
        let pos = snap.timeline.current(now_ms);
        let since = l.line_at(pos).filter(|l| l.time_ms > 0).map(|l| pos - l.time_ms);
        // The page scrolls; the resting pill cross-fades its line.
        if since.is_some_and(|d| d < LYRIC_SCROLL_MS.max(LINE_IN_MS)) {
            return Some(LYRIC_FRAME_MS);
        }
        let next = l.lines.get(l.lines.partition_point(|l| l.time_ms <= pos))?;
        let until = next.time_ms - pos;
        (until < 100).then(|| (until as u32).max(LYRIC_FRAME_MS))
    }

    /// The player's lyrics button: every lyric on show, or none.
    pub fn toggle_lyrics(&mut self) {
        self.show_lyrics = !self.show_lyrics;
    }

    /// Equalizer cue for the clock: accent and play state, while music is active.
    pub fn cue(&self) -> Option<([f32; 3], bool)> {
        if !self.music_active || self.snapshot.is_none() {
            return None;
        }
        let a = self.accent();
        Some(([a.r, a.g, a.b], self.playing()))
    }

    pub fn has_session(&self) -> bool {
        self.snapshot.is_some()
    }

    pub fn playing(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|s| s.playing)
    }

    /// Flip play/pause immediately (before the worker confirms), keeping the
    /// position where it is now.
    pub fn toggle_optimistic(&mut self, now_ms: u64) {
        let Some(s) = self.snapshot.as_mut() else { return };
        let t = &mut s.timeline;
        t.position_ms = t.current(now_ms);
        t.updated_at_ms = now_ms;
        s.playing = !s.playing;
        t.playing = s.playing;
    }

    /// The app allows seeking and the track has a length to map the bar onto.
    pub fn can_seek(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|s| s.seekable && s.timeline.end_ms.is_some_and(|e| e > 0))
    }

    fn end_ms(&self) -> Option<u64> {
        self.snapshot.as_ref()?.timeline.end_ms.filter(|&e| e > 0)
    }

    /// Start dragging the bar at fraction `k` of the track; false (and no
    /// drag) when the app does not allow seeking.
    pub fn begin_scrub(&mut self, k: f32) -> bool {
        if !self.can_seek() {
            return false;
        }
        self.scrub = Some(0);
        self.move_scrub(k);
        true
    }

    /// The cursor moved to fraction `k` (clamped to the track).
    pub fn move_scrub(&mut self, k: f32) {
        let (Some(_), Some(end)) = (self.scrub, self.end_ms()) else { return };
        self.scrub = Some(position_of(k, end));
    }

    /// Let go: returns where to seek, with the timeline already moved there.
    pub fn end_scrub(&mut self, now_ms: u64) -> Option<u64> {
        let pos = self.scrub.take()?;
        self.seek_optimistic(pos, now_ms);
        Some(pos)
    }

    pub fn cancel_scrub(&mut self) {
        self.scrub = None;
    }

    pub fn scrubbing(&self) -> bool {
        self.scrub.is_some()
    }

    /// Move the timeline to `pos_ms` (clamped to the end) right away, before
    /// the worker confirms.
    pub fn seek_optimistic(&mut self, pos_ms: u64, now_ms: u64) {
        let Some(s) = self.snapshot.as_mut() else { return };
        let t = &mut s.timeline;
        t.position_ms = t.end_ms.map_or(pos_ms, |e| pos_ms.min(e));
        t.updated_at_ms = now_ms;
    }

    /// The position the bar shows: under the cursor while dragging, else the track's.
    pub fn shown_position(&self, now_ms: u64) -> Option<u64> {
        let tl = self.snapshot.as_ref()?.timeline;
        Some(self.scrub.unwrap_or_else(|| tl.current(now_ms)))
    }

    /// The line Compact shows: the current synced lyric, else the title.
    pub fn current_line(&self, now_ms: u64) -> Option<&str> {
        let title = self.snapshot.as_ref().map(|s| s.title.as_str())?;
        Some(self.synced_line(now_ms).unwrap_or(title))
    }

    fn accent(&self) -> Color {
        let c = self.snapshot.as_ref().and_then(|s| s.art.as_ref()).map_or(DEFAULT_ACCENT, |a| a.accent);
        Color { r: c[0], g: c[1], b: c[2], a: 1.0 }
    }
}

/// UI side of the lyrics worker: sends lookups, takes results.
pub struct LyricsLink {
    tx: Sender<TrackKey>,
    rx: Receiver<(TrackKey, Option<LyricsBody>)>,
    /// LRCLIB opt-in (config `online_lyrics`), shared with the worker so a
    /// lookup queued while online is never sent after the user opts out.
    online: Arc<AtomicBool>,
}

impl LyricsLink {
    pub fn new(hwnd: HWND, online: bool) -> Self {
        let online = Arc::new(AtomicBool::new(online));
        let (tx, rx) = lyrics::spawn_worker(hwnd, online.clone());
        LyricsLink { tx, rx, online }
    }

    pub fn online(&self) -> bool {
        self.online.load(Ordering::SeqCst)
    }

    pub fn set_online(&self, on: bool) {
        self.online.store(on, Ordering::SeqCst);
    }

    /// Queue a lookup; keys without an artist or title are skipped.
    pub fn request(&self, key: TrackKey) {
        if key.is_searchable() {
            let _ = self.tx.send(key);
        }
    }

    /// Take finished lookups into `st`; true if the current track's lyrics changed.
    pub fn receive(&self, st: &mut MediaState) -> bool {
        let mut changed = false;
        for (key, body) in self.rx.try_iter() {
            changed |= st.accept_lyrics(key, body);
        }
        changed
    }
}

/// How often to repaint while the media module owns the pill.
pub fn repaint_interval(state: IslandState, playing: bool) -> Option<u32> {
    match state {
        _ if !playing => None,
        IslandState::Compact => Some(100),
        IslandState::Expanded => Some(100),
        _ => None,
    }
}

/// Lyrics page frames while a change animates (about 60 fps).
pub const LYRIC_FRAME_MS: u32 = 16;

/// Compact content width for a line of `text_w` DIPs.
pub fn compact_width_for(text_w: f32) -> f32 {
    C_PAD_L + C_DISC + C_GAP + text_w.max(0.0) + C_TEXT_SLACK + C_GAP + BARS_W + C_PAD_R
}

/// Disc rotation (radians) at track position `pos_ms`.
pub fn disc_angle(pos_ms: u64) -> f32 {
    (pos_ms % DISC_PERIOD_MS) as f32 / DISC_PERIOD_MS as f32 * std::f32::consts::TAU
}

/// A small spinning record: dark disc with a groove, an accent label and a
/// light glint that turns with the music.
fn draw_disc(ctx: &mut DrawCtx, cx: f32, cy: f32, accent: Color, angle: f32) {
    let circle = |ctx: &mut DrawCtx, rad: f32, c: Color, a: f32| {
        ctx.fill_pill(rect(cx - rad, cy - rad, 2.0 * rad, 2.0 * rad), rad, c, a);
    };
    let rad = C_DISC / 2.0;
    circle(ctx, rad, rgb(0x26262C, 1.0), 1.0);
    let g = rad - 3.0;
    ctx.stroke_pill(rect(cx - g, cy - g, 2.0 * g, 2.0 * g), g, 0.8, rgb(0xFFFFFF, 0.12), 1.0);
    circle(ctx, 3.6, accent, 1.0);
    circle(ctx, 1.1, rgb(0x050507, 1.0), 1.0);
    // Glint on the grooves, turning with the track.
    let (s, c) = angle.sin_cos();
    let (gx, gy) = (cx + c * (rad - 2.2), cy + s * (rad - 2.2));
    ctx.fill_pill(rect(gx - 1.4, gy - 1.4, 2.8, 2.8), 1.4, rgb(0xFFFFFF, 0.75), 1.0);
}

/// The resting lyrics pill's width for a line needing `needed` (pill width,
/// chrome included), so it changes less often: at least `LYRIC_PILL_MIN`,
/// longer lines in `LYRIC_PILL_STEP` steps, and never below `floor` (the
/// widest so far this song). Capped at the widest Compact pill.
pub fn lyric_pill_width(needed: f32, floor: f32) -> f32 {
    let stepped = LYRIC_PILL_MIN + ((needed - LYRIC_PILL_MIN) / LYRIC_PILL_STEP).ceil().max(0.0) * LYRIC_PILL_STEP;
    stepped.max(floor).min(crate::layout::COMPACT_MAX_W)
}

/// Where the Compact line goes inside the content rect `r`: between the
/// note and the bars, the same distance from either end.
pub fn compact_text_rect(r: Rect) -> Rect {
    Rect {
        left: r.left + C_PAD_L + C_DISC + C_GAP,
        top: r.top,
        right: r.right - C_PAD_R - BARS_W - C_GAP,
        bottom: r.bottom,
    }
}

/// `m:ss`, or `h:mm:ss` from one hour.
pub fn fmt_time(ms: u64) -> String {
    let s = ms / 1000;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// Equalizer bar heights at `t_ms`: one wave running left to right while
/// playing (neighbours rise and fall together, a slow swell on top), a
/// fixed low shape while paused.
pub fn bar_heights(t_ms: u64, playing: bool) -> [f32; BARS] {
    if !playing {
        return BARS_PAUSED;
    }
    let t = (t_ms % 600_000) as f32 / 1000.0;
    let swell = 0.78 + 0.22 * (0.9 * t).sin();
    std::array::from_fn(|i| {
        let i = i as f32;
        let k = 0.5 + 0.5 * swell * (0.72 * (4.4 * t - 0.8 * i).sin() + 0.28 * (2.1 * t - 0.4 * i + 1.3).sin());
        BAR_MIN + (BAR_MAX - BAR_MIN) * k.clamp(0.0, 1.0)
    })
}

/// The Expanded content width: wider in lyrics mode.
fn expanded_width(lyrics_mode: bool) -> f32 {
    if lyrics_mode { PANEL_W } else { target_size(IslandState::Expanded, 0.0).0 }
}

/// The Expanded content area in window DIPs (as laid out by the scene).
fn content_area(lyrics_mode: bool) -> Rect {
    let w = expanded_width(lyrics_mode);
    rect((WINDOW_W - w) / 2.0, 0.0, w, EXPANDED_CONTENT_H)
}

/// The player part of the content area `r`: all of it, or the left part in
/// lyrics mode (the lyrics take the rest).
fn player_of(r: Rect, lyrics_mode: bool) -> Rect {
    if lyrics_mode { Rect { right: r.left + PLAYER_W, ..r } } else { r }
}

/// The player in window DIPs, where clicks land.
fn player_area(lyrics_mode: bool) -> Rect {
    player_of(content_area(lyrics_mode), lyrics_mode)
}

/// Transport buttons: command and hit rect, in `area`'s coordinates.
pub fn buttons(area: Rect) -> [(MediaCommand, Rect); 3] {
    let cx = (area.left + area.right) / 2.0;
    let cy = area.top + CONTROLS_Y;
    let (w, h) = CONTROL_HIT;
    let hit = |x: f32| rect(x - w / 2.0, cy - h / 2.0, w, h);
    [
        (MediaCommand::Prev, hit(cx - CONTROL_DX)),
        (MediaCommand::PlayPause, hit(cx)),
        (MediaCommand::Next, hit(cx + CONTROL_DX)),
    ]
}

/// The progress bar in `area`'s coordinates: (left, right, centre y).
/// Between the elapsed and total time labels.
pub fn progress_track(area: Rect) -> (f32, f32, f32) {
    let left = area.left + PAD + TIME_W + 8.0;
    let right = area.right - PAD - TIME_W - 8.0;
    (left, right, area.top + PROGRESS_Y)
}

/// Where along the bar `x` is (0..=1, clamped).
pub fn fraction_at(area: Rect, x: f32) -> f32 {
    let (l, r, _) = progress_track(area);
    ((x - l) / (r - l)).clamp(0.0, 1.0)
}

/// The track position (ms) at fraction `k` of a track `end_ms` long (clamped).
pub fn position_of(k: f32, end_ms: u64) -> u64 {
    (k.clamp(0.0, 1.0) as f64 * end_ms as f64).round() as u64
}

/// The bar's grab area: a little past its ends, above the transport buttons.
pub fn on_progress(area: Rect, p: Point) -> bool {
    let (l, r, cy) = progress_track(area);
    p.x >= l - PROGRESS_GRAB_X
        && p.x <= r + PROGRESS_GRAB_X
        && p.y >= cy - PROGRESS_GRAB_UP
        && p.y < cy + PROGRESS_GRAB_DOWN
}

/// The lyrics on/off chip, right of the transport row.
pub fn lyrics_button(area: Rect) -> Rect {
    let (w, h) = (30.0, 28.0);
    rect(area.right - PAD - w, area.top + CONTROLS_Y - h / 2.0, w, h)
}

pub fn on_lyrics_button(area: Rect, p: Point) -> bool {
    let r = lyrics_button(area);
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

/// The equalizer bars in text white, left edge at `x`, centred on `cy`.
pub fn draw_bars(ctx: &mut DrawCtx, x: f32, cy: f32, playing: bool) {
    for (i, h) in bar_heights(mono_ms(), playing).into_iter().enumerate() {
        let bx = x + i as f32 * (BAR_W + BAR_GAP);
        ctx.fill_pill(rect(bx, cy - h / 2.0, BAR_W, h), BAR_W / 2.0, WHITE, 1.0);
    }
}

/// Room left for the small clock at the top right of the title row.
const JUMP_CLOCK_W: f32 = 44.0;

/// The cover, or the title and artist rows: a click there jumps to the
/// app that plays.
pub fn on_jump(area: Rect, p: Point) -> bool {
    let inside = |r: Rect| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom;
    let cover = rect(area.left + PAD, area.top + PAD, COVER, COVER);
    let text = Rect { left: area.left + TEXT_X, top: area.top + 16.0, right: area.right - PAD - JUMP_CLOCK_W, bottom: area.top + 57.0 };
    inside(cover) || inside(text)
}

pub fn button_at(area: Rect, p: Point) -> Option<MediaCommand> {
    buttons(area)
        .into_iter()
        .find(|(_, r)| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom)
        .map(|(c, _)| c)
}

/// Compact lyrics: the old line fades out while the new one fades in.
const LINE_OUT_MS: u64 = 450;
const LINE_IN_MS: u64 = 700;

/// The resting pill's line and the one before it, for the cross-fade.
#[derive(Default)]
struct LineFade {
    prev: String,
    cur: String,
    /// When `cur` replaced `prev` (None: nothing to fade).
    at: Option<u64>,
}

impl LineFade {
    fn update(&mut self, line: &str, now_ms: u64) {
        if line == self.cur {
            return;
        }
        let first = self.cur.is_empty() && self.at.is_none();
        self.prev = std::mem::replace(&mut self.cur, line.to_string());
        self.at = (!first).then_some(now_ms);
    }

    /// (old line, new line) alpha at `now_ms`; the new one eases in.
    fn alphas(&self, now_ms: u64) -> (f32, f32) {
        let Some(at) = self.at else { return (0.0, 1.0) };
        let t = now_ms.saturating_sub(at);
        let out = 1.0 - (t as f32 / LINE_OUT_MS as f32).min(1.0);
        let k = (t as f32 / LINE_IN_MS as f32).min(1.0);
        (out, 1.0 - (1.0 - k) * (1.0 - k))
    }
}

pub struct MediaModule {
    state: Rc<RefCell<MediaState>>,
    cmds: Sender<MediaCommand>,
    /// Cover bitmap and the `art_id` it was made from.
    cover: RefCell<Option<(Bitmap, u64)>>,
    /// Compact width and the line it was measured for.
    width: RefCell<Option<(f32, String)>>,
    /// When the lyrics button was last clicked: the new layout fades in.
    mode_at: Option<u64>,
    line: RefCell<LineFade>,
}

impl MediaModule {
    pub fn new(state: Rc<RefCell<MediaState>>, cmds: Sender<MediaCommand>) -> Self {
        MediaModule { state, cmds, cover: RefCell::new(None), width: RefCell::new(None), mode_at: None, line: RefCell::new(LineFade::default()) }
    }

    /// Where the player's controls are, in window DIPs.
    fn player(&self) -> Rect {
        player_area(self.state.borrow().show_lyrics)
    }

    /// Draw the cover into `r`; false when there is no art to draw.
    fn draw_cover(&self, ctx: &mut DrawCtx, st: &MediaState, r: Rect, radius: f32) -> bool {
        let Some(art) = st.snapshot.as_ref().and_then(|s| s.art.as_ref()) else { return false };
        let mut cache = self.cover.borrow_mut();
        let fresh = matches!(&*cache, Some((b, id)) if *id == st.art_id && b.is_valid(ctx));
        if !fresh {
            *cache = ctx.bitmap_from_bgra(&art.bgra, art.w, art.h).ok().map(|b| (b, st.art_id));
        }
        let Some((bmp, _)) = cache.as_ref() else { return false };
        ctx.image(bmp, r, radius);
        ctx.stroke_pill(r, radius, 1.0, HAIRLINE, 1.0);
        true
    }

    /// The lyrics column (lyrics mode), right of the player, inside `r`.
    fn draw_lyrics(ctx: &mut DrawCtx, st: &MediaState, r: Rect) {
        let (left, right) = (r.left + 6.0, r.right - PAD - 4.0);
        // A hairline between the player and the lyrics.
        ctx.fill_pill(rect(r.left - 0.5, r.top + 22.0, 1.0, r.bottom - r.top - 44.0), 0.5, HAIRLINE, 1.0);
        let lyric = st.lyric_rows(mono_ms(), LYRIC_ROWS);
        if lyric.rows.is_empty() {
            let mid = (r.top + r.bottom) / 2.0;
            ctx.text(crate::i18n::t("沒有歌詞", "No lyrics"), rect(left, mid - 10.0, right - left, 20.0), 12.0, WEIGHT_REGULAR, TERTIARY, Align::Center);
            return;
        }
        // The current line sits in the second row (one line of context
        // above). On a change the rows slide up one and the highlight
        // passes from the old line to the new one.
        let e = ease_out(lyric.progress);
        let lift = if lyric.shifted { (1.0 - e) * LYRIC_ROW_H } else { 0.0 };
        let row_at = |i: f32| rect(left, r.top + LYRIC_TOP + i * LYRIC_ROW_H + lift, right - left, LYRIC_ROW_H);
        if let Some(line) = lyric.above.filter(|_| lyric.shifted && e < 1.0) {
            ctx.text(line, row_at(-1.0), 12.0, WEIGHT_REGULAR, fade(TERTIARY, 1.0 - e), Align::Left);
        }
        let focus = lyric.focus;
        let last = lyric.rows.len() - 1;
        for (i, line) in lyric.rows.iter().enumerate() {
            let base = if i < focus || i > focus + 1 { TERTIARY } else { SECONDARY };
            let lit = if lyric.current == Some(i) {
                e
            } else if lyric.was == Some(i) {
                1.0 - e
            } else {
                0.0
            };
            let mut color = mix(base, WHITE, lit);
            // A row coming in at the bottom fades in as it slides up.
            if lyric.shifted && i == last && lyric.rows.len() == LYRIC_ROWS {
                color = fade(color, e);
            }
            let size = 12.0 + (2.0 * lit * 4.0).round() / 4.0;
            let weight = if lit > 0.5 { WEIGHT_SEMIBOLD } else { WEIGHT_REGULAR };
            ctx.text(line, row_at(i as f32), size, weight, color, Align::Left);
        }
    }

    /// Accent-tinted placeholder with a centred dot.
    fn draw_placeholder(ctx: &mut DrawCtx, r: Rect, radius: f32, accent: Color, dot: f32) {
        ctx.fill_pill(r, radius, accent, 0.22);
        let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        ctx.fill_pill(rect(cx - dot / 2.0, cy - dot / 2.0, dot, dot), dot / 2.0, accent, 1.0);
    }
}

/// Ease-out cubic: quick start, soft landing.
fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// `a` towards `b` by `k` (0..=1), alpha included.
fn mix(a: Color, b: Color, k: f32) -> Color {
    let l = |x: f32, y: f32| x + (y - x) * k;
    Color { r: l(a.r, b.r), g: l(a.g, b.g), b: l(a.b, b.b), a: l(a.a, b.a) }
}

/// `c` at `k` of its alpha.
fn fade(c: Color, k: f32) -> Color {
    Color { a: c.a * k, ..c }
}

/// A text block: three lines, the last one shorter.
fn draw_lyrics_glyph(ctx: &mut DrawCtx, cx: f32, cy: f32, c: Color) {
    for (i, w) in [9.0, 9.0, 5.5].into_iter().enumerate() {
        let y = cy - 4.0 + i as f32 * 3.5;
        ctx.fill_pill(rect(cx - 4.5, y - 0.75, w, 1.5), 0.75, c, 1.0);
    }
}

fn draw_play(ctx: &mut DrawCtx, cx: f32, cy: f32) {
    ctx.fill_polygon(&[(cx - 4.0, cy - 6.2), (cx + 6.2, cy), (cx - 4.0, cy + 6.2)], 1.3, WHITE, 1.0);
}

fn draw_pause(ctx: &mut DrawCtx, cx: f32, cy: f32) {
    for x in [cx - 6.0, cx + 2.0] {
        ctx.fill_pill(rect(x, cy - 7.5, 4.0, 15.0), 1.6, WHITE, 1.0);
    }
}

/// ▶| (dir = 1) or |◀ (dir = -1).
fn draw_skip(ctx: &mut DrawCtx, cx: f32, cy: f32, dir: f32) {
    let x = |dx: f32| cx + dir * dx;
    ctx.fill_polygon(&[(x(-5.5), cy - 5.0), (x(2.5), cy), (x(-5.5), cy + 5.0)], 1.1, WHITE, 1.0);
    let bar = if dir > 0.0 { x(4.2) } else { x(4.2) - 2.4 };
    ctx.fill_pill(rect(bar, cy - 6.2, 2.4, 12.4), 1.2, WHITE, 1.0);
}

impl Module for MediaModule {
    fn id(&self) -> &'static str {
        "media"
    }

    fn tick(&mut self, _now: Instant) -> bool {
        false // repaints are driven by the App's media timer
    }

    fn priority(&self) -> Option<u8> {
        self.state.borrow().has_session().then_some(10)
    }

    /// At rest the pill shows lyrics only; otherwise the clock takes it.
    fn rests_compact(&self) -> bool {
        self.state.borrow().lyrics_at_rest()
    }

    /// Fits the line on show (measured once per line); lyrics at rest get a
    /// steadier width that only grows within a song. Past the widest pill
    /// the line is ellipsized.
    fn compact_width(&self, ctx: &mut DrawCtx) -> f32 {
        let mut st = self.state.borrow_mut();
        let line = st.current_line(mono_ms()).unwrap_or("");
        let mut cache = self.width.borrow_mut();
        let fresh = matches!(cache.as_ref(), Some((_, l)) if l == line);
        if !fresh {
            *cache = Some((compact_width_for(ctx.measure(line, C_TEXT, WEIGHT_MEDIUM)), line.to_string()));
        }
        let needed = cache.as_ref().map_or(0.0, |(w, _)| *w);
        // Lyrics at rest: a steadier pill (see `lyric_pill_width`).
        if st.lyrics_at_rest() {
            st.pill_floor = lyric_pill_width(needed, st.pill_floor);
            return st.pill_floor;
        }
        needed
    }

    fn draw_compact(&self, ctx: &mut DrawCtx, r: Rect) {
        let st = self.state.borrow();
        let Some(snap) = st.snapshot.as_ref() else { return };
        let accent = st.accent();
        let cy = (r.top + r.bottom) / 2.0;

        let pos = snap.timeline.current(mono_ms());
        draw_disc(ctx, r.left + C_PAD_L + C_DISC / 2.0, cy, accent, disc_angle(pos));

        let text = compact_text_rect(r);
        let now = mono_ms();
        let mut f = self.line.borrow_mut();
        f.update(st.current_line(now).unwrap_or(""), now);
        let (old, new) = f.alphas(now);
        if old > 0.0 {
            ctx.text(&f.prev, text, C_TEXT, WEIGHT_MEDIUM, fade(WHITE, old), Align::Center);
        }
        ctx.text(&f.cur, text, C_TEXT, WEIGHT_MEDIUM, fade(WHITE, new), Align::Center);

        draw_bars(ctx, r.right - C_PAD_R - BARS_W, cy, snap.playing);
    }

    fn draw_expanded(&self, ctx: &mut DrawCtx, area: Rect) {
        let st = self.state.borrow();
        let Some(snap) = st.snapshot.as_ref() else { return };
        let accent = st.accent();
        let r = player_of(area, st.show_lyrics);
        let fade = self.mode_at.map_or(1.0, |t| (mono_ms().saturating_sub(t) as f32 / MODE_FADE_MS).min(1.0));
        if fade < 1.0 {
            ctx.push_opacity(fade);
        }
        if st.show_lyrics {
            Self::draw_lyrics(ctx, &st, Rect { left: r.right, ..area });
        }
        let (x0, y0) = (r.left, r.top);
        let right = r.right - PAD;

        let cover = rect(x0 + PAD, y0 + PAD, COVER, COVER);
        if !self.draw_cover(ctx, &st, cover, COVER_R) {
            Self::draw_placeholder(ctx, cover, COVER_R, accent, 14.0);
        }

        // Small clock, top-right, sharing the title's centre line.
        let t = unsafe { GetLocalTime() };
        let clock = format!("{:02}:{:02}", t.wHour, t.wMinute);
        let clock_w = ctx.measure(&clock, 11.0, WEIGHT_MEDIUM);
        ctx.text(&clock, rect(right - clock_w - 2.0, y0 + 18.0, clock_w + 2.0, 18.0), 11.0, WEIGHT_MEDIUM, SECONDARY, Align::Right);

        let tx = x0 + TEXT_X;
        let title = Rect { left: tx, top: y0 + 16.0, right: right - clock_w - 12.0, bottom: y0 + 38.0 };
        ctx.text(&snap.title, title, 15.0, WEIGHT_SEMIBOLD, WHITE, Align::Left);
        ctx.text(&snap.artist, rect(tx, y0 + 39.0, right - tx, 18.0), 12.0, WEIGHT_REGULAR, SECONDARY, Align::Left);
        ctx.text(&snap.album, rect(tx, y0 + 58.0, right - tx, 18.0), 12.0, WEIGHT_REGULAR, TERTIARY, Align::Left);

        if let Some(end) = snap.timeline.end_ms.filter(|&e| e > 0) {
            let pos = st.shown_position(mono_ms()).unwrap_or(0).min(end);
            let (bl, br, cy) = progress_track(r);
            let left = rect(x0 + PAD, cy - 8.0, TIME_W, 16.0);
            let total = rect(right - TIME_W, cy - 8.0, TIME_W, 16.0);
            let time_color = if st.scrubbing() { WHITE } else { SECONDARY };
            ctx.text(&fmt_time(pos), left, 11.0, WEIGHT_MEDIUM, time_color, Align::Right);
            ctx.text(&fmt_time(end), total, 11.0, WEIGHT_MEDIUM, SECONDARY, Align::Left);
            ctx.fill_pill(rect(bl, cy - 2.0, br - bl, 4.0), 2.0, TRACK, 1.0);
            let k = pos as f32 / end as f32;
            if k > 0.0 {
                ctx.fill_pill(rect(bl, cy - 2.0, ((br - bl) * k).max(4.0), 4.0), 2.0, accent, 1.0);
            }
            // A knob only where the bar can be dragged.
            if st.can_seek() {
                let kr = if st.scrubbing() { KNOB_R_DRAG } else { KNOB_R };
                let kx = bl + (br - bl) * k;
                ctx.fill_pill(rect(kx - kr, cy - kr, 2.0 * kr, 2.0 * kr), kr, WHITE, 1.0);
            }
        }

        let [prev_b, play_b, next_b] = buttons(r).map(|(_, b)| b);
        let mid = |b: Rect| ((b.left + b.right) / 2.0, (b.top + b.bottom) / 2.0);
        let (prev, play, next) = (mid(prev_b), mid(play_b), mid(next_b));
        ctx.pressable(prev_b, |ctx| draw_skip(ctx, prev.0, prev.1, -1.0));
        ctx.pressable(play_b, |ctx| {
            if snap.playing {
                draw_pause(ctx, play.0, play.1);
            } else {
                draw_play(ctx, play.0 + 1.0, play.1);
            }
        });
        ctx.pressable(next_b, |ctx| draw_skip(ctx, next.0, next.1, 1.0));

        // Lyrics button: lit (accent tint, white glyph) while lyrics are on.
        let b = lyrics_button(r);
        let (cx, cy) = ((b.left + b.right) / 2.0, (b.top + b.bottom) / 2.0);
        let chip = rect(cx - 12.0, cy - 9.0, 24.0, 18.0);
        ctx.pressable(b, |ctx| {
            let glyph = if st.show_lyrics {
                ctx.fill_pill(chip, 6.0, accent, 0.28);
                WHITE
            } else {
                ctx.stroke_pill(chip, 6.0, 1.0, TRACK, 1.0);
                TERTIARY
            };
            draw_lyrics_glyph(ctx, cx, cy, glyph);
        });
        if fade < 1.0 {
            ctx.pop();
        }
    }

    /// A red eighth note: tilted head, stem, and a curved flag.
    fn icon_hue(&self) -> Color {
        NOTE_RED
    }

    fn draw_icon(&self, ctx: &mut DrawCtx, r: Rect, color: Color) {
        let c = color;
        let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        // Head: a slightly wide oval, bottom left.
        ctx.fill_pill(rect(cx - 5.4, cy + 2.4, 6.4, 4.8), 2.4, c, 1.0);
        // Stem from the head's right edge.
        ctx.fill_pill(rect(cx - 0.2, cy - 7.0, 1.6, 11.6), 0.7, c, 1.0);
        // Flag: sweeps right and down from the top of the stem.
        ctx.fill_polygon(
            &[(cx + 1.2, cy - 7.0), (cx + 4.2, cy - 4.4), (cx + 5.6, cy - 1.6), (cx + 4.8, cy + 1.2), (cx + 4.3, cy - 1.2), (cx + 3.0, cy - 3.0), (cx + 1.2, cy - 3.8)],
            0.6,
            c,
            1.0,
        );
    }

    fn expanded_width(&self) -> f32 {
        expanded_width(self.state.borrow().show_lyrics)
    }

    fn on_click(&mut self, p: Point) -> bool {
        let area = self.player();
        if on_lyrics_button(area, p) {
            self.state.borrow_mut().toggle_lyrics();
            self.mode_at = Some(mono_ms());
            return true;
        }
        let Some(cmd) = button_at(area, p) else {
            if !on_jump(area, p) {
                return false;
            }
            let st = self.state.borrow();
            let Some(snap) = st.snapshot.as_ref() else { return false };
            crate::jump_win::spawn(snap.app_id.clone(), snap.title.clone());
            return true;
        };
        if !self.state.borrow().has_session() {
            return false;
        }
        if cmd == MediaCommand::PlayPause {
            self.state.borrow_mut().toggle_optimistic(mono_ms());
        }
        let _ = self.cmds.send(cmd);
        true
    }

    /// Press on a seekable progress bar starts a drag (the bar follows at once).
    fn on_press(&mut self, p: Point) -> bool {
        let area = player_area(false);
        on_progress(area, p) && self.state.borrow_mut().begin_scrub(fraction_at(area, p.x))
    }

    fn on_drag(&mut self, p: Point) {
        let area = self.player();
        self.state.borrow_mut().move_scrub(fraction_at(area, p.x));
    }

    fn on_release(&mut self, p: Point) {
        let area = self.player();
        let mut st = self.state.borrow_mut();
        st.move_scrub(fraction_at(area, p.x));
        if let Some(ms) = st.end_scrub(mono_ms()) {
            let _ = self.cmds.send(MediaCommand::Seek(ms));
        }
    }

    fn cancel_drag(&mut self) {
        self.state.borrow_mut().cancel_scrub();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::Art;
    use crate::timeline::Timeline;

    fn snap(playing: bool, art: Option<u8>) -> MediaSnapshot {
        MediaSnapshot {
            title: "Song".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            app_id: "Spotify.exe".into(),
            playing,
            timeline: Timeline { position_ms: 10_000, end_ms: Some(200_000), updated_at_ms: 1_000, playing },
            art: art.map(|v| Art { bgra: vec![v; 16], w: 2, h: 2, accent: [0.5; 3] }),
            seekable: false,
        }
    }

    #[test]
    fn repaint_cadence() {
        assert_eq!(repaint_interval(IslandState::Compact, true), Some(100));
        assert_eq!(repaint_interval(IslandState::Expanded, true), Some(100));
        assert_eq!(repaint_interval(IslandState::Expanded, false), None);
        assert_eq!(repaint_interval(IslandState::Compact, false), None);
        assert_eq!(repaint_interval(IslandState::Minimal, true), None);
        assert_eq!(repaint_interval(IslandState::Hidden, true), None);
    }

    #[test]
    fn compact_width_adds_disc_bars_and_padding() {
        let chrome = C_PAD_L + C_DISC + C_GAP + C_TEXT_SLACK + C_GAP + BARS_W + C_PAD_R;
        assert_eq!(compact_width_for(0.0), chrome);
        // The disc and the bars take the same room, so a line centred
        // between them is centred in the pill.
        assert_eq!(C_PAD_L + C_DISC, C_PAD_R + BARS_W);
        assert!(C_DISC >= 18.0);
        let r = rect(100.0, 0.0, 240.0, 32.0);
        let t = compact_text_rect(r);
        assert_eq!(t.left - r.left, r.right - t.right);
        assert!((compact_width_for(100.0) - (chrome + 100.0)).abs() < 1e-3);
        // Layout clamps: a short title still gets the minimum width.
        assert_eq!(target_size(IslandState::Compact, compact_width_for(0.0)).0, crate::layout::COMPACT_MIN_W.max(compact_width_for(0.0)));
        assert_eq!(target_size(IslandState::Compact, compact_width_for(900.0)).0, crate::layout::COMPACT_MAX_W);
    }

    #[test]
    fn a_measured_line_fits_its_pill_with_room_to_spare() {
        // Sized to exactly the measured width, DirectWrite's rounding can
        // still trim the last glyph to an ellipsis; leave some slack.
        for w in [0.0, 37.5, 180.0, 233.3, 400.0] {
            let r = rect(0.0, 0.0, compact_width_for(w), 32.0);
            let t = compact_text_rect(r);
            assert!(t.right - t.left >= w + 4.0, "w={w}: {}", t.right - t.left);
        }
    }

    #[test]
    fn disc_turns_with_the_track_position() {
        assert_eq!(disc_angle(0), 0.0);
        let quarter = disc_angle(DISC_PERIOD_MS / 4);
        assert!((quarter - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
        // One full turn per period, wrapping back to the start.
        assert!(disc_angle(DISC_PERIOD_MS).abs() < 1e-4);
        assert!((disc_angle(DISC_PERIOD_MS + DISC_PERIOD_MS / 4) - quarter).abs() < 1e-4);
        assert!((2_000..=6_000).contains(&DISC_PERIOD_MS), "a calm spin");
    }

    #[test]
    fn content_rev_changes_only_with_track_or_lyrics() {
        let mut st = MediaState::default();
        let r0 = st.content_rev;
        let k = st.apply(Some(snap(true, None))).unwrap();
        let r1 = st.content_rev;
        assert_ne!(r1, r0, "new track");
        st.apply(Some(snap(false, Some(3))));
        assert_eq!(st.content_rev, r1, "play state / art only");
        assert!(st.accept_lyrics(k, synced("[00:01.00]a")));
        assert_ne!(st.content_rev, r1, "lyrics arrived");
        let r2 = st.content_rev;
        st.apply(Some(with_title("Next")));
        assert_ne!(st.content_rev, r2, "next track");
    }

    #[test]
    fn time_formatting() {
        assert_eq!(fmt_time(0), "0:00");
        assert_eq!(fmt_time(59_999), "0:59");
        assert_eq!(fmt_time(61_000), "1:01");
        assert_eq!(fmt_time(754_000), "12:34");
        assert_eq!(fmt_time(3_723_000), "1:02:03");
    }

    #[test]
    fn bars_move_smoothly_at_10fps() {
        // Each bar moves at most 2 DIP between 100ms frames.
        for t in (0..20_000).step_by(100) {
            let (a, b) = (bar_heights(t, true), bar_heights(t + 100, true));
            for i in 0..BARS {
                assert!((a[i] - b[i]).abs() <= 2.0, "t={t} bar {i}: {} -> {}", a[i], b[i]);
            }
        }
    }

    #[test]
    fn bars_static_when_paused_and_moving_in_range_when_playing() {
        assert_eq!(bar_heights(0, false), BARS_PAUSED);
        assert_eq!(bar_heights(123_456, false), BARS_PAUSED);
        let mut seen = Vec::new();
        for t in (0..4000).step_by(250) {
            let h = bar_heights(t, true);
            for v in h {
                assert!((BAR_MIN..=BAR_MAX).contains(&v), "{v}");
            }
            seen.push(h);
        }
        assert!(seen.windows(2).any(|w| w[0] != w[1]), "bars never move");
        // Neighbouring bars are out of phase.
        assert!(seen.iter().any(|h| h.windows(2).all(|p| p[0] != p[1])));
    }

    #[test]
    fn five_bars_fit_the_cue_slot() {
        assert_eq!(BARS, 5);
        assert_eq!(bar_heights(0, true).len(), 5);
        assert_eq!(BARS_W, 5.0 * BAR_W + 4.0 * BAR_GAP);
        // 2 DIP is 3 whole pixels at 150 %.
        assert_eq!((BAR_W, BAR_GAP), (2.0, 2.0));
        assert!(BARS_W <= 18.0, "fits the 18 DIP slot beside the time");
        assert_eq!((BAR_MIN, BAR_MAX), (3.0, 13.0));
        // Paused: symmetric, highest in the middle.
        assert_eq!(BARS_PAUSED, [4.0, 5.0, 7.0, 5.0, 4.0]);
    }

    #[test]
    fn bars_move_as_one_wave() {
        // Neighbours rise and fall together, so on average a bar is closer
        // to the one beside it than to the bar at the other end.
        let (mut near, mut far) = (0.0, 0.0);
        for t in (0..20_000).step_by(50) {
            let h = bar_heights(t, true);
            near += (h[0] - h[1]).abs();
            far += (h[0] - h[4]).abs();
        }
        assert!(near * 2.0 < far, "near {near} far {far}");
    }

    #[test]
    fn buttons_hit_test() {
        let area = player_area(false);
        let cx = (area.left + area.right) / 2.0;
        let y = CONTROLS_Y;
        let p = |x: f32, y: f32| Point { x, y };
        assert_eq!(button_at(area, p(cx, y)), Some(MediaCommand::PlayPause));
        assert_eq!(button_at(area, p(cx - CONTROL_DX, y + 10.0)), Some(MediaCommand::Prev));
        assert_eq!(button_at(area, p(cx + CONTROL_DX - 15.0, y)), Some(MediaCommand::Next));
        assert_eq!(button_at(area, p(cx, 30.0)), None);
        assert_eq!(button_at(area, p(area.left + 5.0, y)), None);
        // Hit rects do not overlap and stay inside the pill.
        let b = buttons(area);
        assert!(b[0].1.right <= b[1].1.left && b[1].1.right <= b[2].1.left);
        assert!(b.iter().all(|(_, r)| r.bottom <= area.bottom && r.top >= area.top));
    }

    #[test]
    fn apply_bumps_art_id_only_when_art_changes() {
        let mut st = MediaState::default();
        st.apply(Some(snap(true, Some(1))));
        let a = st.art_id;
        st.apply(Some(snap(false, Some(1))));
        assert_eq!(st.art_id, a, "same art, no bump");
        st.apply(Some(snap(false, Some(2))));
        assert!(st.art_id > a);
        let b = st.art_id;
        st.apply(None);
        assert!(!st.has_session());
        assert!(st.art_id > b);
    }

    #[test]
    fn optimistic_toggle_freezes_position_and_flips() {
        let mut st = MediaState::default();
        st.apply(Some(snap(true, None)));
        st.toggle_optimistic(4_000); // 3s after the update at 1s
        let s = st.snapshot.as_ref().unwrap();
        assert!(!s.playing && !s.timeline.playing);
        assert_eq!(s.timeline.current(9_000), 13_000);
        st.toggle_optimistic(9_000);
        let s = st.snapshot.as_ref().unwrap();
        assert!(s.playing && s.timeline.playing);
        assert_eq!(s.timeline.current(10_000), 14_000);
        // No session: nothing to toggle.
        let mut empty = MediaState::default();
        empty.toggle_optimistic(1);
        assert!(!empty.playing());
    }

    #[test]
    fn compact_line_cross_fades_on_change() {
        let mut f = LineFade::default();
        f.update("a", 0);
        assert_eq!(f.alphas(0), (0.0, 1.0), "the first line just shows");
        f.update("b", 1000);
        assert_eq!(f.prev, "a");
        assert_eq!(f.alphas(1000), (1.0, 0.0));
        let (p, c) = f.alphas(1000 + LINE_OUT_MS / 2);
        assert!(p > 0.0 && p < 1.0 && c > 0.0 && c < 1.0);
        assert_eq!(f.alphas(1000 + LINE_OUT_MS).0, 0.0, "old line gone");
        assert_eq!(f.alphas(1000 + LINE_IN_MS), (0.0, 1.0), "new line in");
        assert!(LINE_IN_MS > LINE_OUT_MS, "the old line leaves first");
        // The same line again changes nothing.
        f.update("b", 5000);
        assert_eq!(f.alphas(5000), (0.0, 1.0));
    }

    #[test]
    fn current_line_falls_back_to_title() {
        let mut st = MediaState::default();
        assert_eq!(st.current_line(0), None);
        st.apply(Some(snap(true, None)));
        assert_eq!(st.current_line(0), Some("Song"));
    }

    fn with_title(title: &str) -> MediaSnapshot {
        MediaSnapshot { title: title.into(), ..snap(true, None) }
    }

    fn synced(src: &str) -> Option<LyricsBody> {
        Some(LyricsBody::Synced(crate::lrc::parse_lrc(src)))
    }

    #[test]
    fn track_key_from_snapshot() {
        let k = track_key(&snap(true, None));
        assert_eq!((k.artist.as_str(), k.title.as_str(), k.album.as_str()), ("Artist", "Song", "Album"));
        assert_eq!(k.duration_s, Some(200));
        let mut s = snap(true, None);
        s.timeline.end_ms = Some(0);
        assert_eq!(track_key(&s).duration_s, None);
        s.timeline.end_ms = None;
        assert_eq!(track_key(&s).duration_s, None);
    }

    #[test]
    fn apply_requests_lyrics_only_on_track_change() {
        let mut st = MediaState::default();
        let k = st.apply(Some(snap(true, None))).expect("first track requests");
        assert_eq!(k.title, "Song");
        assert!(st.apply(Some(snap(false, Some(1)))).is_none(), "play state change is not a new track");
        assert!(st.accept_lyrics(k, synced("[00:01.00]a")));
        assert!(st.lyrics.is_some());
        let k2 = st.apply(Some(with_title("Next"))).expect("new track requests");
        assert_eq!(k2.title, "Next");
        assert!(st.lyrics.is_none(), "old lyrics cleared on track change");
        assert!(st.apply(None).is_none());
        assert!(st.lyrics.is_none());
        // The same track after a gap is a new request.
        assert!(st.apply(Some(with_title("Next"))).is_some());
    }

    #[test]
    fn apply_rerequests_when_album_or_duration_changes() {
        let mut st = MediaState::default();
        let mut s = snap(true, None);
        s.timeline.end_ms = None;
        let k = st.apply(Some(s.clone())).unwrap();
        assert_eq!(k.duration_s, None);
        assert!(st.accept_lyrics(k, synced("[00:01.00]a")));
        // Duration shows up later for the same artist and title.
        s.timeline.end_ms = Some(200_000);
        let k2 = st.apply(Some(s.clone())).expect("duration appeared: look up again");
        assert_eq!(k2.duration_s, Some(200));
        assert_eq!(st.track(), Some(&k2));
        assert!(st.lyrics.is_some(), "same song: keep showing lyrics meanwhile");
        assert!(st.apply(Some(s.clone())).is_none(), "unchanged: no new request");
        // Album changes.
        s.album = "Other album".into();
        let k3 = st.apply(Some(s.clone())).expect("album changed: look up again");
        assert_eq!(k3.album, "Other album");
        // The answer for the superseded key is ignored; the new one is taken.
        assert!(!st.accept_lyrics(k2, None));
        assert!(st.accept_lyrics(k3, synced("[00:01.00]b")));
    }

    #[test]
    fn lyrics_shown_in_traditional_when_switched_on() {
        let mut st = MediaState::default();
        st.set_traditional(true);
        let k = st.apply(Some(snap(true, None))).unwrap();
        st.accept_lyrics(k, synced("[00:12.00]我爱你"));
        assert_eq!(st.current_line(3_500), Some("我愛你"));
        let rev = st.content_rev;
        st.set_traditional(false);
        assert_eq!(st.current_line(3_500), Some("我爱你"), "the original comes back");
        assert!(st.content_rev > rev, "width cache must notice");
        st.set_traditional(true);
        assert_eq!(st.current_line(3_500), Some("我愛你"));
    }

    #[test]
    fn stale_lyrics_are_ignored() {
        let mut st = MediaState::default();
        let old = st.apply(Some(snap(true, None))).unwrap();
        st.apply(Some(with_title("Next")));
        assert!(!st.accept_lyrics(old, synced("[00:01.00]a")));
        assert!(st.lyrics.is_none());
    }

    #[test]
    fn compact_line_follows_synced_lyrics() {
        let mut st = MediaState::default();
        let k = st.apply(Some(snap(true, None))).unwrap();
        // Position at now=t is 10_000 + (t - 1_000).
        st.accept_lyrics(k, synced("[00:12.00]first\n[00:14.00]\n[00:16.00]third"));
        assert_eq!(st.current_line(1_000), Some("Song"), "before the first line");
        assert_eq!(st.current_line(3_500), Some("first"));
        assert_eq!(st.current_line(5_500), Some("Song"), "empty line");
        assert_eq!(st.current_line(8_000), Some("third"));
    }

    #[test]
    fn compact_line_ignores_plain_lyrics() {
        let mut st = MediaState::default();
        let k = st.apply(Some(snap(true, None))).unwrap();
        st.accept_lyrics(k, Some(LyricsBody::Plain("words".into())));
        assert_eq!(st.current_line(5_000), Some("Song"));
    }

    #[test]
    fn lyrics_rest_in_compact_only_when_enabled_active_and_synced() {
        let mut st = MediaState { show_lyrics: true, music_active: true, ..Default::default() };
        assert!(!st.lyrics_at_rest(), "no session");
        let k = st.apply(Some(snap(true, None))).unwrap();
        assert!(!st.lyrics_at_rest(), "no lyrics yet: the clock rests instead");
        st.accept_lyrics(k.clone(), Some(LyricsBody::Plain("words".into())));
        assert!(!st.lyrics_at_rest(), "plain lyrics never show in Compact");
        st.accept_lyrics(k.clone(), synced("[00:01.00]
[00:02.00]  "));
        assert!(!st.lyrics_at_rest(), "synced but every line empty");
        st.accept_lyrics(k, synced("[00:01.00]sung"));
        assert!(st.lyrics_at_rest());
        st.music_active = false;
        assert!(!st.lyrics_at_rest(), "paused past the grace period");
        st.music_active = true;
        st.show_lyrics = false;
        assert!(!st.lyrics_at_rest(), "switched off");
    }

    #[test]
    fn lyrics_button_sits_right_of_transport_inside_the_pill() {
        let area = player_area(false);
        let b = lyrics_button(area);
        let next = buttons(area)[2].1;
        assert!(b.left >= next.right, "clear of the next button");
        assert!(b.right <= area.right - 8.0 && b.bottom <= area.bottom && b.top >= area.top);
        let c = Point { x: (b.left + b.right) / 2.0, y: (b.top + b.bottom) / 2.0 };
        assert!(on_lyrics_button(area, c));
        assert_eq!(button_at(area, c), None);
        let n = Point { x: (next.left + next.right) / 2.0, y: (next.top + next.bottom) / 2.0 };
        assert!(!on_lyrics_button(area, n));
    }

    #[test]
    fn lyrics_mode_widens_the_island_and_keeps_the_player_on_the_left() {
        assert_eq!(content_area(false).right - content_area(false).left, 400.0);
        let wide = content_area(true);
        assert_eq!(wide.right - wide.left, crate::layout::PANEL_W);
        let p = player_area(true);
        assert_eq!((p.left, p.top, p.bottom), (wide.left, wide.top, wide.bottom));
        assert!(p.right - p.left >= 280.0 && p.right <= (wide.left + wide.right) / 2.0 + 20.0, "about half");
        assert_eq!(player_area(false), content_area(false));
        // Every control stays inside the player, clear of the lyrics.
        let b = lyrics_button(p);
        assert!(b.left >= buttons(p)[2].1.right && b.right <= p.right - 8.0);
        let (l, r, _) = progress_track(p);
        assert!(l > p.left && r < p.right && r - l >= 150.0);
    }

    /// A playing track whose position equals `now`, with these synced lyrics.
    fn sung(src: &str) -> MediaState {
        let mut st = MediaState::default();
        let k = st.apply(Some(snap(true, None))).unwrap();
        st.snapshot.as_mut().unwrap().timeline = Timeline { position_ms: 0, end_ms: Some(200_000), updated_at_ms: 0, playing: true };
        st.accept_lyrics(k, synced(src));
        st
    }

    const SONG: &str = "[00:10.00]a\n[00:20.00]b\n[00:30.00]\n[00:40.00]c\n[00:50.00]d\n[01:00.00]e\n[01:10.00]f";

    #[test]
    fn lyric_rows_follow_the_song_and_skip_blank_lines() {
        let mut st = MediaState::default();
        assert_eq!(st.lyric_rows(0, 5), LyricRows::default(), "no session");
        let k = st.apply(Some(snap(true, None))).unwrap();
        assert_eq!(st.lyric_rows(0, 5), LyricRows::default(), "no lyrics");
        let st = sung(SONG);
        let rows = |pos| {
            let r = st.lyric_rows(pos, 4);
            (r.rows, r.current)
        };
        // Before the first line: the first line waits in the focus row, unlit.
        assert_eq!(rows(1_000), (vec!["a", "b", "c", "d"], None));
        assert_eq!(st.lyric_rows(1_000, 4).focus, 0, "the first line waits on top");
        assert_eq!(st.lyric_rows(31_000, 4).focus, 1);
        assert_eq!(rows(10_000), (vec!["a", "b", "c", "d"], Some(0)));
        // One line of context above the current one.
        assert_eq!(rows(21_000), (vec!["a", "b", "c", "d"], Some(1)));
        // In a gap: the next line waits in the focus row, unlit.
        assert_eq!(rows(31_000), (vec!["b", "c", "d", "e"], None));
        assert_eq!(rows(41_000), (vec!["b", "c", "d", "e"], Some(1)));
        assert_eq!(rows(75_000), (vec!["e", "f"], Some(1)), "last line");
        // Plain lyrics: the first lines, nothing lit.
        let mut st = MediaState::default();
        st.apply(Some(snap(true, None)));
        st.accept_lyrics(k, Some(LyricsBody::Plain("\n one \n\ntwo\nthree".into())));
        let r = st.lyric_rows(0, 2);
        assert_eq!((r.rows, r.current, r.progress), (vec!["one", "two"], None, 1.0));
    }

    #[test]
    fn lyrics_repaint_quickly_around_a_change() {
        let mut st = sung(SONG);
        st.show_lyrics = true;
        assert_eq!(st.lyrics_frame_ms(5_000), None, "nothing close");
        assert_eq!(st.lyrics_frame_ms(9_960), Some(40), "wake right at the next line");
        assert_eq!(st.lyrics_frame_ms(9_995), Some(LYRIC_FRAME_MS), "no shorter than a frame");
        assert_eq!(st.lyrics_frame_ms(10_100), Some(LYRIC_FRAME_MS), "while it animates");
        assert_eq!(st.lyrics_frame_ms(10_000 + LINE_IN_MS - 10), Some(LYRIC_FRAME_MS), "the pill's line still fading in");
        assert_eq!(st.lyrics_frame_ms(10_000 + LYRIC_SCROLL_MS.max(LINE_IN_MS) + 1), None, "settled");
        assert_eq!(st.lyrics_frame_ms(29_950), Some(50), "a gap is a change too");
        st.show_lyrics = false;
        assert_eq!(st.lyrics_frame_ms(10_100), None, "lyrics off");
    }

    #[test]
    fn lyric_rows_say_how_far_the_last_change_has_got() {
        let st = sung(SONG);
        // a -> b: the lit row moves down one, the window stays (a is the context line).
        let r = st.lyric_rows(20_000 + LYRIC_SCROLL_MS / 2, 4);
        assert_eq!((r.shifted, r.was, r.current, r.above), (false, Some(0), Some(1), None));
        assert!((r.progress - 0.5).abs() < 1e-3);
        assert_eq!(st.lyric_rows(20_000 + 2 * LYRIC_SCROLL_MS, 4).progress, 1.0, "settled");
        // b -> gap: the window scrolls up one; b (was lit) is now the top row,
        // a scrolls out above.
        let r = st.lyric_rows(30_000, 4);
        assert_eq!((r.shifted, r.was, r.current, r.above), (true, Some(0), None, Some("a")));
        assert_eq!(r.progress, 0.0);
        // gap -> c: c lights up in place, nothing scrolls, nothing was lit.
        let r = st.lyric_rows(40_000, 4);
        assert_eq!((r.shifted, r.was, r.current), (false, None, Some(1)));
        // c -> d: scrolls, c was lit.
        let r = st.lyric_rows(50_000, 4);
        assert_eq!((r.shifted, r.was, r.current, r.above), (true, Some(0), Some(1), Some("b")));
        // The first line lights up from nothing.
        let r = st.lyric_rows(10_000, 4);
        assert_eq!((r.shifted, r.was, r.current, r.progress), (false, None, Some(0), 0.0));
        assert_eq!(st.lyric_rows(1_000, 4).progress, 1.0, "before the first line nothing moves");
    }

    #[test]
    fn lyric_pill_is_wide_by_default_and_grows_in_steps() {
        assert_eq!(lyric_pill_width(0.0, 0.0), 320.0);
        assert_eq!(lyric_pill_width(319.0, 0.0), 320.0);
        assert_eq!(lyric_pill_width(321.0, 0.0), 360.0);
        assert_eq!(lyric_pill_width(360.0, 0.0), 360.0);
        assert_eq!(lyric_pill_width(200.0, 400.0), 400.0, "never shrinks within a song");
        assert_eq!(lyric_pill_width(900.0, 0.0), crate::layout::COMPACT_MAX_W);
    }

    #[test]
    fn lyric_pill_floor_resets_on_a_new_song() {
        let mut st = MediaState::default();
        st.apply(Some(snap(true, None)));
        st.pill_floor = 440.0;
        st.apply(Some(MediaSnapshot { album: "Other".into(), ..snap(true, None) }));
        assert_eq!(st.pill_floor, 440.0, "same song");
        st.apply(Some(MediaSnapshot { title: "Next".into(), ..snap(true, None) }));
        assert_eq!(st.pill_floor, 0.0);
    }

    #[test]
    fn lyrics_button_flips_the_one_lyrics_switch() {
        let mut st = MediaState { show_lyrics: true, ..Default::default() };
        st.toggle_lyrics();
        assert!(!st.show_lyrics);
        st.toggle_lyrics();
        assert!(st.show_lyrics);
    }

    fn seekable(playing: bool) -> MediaSnapshot {
        MediaSnapshot { seekable: true, ..snap(playing, None) }
    }

    #[test]
    fn progress_x_maps_to_a_clamped_position() {
        let area = player_area(false);
        let position_at = |area, x, end| position_of(fraction_at(area, x), end);
        assert_eq!(position_of(-0.5, 1000), 0);
        assert_eq!(position_of(2.0, 1000), 1000);
        let (l, r, _) = progress_track(area);
        assert!(l < r);
        assert_eq!(position_at(area, l, 200_000), 0);
        assert_eq!(position_at(area, r, 200_000), 200_000);
        assert_eq!(position_at(area, (l + r) / 2.0, 200_000), 100_000);
        assert_eq!(position_at(area, l - 50.0, 200_000), 0, "left of the bar");
        assert_eq!(position_at(area, r + 50.0, 200_000), 200_000, "right of the bar");
    }

    #[test]
    fn cover_and_title_rows_jump_but_nothing_else() {
        for lyrics in [false, true] {
            let a = player_area(lyrics);
            let at = |x: f32, y: f32| on_jump(a, Point { x: a.left + x, y: a.top + y });
            assert!(at(PAD + COVER / 2.0, PAD + COVER / 2.0), "cover");
            assert!(at(TEXT_X + 5.0, 27.0), "title");
            assert!(at(TEXT_X + 5.0, 48.0), "artist");
            assert!(!at(TEXT_X + 5.0, 67.0), "album");
            assert!(!on_jump(a, Point { x: a.right - PAD - 10.0, y: a.top + 27.0 }), "small clock");
            let (l, _, cy) = progress_track(a);
            assert!(!on_jump(a, Point { x: l + 10.0, y: cy }), "progress");
            for (_, b) in buttons(a) {
                assert!(!on_jump(a, Point { x: (b.left + b.right) / 2.0, y: (b.top + b.bottom) / 2.0 }));
            }
            let lb = lyrics_button(a);
            assert!(!on_jump(a, Point { x: (lb.left + lb.right) / 2.0, y: (lb.top + lb.bottom) / 2.0 }));
        }
    }

    #[test]
    fn progress_hit_covers_the_bar_but_not_the_buttons() {
        let area = player_area(false);
        let (l, r, cy) = progress_track(area);
        let p = |x: f32, y: f32| Point { x, y };
        assert!(on_progress(area, p((l + r) / 2.0, cy)));
        assert!(on_progress(area, p(l + 1.0, cy + 5.0)));
        assert!(on_progress(area, p(r - 1.0, cy - 5.0)));
        assert!(!on_progress(area, p((l + r) / 2.0, cy - 20.0)), "artist line");
        assert!(!on_progress(area, p(area.left + 20.0, cy)), "elapsed time label");
        for (_, b) in buttons(area) {
            let c = p((b.left + b.right) / 2.0, b.top);
            assert!(!on_progress(area, c), "overlaps a transport button");
        }
    }

    #[test]
    fn scrub_previews_then_seeks_on_release() {
        let mut st = MediaState::default();
        st.apply(Some(seekable(true)));
        assert!(st.begin_scrub(0.25));
        assert_eq!(st.shown_position(5_000), Some(50_000), "preview follows the cursor");
        st.move_scrub(0.5);
        assert_eq!(st.shown_position(6_000), Some(100_000));
        st.move_scrub(1.7);
        assert_eq!(st.shown_position(6_000), Some(200_000), "clamped to the end");
        st.move_scrub(0.5);
        assert_eq!(st.end_scrub(8_000), Some(100_000));
        assert!(!st.scrubbing());
        // Optimistic: playing on from the new position at once.
        assert_eq!(st.shown_position(9_000), Some(101_000));
        assert_eq!(st.end_scrub(9_000), None, "nothing to release twice");
    }

    #[test]
    fn scrub_cancel_keeps_the_old_position() {
        let mut st = MediaState::default();
        st.apply(Some(seekable(false)));
        assert!(st.begin_scrub(0.9));
        st.cancel_scrub();
        assert!(!st.scrubbing());
        assert_eq!(st.shown_position(50_000), Some(10_000));
    }

    #[test]
    fn scrub_ignored_without_seek_support() {
        let mut st = MediaState::default();
        assert!(!st.begin_scrub(0.5), "no session");
        st.apply(Some(snap(true, None)));
        assert!(!st.can_seek());
        assert!(!st.begin_scrub(0.5), "app does not allow seeking");
        assert!(!st.scrubbing());
        let mut s = seekable(true);
        s.timeline.end_ms = None;
        st.apply(Some(s));
        assert!(!st.can_seek(), "no duration to map onto");
        assert!(!st.begin_scrub(0.5));
    }

    #[test]
    fn snapshot_mid_scrub_keeps_the_preview() {
        let mut st = MediaState::default();
        st.apply(Some(seekable(true)));
        st.begin_scrub(0.5);
        st.apply(Some(seekable(true)));
        assert_eq!(st.shown_position(30_000), Some(100_000));
        // The session stops allowing seeks: the drag is dropped.
        st.apply(Some(snap(true, None)));
        assert!(!st.scrubbing());
    }

    #[test]
    fn optimistic_seek_moves_the_timeline() {
        let mut st = MediaState::default();
        st.apply(Some(seekable(false)));
        st.seek_optimistic(42_000, 7_000);
        assert_eq!(st.shown_position(99_000), Some(42_000), "paused stays put");
        st.seek_optimistic(500_000, 7_000);
        assert_eq!(st.shown_position(7_000), Some(200_000), "clamped to the end");
    }
}
