//! SMTC media worker thread: polls the current media session every 500ms,
//! sends `MediaSnapshot`s to the UI on change and executes transport commands.

use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use windows::core::Result;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionMediaProperties as Props,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand, WICRect,
};
use windows::Win32::System::Com::{CoCreateInstance, IStream, CLSCTX_INPROC_SERVER};
use windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
use windows::Win32::System::WinRT::{CreateStreamOverRandomAccessStream, RoInitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::color::accent_from_bgra;
use crate::timeline::{mono_ms, Timeline};

/// Posted to the island window after each snapshot is sent.
pub const WM_APP_MEDIA: u32 = WM_APP + 2;
const POLL: Duration = Duration::from_millis(500);
const ART_SIZE: u32 = 128;
/// Cover reads per track change (one per poll, ~2s): right away, then
/// retries while the app has not published the new thumbnail yet.
const ART_ATTEMPTS: u8 = 4;
/// Consecutive failed polls (~3s) before the session manager is dropped
/// and re-requested.
const FAIL_LIMIT: u32 = 6;

/// Outcome of one cover read after a track change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArtStep {
    /// A new cover (or the same one, once retries ran out): use it.
    Accept,
    /// Failed, or still the previous track's cover: try again next poll.
    Retry,
    /// Out of attempts without a usable read.
    GiveUp,
}

/// `read` = fingerprint of this read (None = failed), `previous` = the
/// previous track's cover, `attempts_left` = reads remaining after this one.
/// A read equal to the previous cover is assumed stale (the app published
/// the new title before the new thumbnail) until attempts run out, so
/// consecutive tracks from one album still get their cover.
fn art_step(read: Option<u64>, previous: Option<u64>, attempts_left: u8) -> ArtStep {
    match read {
        Some(fp) if previous != Some(fp) || attempts_left == 0 => ArtStep::Accept,
        _ if attempts_left == 0 => ArtStep::GiveUp,
        _ => ArtStep::Retry,
    }
}

/// Counts consecutive failed polls; `fail` returns true when the limit is
/// reached (and starts counting again).
#[derive(Default)]
struct Failures(u32);

impl Failures {
    fn fail(&mut self) -> bool {
        self.0 += 1;
        if self.0 >= FAIL_LIMIT {
            self.0 = 0;
            return true;
        }
        false
    }

    fn ok(&mut self) {
        self.0 = 0;
    }
}
/// How long a play/pause toggle may take to show up in the session.
const TOGGLE_GRACE: Duration = Duration::from_millis(2000);
/// How long a seek may take to show up in the session's timeline.
const SEEK_GRACE: Duration = Duration::from_millis(2500);
/// How far a polled position may be from a seek target and still count as landed.
const SEEK_TOLERANCE_MS: u64 = 3000;

/// Album art, 128×128 premultiplied BGRA.
#[derive(Clone, Debug, PartialEq)]
pub struct Art {
    pub bgra: Vec<u8>,
    pub w: u32,
    pub h: u32,
    pub accent: [f32; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct MediaSnapshot {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub app_id: String,
    pub playing: bool,
    pub timeline: Timeline,
    pub art: Option<Art>,
    /// The app lets the position be changed (SMTC `IsPlaybackPositionEnabled`).
    pub seekable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaCommand {
    PlayPause,
    Next,
    Prev,
    /// Jump to this position (ms).
    Seek(u64),
}

/// What the worker compares between polls to decide whether to send.
/// Raw SMTC values, so the result is stable while nothing changes.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    title: String,
    artist: String,
    album: String,
    app_id: String,
    playing: bool,
    seekable: bool,
    position: i64,
    end: i64,
    last_updated: i64,
    art: Option<u64>,
}

/// 100ns ticks to ms, negatives clamped to 0.
pub fn ticks_to_ms(ticks: i64) -> u64 {
    ticks.max(0) as u64 / 10_000
}

/// ms to 100ns ticks.
pub fn ms_to_ticks(ms: u64) -> i64 {
    (ms as i64).saturating_mul(10_000)
}

/// Anchor an SMTC position (sampled at FILETIME `last_ft`) on the monotonic
/// clock. Returns `(position_ms, updated_at_ms)` such that
/// `Timeline::current` gives the right position now. `last_ft == 0` means
/// "unknown": the position is taken as of now. When the sample is older than
/// the monotonic epoch, the remainder is folded into the position (only
/// while playing; a paused position does not move).
pub fn anchor(position_ms: u64, playing: bool, now_mono_ms: u64, now_ft: i64, last_ft: i64) -> (u64, u64) {
    if last_ft <= 0 {
        return (position_ms, now_mono_ms);
    }
    let age_ms = ticks_to_ms(now_ft.saturating_sub(last_ft));
    let updated_at = now_mono_ms.saturating_sub(age_ms);
    let overflow = age_ms - (now_mono_ms - updated_at);
    let position = if playing { position_ms + overflow } else { position_ms };
    (position, updated_at)
}

/// What to do with a polled `playing` while a play/pause toggle is pending.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hold {
    /// No toggle pending, or it landed: send if changed.
    Normal,
    /// The app has not caught up yet: keep the UI's optimistic state.
    Skip,
    /// Gave up waiting: send the real state even if it looks unchanged.
    Force,
}

impl Hold {
    /// Both holds at once: waiting wins, then forcing.
    fn and(self, other: Hold) -> Hold {
        match (self, other) {
            (Hold::Skip, _) | (_, Hold::Skip) => Hold::Skip,
            (Hold::Force, _) | (_, Hold::Force) => Hold::Force,
            _ => Hold::Normal,
        }
    }
}

/// A seek sent to the app, not yet seen in its timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SeekPending {
    target_ms: u64,
    /// Monotonic time the seek was sent.
    at_ms: u64,
    /// Give-up deadline.
    until: Instant,
}

/// What to do with a polled position (now, in ms) while a seek is pending.
/// Landed = within the tolerance of the target, allowing for the time
/// played since.
fn seek_hold(pending: Option<SeekPending>, polled_ms: Option<u64>, now_mono_ms: u64, now: Instant) -> Hold {
    let (Some(p), Some(pos)) = (pending, polled_ms) else { return Hold::Normal };
    let elapsed = now_mono_ms.saturating_sub(p.at_ms);
    let lo = p.target_ms.saturating_sub(SEEK_TOLERANCE_MS);
    let hi = p.target_ms + elapsed + SEEK_TOLERANCE_MS;
    if (lo..=hi).contains(&pos) {
        Hold::Normal
    } else if now < p.until {
        Hold::Skip
    } else {
        Hold::Force
    }
}

/// `pending` = (expected playing, give-up deadline) after a toggle.
fn hold(pending: Option<(bool, Instant)>, polled_playing: Option<bool>, now: Instant) -> Hold {
    match (pending, polled_playing) {
        (Some((want, until)), Some(got)) if got != want => {
            if now < until { Hold::Skip } else { Hold::Force }
        }
        _ => Hold::Normal,
    }
}

/// Cheap content fingerprint (FNV-1a) used to tell covers apart.
fn fingerprint(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    h
}

fn now_filetime() -> i64 {
    let ft = unsafe { GetSystemTimePreciseAsFileTime() };
    ((ft.dwHighDateTime as i64) << 32) | ft.dwLowDateTime as i64
}

/// Spawn the worker. Every send (`None` = no session) is followed by a
/// `WM_APP_MEDIA` post to `hwnd`.
pub fn spawn(hwnd: HWND) -> (Sender<MediaCommand>, Receiver<Option<MediaSnapshot>>) {
    let (cmd_tx, cmd_rx) = channel();
    let (snap_tx, snap_rx) = channel();
    let hwnd_raw = hwnd.0 as usize;
    let _ = std::thread::Builder::new()
        .name("islet-media".into())
        .spawn(move || Worker::new(HWND(hwnd_raw as *mut _), snap_tx).run(cmd_rx));
    (cmd_tx, snap_rx)
}

struct Worker {
    hwnd: HWND,
    tx: Sender<Option<MediaSnapshot>>,
    wic: Option<IWICImagingFactory>,
    manager: Option<Manager>,
    /// Last sent state; `None` before the first send.
    sent: Option<Option<Key>>,
    /// Track the cached art belongs to.
    track: (String, String, String),
    /// Current cover. While a track change is being resolved this is still
    /// the previous track's cover (avoids a placeholder flash).
    art: Option<Art>,
    /// Reads left to resolve the current track's cover (0 = settled).
    art_attempts: u8,
    /// Fingerprint of the previous track's cover, while resolving.
    prev_art: Option<u64>,
    failures: Failures,
    /// After a play/pause toggle: (expected playing, give-up deadline).
    pending: Option<(bool, Instant)>,
    /// After a seek, until the timeline shows it.
    seek: Option<SeekPending>,
    /// The app refused a command the UI already shows: send the next poll
    /// even if it looks unchanged.
    resend: bool,
}

impl Worker {
    fn new(hwnd: HWND, tx: Sender<Option<MediaSnapshot>>) -> Self {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        Worker {
            hwnd,
            tx,
            wic: create_wic(),
            manager: None,
            sent: None,
            track: Default::default(),
            art: None,
            art_attempts: 0,
            prev_art: None,
            failures: Failures::default(),
            pending: None,
            seek: None,
            resend: false,
        }
    }

    fn run(mut self, cmds: Receiver<MediaCommand>) {
        loop {
            // Wait out the poll interval, executing commands as they arrive.
            let deadline = Instant::now() + POLL;
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                match cmds.recv_timeout(left) {
                    Ok(c) => self.execute(c),
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            if !self.poll() {
                return;
            }
        }
    }

    fn manager(&mut self) -> Option<&Manager> {
        if self.manager.is_none() {
            self.manager = Manager::RequestAsync().and_then(|op| op.get()).ok();
        }
        self.manager.as_ref()
    }

    /// `Ok(None)` = no current session (null); `Err` = the manager failed.
    fn session(&mut self) -> Result<Option<Session>> {
        let Some(m) = self.manager() else { return Err(E_FAIL.into()) };
        match m.GetCurrentSession() {
            Ok(s) => Ok(Some(s)),
            // A null result comes back as an error carrying S_OK.
            Err(e) if e.code().is_ok() => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn execute(&mut self, c: MediaCommand) {
        let Ok(Some(s)) = self.session() else { return };
        if c == MediaCommand::PlayPause {
            // The UI has flipped optimistically; hold off contradicting it.
            let shown = match self.pending {
                Some((want, _)) => want,
                None => matches!(&self.sent, Some(Some(k)) if k.playing),
            };
            self.pending = Some((!shown, Instant::now() + TOGGLE_GRACE));
        }
        if let MediaCommand::Seek(ms) = c {
            // The UI has moved the bar optimistically; hold off contradicting it.
            self.seek = Some(SeekPending { target_ms: ms, at_ms: mono_ms(), until: Instant::now() + SEEK_GRACE });
        }
        let op = match c {
            MediaCommand::PlayPause => s.TryTogglePlayPauseAsync(),
            MediaCommand::Next => s.TrySkipNextAsync(),
            MediaCommand::Prev => s.TrySkipPreviousAsync(),
            MediaCommand::Seek(ms) => s.TryChangePlaybackPositionAsync(ms_to_ticks(ms)),
        };
        let accepted = op.and_then(|op| op.get()).unwrap_or(false);
        if !accepted && matches!(c, MediaCommand::Seek(_)) {
            // Refused: put the bar back where the app really is.
            self.seek = None;
            self.resend = true;
        }
    }

    /// One poll; returns false when the UI side has gone away.
    fn poll(&mut self) -> bool {
        let read = match self.session() {
            Ok(None) => Ok(None),
            Ok(Some(s)) => self.read(&s).map(Some),
            Err(e) => Err(e),
        };
        let snap = match read {
            Ok(v) => {
                self.failures.ok();
                v
            }
            Err(e) => {
                // Ride out transient failures; after ~3s start over with a
                // fresh manager and stop showing a session we can't read.
                if !self.failures.fail() {
                    return true;
                }
                if cfg!(debug_assertions) {
                    eprintln!("islet: media session unreadable ({:?}), re-requesting manager", e.code());
                }
                self.manager = None;
                self.pending = None;
                self.seek = None;
                if matches!(self.sent, Some(Some(_))) {
                    return self.send(None, None, false);
                }
                return true;
            }
        };
        let now = Instant::now();
        let now_ms = mono_ms();
        let toggle = hold(self.pending, snap.as_ref().map(|(s, _)| s.playing), now);
        let seek = seek_hold(self.seek, snap.as_ref().map(|(s, _)| s.timeline.current(now_ms)), now_ms, now);
        let force = match toggle.and(seek) {
            Hold::Skip => return true,
            Hold::Force => true,
            Hold::Normal => std::mem::take(&mut self.resend),
        };
        self.resend = false;
        // Landed, gave up, or no longer relevant.
        self.pending = None;
        self.seek = None;
        let (snap, key) = match snap {
            Some((s, k)) => (Some(s), Some(k)),
            None => (None, None),
        };
        self.send(snap, key, force)
    }

    /// Send unless `key` equals what was last sent (or `force`); returns
    /// false when the UI side has gone away.
    fn send(&mut self, snap: Option<MediaSnapshot>, key: Option<Key>, force: bool) -> bool {
        if !force && self.sent.as_ref() == Some(&key) {
            return true;
        }
        self.sent = Some(key);
        if self.tx.send(snap).is_err() {
            return false;
        }
        unsafe {
            let _ = PostMessageW(self.hwnd, WM_APP_MEDIA, WPARAM(0), LPARAM(0));
        }
        true
    }

    fn read(&mut self, s: &Session) -> Result<(MediaSnapshot, Key)> {
        let props = s.TryGetMediaPropertiesAsync()?.get()?;
        let title = props.Title()?.to_string_lossy();
        let artist = props.Artist()?.to_string_lossy();
        let album = props.AlbumTitle()?.to_string_lossy();
        let app_id = s.SourceAppUserModelId().map(|h| h.to_string_lossy()).unwrap_or_default();
        let info = s.GetPlaybackInfo()?;
        let playing = info.PlaybackStatus()? == Status::Playing;
        let seekable = info.Controls().and_then(|c| c.IsPlaybackPositionEnabled()).unwrap_or(false);
        let tl = s.GetTimelineProperties()?;
        let position = tl.Position()?.Duration;
        let end = tl.EndTime()?.Duration;
        let last_updated = tl.LastUpdatedTime()?.UniversalTime;

        let track = (title.clone(), artist.clone(), app_id.clone());
        if track != self.track {
            self.track = track;
            self.prev_art = self.art.as_ref().map(|a| fingerprint(&a.bgra));
            self.art_attempts = ART_ATTEMPTS;
        }
        if self.art_attempts > 0 {
            self.art_attempts -= 1;
            let new = self.read_cover(&props);
            match art_step(new.as_ref().map(|a| fingerprint(&a.bgra)), self.prev_art, self.art_attempts) {
                ArtStep::Accept => {
                    self.art = new;
                    self.art_attempts = 0;
                }
                ArtStep::Retry => {}
                // Never got a cover for this track: don't keep the old one.
                ArtStep::GiveUp => self.art = None,
            }
        }

        let (position_ms, updated_at_ms) =
            anchor(ticks_to_ms(position), playing, mono_ms(), now_filetime(), last_updated);
        let end_ms = Some(ticks_to_ms(end)).filter(|&e| e > 0);
        let key = Key {
            title: title.clone(),
            artist: artist.clone(),
            album: album.clone(),
            app_id: app_id.clone(),
            playing,
            seekable,
            position,
            end,
            last_updated,
            art: self.art.as_ref().map(|a| fingerprint(&a.bgra)),
        };
        let snap = MediaSnapshot {
            title,
            artist,
            album,
            app_id,
            playing,
            timeline: Timeline { position_ms, end_ms, updated_at_ms, playing },
            art: self.art.clone(),
            seekable,
        };
        Ok((snap, key))
    }
}

fn create_wic() -> Option<IWICImagingFactory> {
    match unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) } {
        Ok(f) => Some(f),
        Err(e) => {
            if cfg!(debug_assertions) {
                eprintln!("islet: WIC factory unavailable ({:?}); will retry", e.code());
            }
            None
        }
    }
}

impl Worker {
    /// Read the cover, (re)creating the WIC factory if an earlier attempt failed.
    fn read_cover(&mut self, props: &Props) -> Option<Art> {
        if self.wic.is_none() {
            self.wic = create_wic();
        }
        read_art(self.wic.as_ref()?, props).ok()
    }
}

/// Decode the session thumbnail into a centre-cropped 128×128 PBGRA image.
fn read_art(wic: &IWICImagingFactory, props: &Props) -> Result<Art> {
    unsafe {
        let stream = props.Thumbnail()?.OpenReadAsync()?.get()?;
        let istream: IStream = CreateStreamOverRandomAccessStream(&stream)?;
        let decoder = wic.CreateDecoderFromStream(&istream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 {
            return Err(E_FAIL.into());
        }
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        // Scale so the short side is ART_SIZE, then copy the centred square.
        let k = ART_SIZE as f64 / w.min(h) as f64;
        let sw = ((w as f64 * k).round() as u32).max(ART_SIZE);
        let sh = ((h as f64 * k).round() as u32).max(ART_SIZE);
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&conv, sw, sh, WICBitmapInterpolationModeFant)?;
        let rc = WICRect {
            X: ((sw - ART_SIZE) / 2) as i32,
            Y: ((sh - ART_SIZE) / 2) as i32,
            Width: ART_SIZE as i32,
            Height: ART_SIZE as i32,
        };
        let mut px = vec![0u8; (ART_SIZE * ART_SIZE * 4) as usize];
        scaler.CopyPixels(&rc, ART_SIZE * 4, &mut px)?;
        let accent = accent_from_bgra(&px, ART_SIZE, ART_SIZE);
        Ok(Art { bgra: px, w: ART_SIZE, h: ART_SIZE, accent })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: i64 = 10_000_000; // 1s in 100ns ticks

    #[test]
    fn ticks_convert_to_ms() {
        assert_eq!(ticks_to_ms(0), 0);
        assert_eq!(ticks_to_ms(S), 1000);
        assert_eq!(ticks_to_ms(12_345_678), 1234);
        assert_eq!(ticks_to_ms(-5), 0);
    }

    #[test]
    fn anchor_unknown_update_time_uses_now() {
        assert_eq!(anchor(5000, true, 60_000, 100 * S, 0), (5000, 60_000));
        assert_eq!(anchor(5000, false, 60_000, 100 * S, 0), (5000, 60_000));
    }

    #[test]
    fn anchor_shifts_update_time_back_by_age() {
        // Sampled 3s ago at position 5s.
        let (pos, at) = anchor(5000, true, 60_000, 100 * S, 97 * S);
        assert_eq!((pos, at), (5000, 57_000));
        let t = Timeline { position_ms: pos, end_ms: None, updated_at_ms: at, playing: true };
        assert_eq!(t.current(60_000), 8000);
    }

    #[test]
    fn anchor_folds_age_older_than_epoch_into_position_when_playing() {
        // Sampled 30s ago, but the monotonic clock only reads 2s.
        let (pos, at) = anchor(5000, true, 2000, 100 * S, 70 * S);
        assert_eq!((pos, at), (33_000, 0));
        let t = Timeline { position_ms: pos, end_ms: None, updated_at_ms: at, playing: true };
        assert_eq!(t.current(2000), 35_000);
    }

    #[test]
    fn anchor_paused_never_moves_position() {
        assert_eq!(anchor(5000, false, 2000, 100 * S, 70 * S), (5000, 0));
    }

    #[test]
    fn toggle_hold_waits_for_expected_state_then_gives_up() {
        let t0 = Instant::now();
        let later = t0 + Duration::from_millis(100);
        let pending = Some((false, t0 + TOGGLE_GRACE));
        assert_eq!(hold(None, Some(true), later), Hold::Normal);
        // Still reports playing right after a pause request: keep the optimistic UI.
        assert_eq!(hold(pending, Some(true), later), Hold::Skip);
        // The pause landed.
        assert_eq!(hold(pending, Some(false), later), Hold::Normal);
        // Session went away: report it.
        assert_eq!(hold(pending, None, later), Hold::Normal);
        // Never landed: correct the UI.
        assert_eq!(hold(pending, Some(true), t0 + TOGGLE_GRACE), Hold::Force);
    }

    #[test]
    fn seek_hold_waits_for_the_new_position_then_gives_up() {
        let t0 = Instant::now();
        let later = t0 + Duration::from_millis(400);
        // Seeked to 100s at mono 5_000, playing.
        let pending = Some(SeekPending { target_ms: 100_000, at_ms: 5_000, until: t0 + SEEK_GRACE });
        assert_eq!(seek_hold(None, Some(10_000), 5_400, later), Hold::Normal);
        // Still reports the old position: keep the optimistic bar.
        assert_eq!(seek_hold(pending, Some(10_400), 5_400, later), Hold::Skip);
        // Landed (a little time has passed while playing).
        assert_eq!(seek_hold(pending, Some(100_400), 5_400, later), Hold::Normal);
        assert_eq!(seek_hold(pending, Some(99_000), 5_400, later), Hold::Normal);
        // Session gone: report it.
        assert_eq!(seek_hold(pending, None, 5_400, later), Hold::Normal);
        // Never landed: correct the UI.
        assert_eq!(seek_hold(pending, Some(10_400), 7_000, t0 + SEEK_GRACE), Hold::Force);
    }

    #[test]
    fn holds_combine_skip_over_force_over_normal() {
        assert_eq!(Hold::Normal.and(Hold::Normal), Hold::Normal);
        assert_eq!(Hold::Normal.and(Hold::Force), Hold::Force);
        assert_eq!(Hold::Force.and(Hold::Skip), Hold::Skip);
        assert_eq!(Hold::Skip.and(Hold::Normal), Hold::Skip);
    }

    #[test]
    fn ms_convert_to_ticks() {
        assert_eq!(ms_to_ticks(0), 0);
        assert_eq!(ms_to_ticks(1000), S);
        assert_eq!(ticks_to_ms(ms_to_ticks(123_456)), 123_456);
    }

    #[test]
    fn art_same_as_previous_track_is_stale_until_attempts_run_out() {
        let old = Some(7);
        assert_eq!(art_step(Some(9), old, 3), ArtStep::Accept);
        assert_eq!(art_step(Some(9), None, 3), ArtStep::Accept);
        assert_eq!(art_step(Some(7), old, 3), ArtStep::Retry, "previous cover = stale");
        assert_eq!(art_step(None, old, 2), ArtStep::Retry);
        // Last attempt: same cover is genuine (same album).
        assert_eq!(art_step(Some(7), old, 0), ArtStep::Accept);
        assert_eq!(art_step(None, old, 0), ArtStep::GiveUp);
    }

    #[test]
    fn failures_trip_at_limit_and_reset() {
        let mut f = Failures::default();
        for _ in 1..FAIL_LIMIT {
            assert!(!f.fail());
        }
        assert!(f.fail(), "trips on the limit-th failure");
        assert!(!f.fail(), "counting restarts after tripping");
        for _ in 2..FAIL_LIMIT {
            f.fail();
        }
        f.ok();
        assert!(!f.fail(), "a success resets the count");
    }

    #[test]
    fn anchor_future_update_time_is_now() {
        assert_eq!(anchor(5000, true, 60_000, 100 * S, 101 * S), (5000, 60_000));
    }
}
