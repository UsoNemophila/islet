use crate::lrc::{Lyrics, parse_lrc};
use serde::Deserialize;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::{RuntimeType, HSTRING};
use windows::Foundation::{AsyncStatus, IAsyncOperationWithProgress, Uri};
use windows::Web::Http::Filters::{HttpBaseProtocolFilter, HttpCacheReadBehavior, HttpCacheWriteBehavior, HttpCookieUsageBehavior};
use windows::Web::Http::HttpClient;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// Posted after each lookup result is sent.
pub const WM_APP_LYRICS: u32 = WM_APP + 3;
const CACHE_CAP: usize = 50;
const HTTP_TIMEOUT: Duration = Duration::from_secs(5);
const HTTP_POLL: Duration = Duration::from_millis(50);
const USER_AGENT: &str = "islet/0.1";

#[derive(Hash, PartialEq, Eq, Clone, Debug)]
pub struct TrackKey {
    pub artist: String,
    pub title: String,
    pub album: String,
    pub duration_s: Option<u64>,
}

impl TrackKey {
    /// Worth looking up: both artist and title have text.
    pub fn is_searchable(&self) -> bool {
        !self.artist.trim().is_empty() && !self.title.trim().is_empty()
    }
}

pub fn sanitize_filename(s: &str) -> String {
    let replaced: String = s
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    replaced.trim().trim_end_matches('.').trim().to_string()
}

fn lrc_file_name(k: &TrackKey) -> String {
    format!(
        "{} - {}.lrc",
        sanitize_filename(&k.artist),
        sanitize_filename(&k.title)
    )
}

pub fn local_lrc_path(dir: &Path, k: &TrackKey) -> PathBuf {
    dir.join(lrc_file_name(k))
}

pub fn find_local(dir: &Path, k: &TrackKey) -> Option<String> {
    let exact = local_lrc_path(dir, k);
    if let Some(s) = read_text(&exact) {
        return Some(s);
    }
    scan_ci(dir, &lrc_file_name(k))
}

/// A lyric file in any encoding `decode_text` knows (UTF-8, UTF-16, Big5, GBK).
fn read_text(path: &Path) -> Option<String> {
    std::fs::read(path).ok().map(|b| crate::textenc::decode_text(&b))
}

/// Scan `dir` for a file whose name equals `want` ignoring case.
fn scan_ci(dir: &Path, want: &str) -> Option<String> {
    let want = want.to_lowercase();
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        if e.file_name().to_string_lossy().to_lowercase() == want {
            if let Some(s) = read_text(&e.path()) {
                return Some(s);
            }
        }
    }
    None
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn lrclib_url(k: &TrackKey) -> String {
    let mut u = format!(
        "https://lrclib.net/api/get?artist_name={}&track_name={}&album_name={}",
        percent_encode(&k.artist),
        percent_encode(&k.title),
        percent_encode(&k.album)
    );
    if let Some(d) = k.duration_s {
        u.push_str(&format!("&duration={d}"));
    }
    u
}

#[derive(Debug, Clone)]
pub enum LyricsBody {
    Synced(Lyrics),
    Plain(String),
}

#[derive(Deserialize)]
struct LrclibResp {
    #[serde(default)]
    instrumental: bool,
    #[serde(default, rename = "syncedLyrics")]
    synced_lyrics: Option<String>,
    #[serde(default, rename = "plainLyrics")]
    plain_lyrics: Option<String>,
}

pub fn parse_lrclib(json: &str) -> Option<LyricsBody> {
    let r: LrclibResp = serde_json::from_str(json).ok()?;
    if r.instrumental {
        return None;
    }
    if let Some(s) = r.synced_lyrics.filter(|s| !s.trim().is_empty()) {
        return Some(LyricsBody::Synced(parse_lrc(&s)));
    }
    r.plain_lyrics
        .filter(|s| !s.trim().is_empty())
        .map(LyricsBody::Plain)
}

#[derive(Deserialize)]
struct SearchHit {
    #[serde(default)]
    duration: Option<f64>,
    #[serde(flatten)]
    body: LrclibResp,
}

/// Lyrics with Chinese in Traditional characters (`hanzi::to_traditional`).
/// Lyrics with any kana are Japanese and stay as they are: converting would
/// turn kanji such as 国 into 國.
pub fn traditional_body(body: &LyricsBody) -> LyricsBody {
    let is_kana = |c: char| ('\u{3040}'..='\u{30FF}').contains(&c);
    let to_t = crate::hanzi::to_traditional;
    match body {
        LyricsBody::Synced(l) => {
            if l.lines.iter().any(|x| x.text.chars().any(is_kana)) {
                return body.clone();
            }
            let lines = l
                .lines
                .iter()
                .map(|x| crate::lrc::LyricLine { time_ms: x.time_ms, text: to_t(&x.text) })
                .collect();
            LyricsBody::Synced(Lyrics { lines })
        }
        LyricsBody::Plain(p) if p.chars().any(is_kana) => body.clone(),
        LyricsBody::Plain(p) => LyricsBody::Plain(to_t(p)),
    }
}

/// How far (seconds) a search result's length may be from the track's.
const DURATION_SLACK: f64 = 2.0;

fn is_han(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
}

/// Whether `s` has Chinese characters (CJK ideographs).
pub fn has_han(s: &str) -> bool {
    s.chars().any(is_han)
}

/// How good a result is: synced beats plain; and when `want_han` (the title
/// is Chinese), lyrics with Chinese characters beat romanized ones (LRCLIB
/// has pinyin-only entries, e.g. 曖昧 by Rainie Yang). A romanized synced
/// result still beats plain lyrics.
fn rank(body: &LyricsBody, want_han: bool) -> u8 {
    let (synced, han) = match body {
        LyricsBody::Synced(l) => (true, l.lines.iter().any(|x| has_han(&x.text))),
        LyricsBody::Plain(p) => (false, has_han(p)),
    };
    let fits = !want_han || han;
    match (synced, fits) {
        (true, true) => 3,
        (true, false) => 2,
        (false, true) => 1,
        (false, false) => 0,
    }
}

/// The best rank a result can have.
const BEST: u8 = 3;

/// Pick from an `/api/search` result: records within `DURATION_SLACK` of
/// `duration_s` (any length when it is unknown), not instrumental; the
/// best by `rank`, the first one on a tie.
pub fn parse_search(json: &str, duration_s: Option<u64>, want_han: bool) -> Option<LyricsBody> {
    let hits: Vec<SearchHit> = serde_json::from_str(json).ok()?;
    let fits = |h: &&SearchHit| {
        !h.body.instrumental
            && match (duration_s, h.duration) {
                (Some(want), Some(got)) => (got - want as f64).abs() <= DURATION_SLACK,
                (Some(_), None) => false,
                (None, _) => true,
            }
    };
    let mut best: Option<(u8, LyricsBody)> = None;
    for h in hits.iter().filter(fits) {
        let synced = h.body.synced_lyrics.as_deref().filter(|s| !s.trim().is_empty()).map(|s| LyricsBody::Synced(parse_lrc(s)));
        let plain = h.body.plain_lyrics.clone().filter(|s| !s.trim().is_empty()).map(LyricsBody::Plain);
        for b in [synced, plain].into_iter().flatten() {
            let r = rank(&b, want_han);
            if best.as_ref().is_none_or(|(br, _)| r > *br) {
                best = Some((r, b));
            }
        }
    }
    best.map(|(_, b)| b)
}

/// A title without version tags: trailing `(Live)`, `（電影版）`, `[feat. X]`,
/// `【…】`, and anything after ` - ` (`- Remastered 2011`, `- 電影《…》主題曲`).
/// Never empty: a title that is nothing but a tag stays as it is.
pub fn clean_title(title: &str) -> String {
    let mut t = title.trim();
    loop {
        let before = t;
        for (open, close) in [('(', ')'), ('（', '）'), ('[', ']'), ('【', '】')] {
            if let Some(body) = t.strip_suffix(close) {
                if let Some(i) = body.rfind(open) {
                    let head = t[..i].trim_end();
                    if !head.is_empty() {
                        t = head;
                    }
                }
            }
        }
        for sep in [" - ", " – ", " — "] {
            if let Some((head, _)) = t.split_once(sep) {
                if !head.trim().is_empty() {
                    t = head.trim_end();
                }
            }
        }
        if t == before {
            return t.to_string();
        }
    }
}

/// `/api/search` by title, and by artist too when given.
pub fn lrclib_search_url(title: &str, artist: Option<&str>) -> String {
    let mut u = format!("https://lrclib.net/api/search?track_name={}", percent_encode(title));
    if let Some(a) = artist {
        u.push_str(&format!("&artist_name={}", percent_encode(a)));
    }
    u
}

enum Query {
    Get(String),
    Search(String),
}

/// The LRCLIB requests for a track, in order: the exact `/api/get`, then
/// `/api/search` by cleaned title and artist; with a known length also by
/// title alone (artist names differ between services, e.g. Jay Chou and
/// 周杰倫) and by the title in Simplified Chinese, matched on length.
fn queries(key: &TrackKey) -> Vec<Query> {
    let title = clean_title(&key.title);
    let mut q = vec![
        Query::Get(lrclib_url(key)),
        Query::Search(lrclib_search_url(&title, Some(key.artist.trim()))),
    ];
    if key.duration_s.is_some() {
        q.push(Query::Search(lrclib_search_url(&title, None)));
        let simplified = crate::hanzi::to_simplified(&title);
        if simplified != title {
            q.push(Query::Search(lrclib_search_url(&simplified, None)));
        }
    }
    q
}

/// Ask LRCLIB until the best kind of result turns up (see `rank`); else
/// the best one found, the earliest on a tie.
/// `None` when the user opted out before one of the requests (that request
/// and the rest are not sent).
fn lookup_online(
    key: &TrackKey,
    still_online: &impl Fn() -> bool,
    fetch: &mut impl FnMut(&str) -> Option<String>,
) -> Option<Option<LyricsBody>> {
    let want_han = has_han(&key.title);
    let mut best: Option<(u8, LyricsBody)> = None;
    for q in queries(key) {
        if !still_online() {
            return None;
        }
        let found = match &q {
            Query::Get(u) => fetch(u).and_then(|j| parse_lrclib(&j)),
            Query::Search(u) => fetch(u).and_then(|j| parse_search(&j, key.duration_s, want_han)),
        };
        if let Some(b) = found {
            let r = rank(&b, want_han);
            if r == BEST {
                return Some(Some(b));
            }
            if best.as_ref().is_none_or(|(br, _)| r > *br) {
                best = Some((r, b));
            }
        }
    }
    Some(best.map(|(_, b)| b))
}

/// Small LRU cache; front of the deque is the least recently used.
pub struct Lru<K, V> {
    cap: usize,
    items: VecDeque<(K, V)>,
}

impl<K: PartialEq, V> Lru<K, V> {
    pub fn new(cap: usize) -> Self {
        Self { cap, items: VecDeque::new() }
    }

    pub fn get(&mut self, k: &K) -> Option<&V> {
        let i = self.items.iter().position(|(key, _)| key == k)?;
        let e = self.items.remove(i)?;
        self.items.push_back(e);
        self.items.back().map(|(_, v)| v)
    }

    pub fn put(&mut self, k: K, v: V) {
        if let Some(i) = self.items.iter().position(|(key, _)| *key == k) {
            self.items.remove(i);
        }
        self.items.push_back((k, v));
        while self.items.len() > self.cap {
            self.items.pop_front();
        }
    }
}

/// `%USERPROFILE%\Music\Lyrics` (may not exist; lookups then just miss).
pub fn lyrics_dir() -> Option<PathBuf> {
    std::env::var("USERPROFILE").ok().map(|p| Path::new(&p).join("Music").join("Lyrics"))
}

/// Cache key: the online flag is part of it, so a miss while offline does
/// not hide an online lookup after the user opts in.
pub type Cache = Lru<(TrackKey, bool), Option<LyricsBody>>;

/// Look up lyrics: cache, then the local folder, then (only when `online`)
/// LRCLIB through `fetch` (see `lookup_online`). `still_online` is checked
/// again right before each request: once the user opted out, nothing more
/// is sent (and nothing cached). Keys without an artist or title are not looked up at all.
/// Every other result, including a miss, is cached.
pub fn resolve(
    key: &TrackKey,
    online: bool,
    still_online: impl Fn() -> bool,
    dir: Option<&Path>,
    cache: &mut Cache,
    mut fetch: impl FnMut(&str) -> Option<String>,
) -> Option<LyricsBody> {
    if !key.is_searchable() {
        return None;
    }
    let ck = (key.clone(), online);
    if let Some(hit) = cache.get(&ck) {
        return hit.clone();
    }
    let local = dir.and_then(|d| find_local(d, key)).map(|s| LyricsBody::Synced(parse_lrc(&s)));
    let body = match local {
        Some(b) => Some(b),
        None if online => match lookup_online(key, &still_online, &mut fetch) {
            Some(found) => found,
            None => return None,
        },
        None => None,
    };
    cache.put(ck, body.clone());
    body
}

/// The newest of `first` and anything already queued behind it.
fn newest<T>(first: T, rx: &Receiver<T>) -> T {
    rx.try_iter().last().unwrap_or(first)
}

/// Spawn the lyrics thread over `%USERPROFILE%\Music\Lyrics`. `online` is
/// the live LRCLIB opt-in, read when a lookup starts and again right before
/// any request goes out. Each result is followed by a `WM_APP_LYRICS` post
/// to `hwnd`.
pub fn spawn_worker(
    hwnd: HWND,
    online: Arc<AtomicBool>,
) -> (Sender<TrackKey>, Receiver<(TrackKey, Option<LyricsBody>)>) {
    spawn_worker_in(hwnd, lyrics_dir(), online)
}

fn spawn_worker_in(
    hwnd: HWND,
    dir: Option<PathBuf>,
    online: Arc<AtomicBool>,
) -> (Sender<TrackKey>, Receiver<(TrackKey, Option<LyricsBody>)>) {
    let (req_tx, req_rx) = channel::<TrackKey>();
    let (res_tx, res_rx) = channel();
    let hwnd_raw = hwnd.0 as usize;
    let _ = std::thread::Builder::new().name("islet-lyrics".into()).spawn(move || {
        // HttpClient is WinRT.
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let hwnd = HWND(hwnd_raw as *mut _);
        // Build the Chinese tables here rather than on the UI thread.
        let _ = crate::hanzi::to_traditional("");
        let _ = crate::hanzi::to_simplified("");
        let mut cache: Cache = Lru::new(CACHE_CAP);
        while let Ok(first) = req_rx.recv() {
            let key = newest(first, &req_rx);
            let is_online = || online.load(Ordering::SeqCst);
            let body = resolve(&key, is_online(), is_online, dir.as_deref(), &mut cache, http_get);
            if res_tx.send((key, body)).is_err() {
                break;
            }
            unsafe {
                let _ = PostMessageW(hwnd, WM_APP_LYRICS, WPARAM(0), LPARAM(0));
            }
        }
    });
    (req_tx, res_rx)
}

/// Block until `op` completes, cancelling it at `deadline` or when its
/// status cannot be read.
fn wait<T: RuntimeType + 'static, P: RuntimeType + 'static>(
    op: &IAsyncOperationWithProgress<T, P>,
    deadline: Instant,
) -> Option<T> {
    loop {
        let Ok(status) = op.Status() else {
            let _ = op.Cancel();
            return None;
        };
        match status {
            AsyncStatus::Completed => return op.GetResults().ok(),
            AsyncStatus::Started if Instant::now() < deadline => std::thread::sleep(HTTP_POLL),
            AsyncStatus::Started => {
                let _ = op.Cancel();
                return None;
            }
            _ => return None,
        }
    }
}

/// GET `url` with `User-Agent: islet/0.1`, no HTTP cache, no cookies and no
/// UI prompts; one 5s deadline for the whole request (headers and body);
/// `None` on any error or a non-2xx status.
/// Must run on a thread with WinRT initialised. Never logs the URL.
fn http_get(url: &str) -> Option<String> {
    http_get_with(url, &[])
}

/// `http_get` with extra request headers (name, value). Never logs them.
pub fn http_get_with(url: &str, extra: &[(&str, &str)]) -> Option<String> {
    let filter = HttpBaseProtocolFilter::new().ok()?;
    if let Ok(cc) = filter.CacheControl() {
        let _ = cc.SetReadBehavior(HttpCacheReadBehavior::NoCache);
        let _ = cc.SetWriteBehavior(HttpCacheWriteBehavior::NoCache);
    }
    let _ = filter.SetCookieUsageBehavior(HttpCookieUsageBehavior::NoCookies);
    // Never show credential or certificate prompts.
    let _ = filter.SetAllowUI(false);
    let client = HttpClient::Create(&filter).ok()?;
    let headers = client.DefaultRequestHeaders().ok()?;
    let ua = HSTRING::from(USER_AGENT);
    if !headers.UserAgent().ok()?.TryParseAdd(&ua).unwrap_or(false) {
        headers.Append(&HSTRING::from("User-Agent"), &ua).ok()?;
    }
    for (name, value) in extra {
        if !headers.TryAppendWithoutValidation(&HSTRING::from(*name), &HSTRING::from(*value)).unwrap_or(false) {
            return None;
        }
    }
    let uri = Uri::CreateUri(&HSTRING::from(url)).ok()?;
    let deadline = Instant::now() + HTTP_TIMEOUT;
    let resp = wait(&client.GetAsync(&uri).ok()?, deadline)?;
    if !resp.IsSuccessStatusCode().ok()? {
        return None;
    }
    let body = wait(&resp.Content().ok()?.ReadAsStringAsync().ok()?, deadline)?;
    Some(body.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(artist: &str, title: &str, dur: Option<u64>) -> TrackKey {
        TrackKey {
            artist: artist.into(),
            title: title.into(),
            album: "Alb".into(),
            duration_s: dur,
        }
    }

    #[test]
    fn sanitize_replaces_illegal_chars() {
        assert_eq!(sanitize_filename("AC/DC: What?"), "AC_DC_ What_");
        assert_eq!(sanitize_filename(" a. "), "a");
    }

    #[test]
    fn local_path_format() {
        let p = local_lrc_path(Path::new("music"), &key("AC/DC", "Song?", None));
        assert_eq!(p, Path::new("music").join("AC_DC - Song_.lrc"));
    }

    #[test]
    fn find_local_case_insensitive() {
        let dir = std::env::temp_dir().join(format!("islet-lrc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ac_dc - song.lrc"), "[00:01.00]hi").unwrap();
        let found = find_local(&dir, &key("AC/DC", "Song", None));
        let missing = find_local(&dir, &key("Other", "Song", None));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(found.as_deref(), Some("[00:01.00]hi"));
        assert_eq!(missing, None);
    }

    #[test]
    fn find_local_reads_big5_and_utf16_files() {
        let dir = temp_dir("lrc-enc");
        // 你好 in Big5, and 好 in UTF-16 LE with a BOM.
        let mut big5 = b"[00:01.00]".to_vec();
        big5.extend_from_slice(&[0xA7, 0x41, 0xA6, 0x6E]);
        std::fs::write(dir.join("A - B.lrc"), &big5).unwrap();
        let le: Vec<u8> = [0xFF, 0xFE].into_iter().chain("[00:01.00]好".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        std::fs::write(dir.join("c - d.lrc"), &le).unwrap();
        let exact = find_local(&dir, &key("A", "B", None));
        let scanned = find_local(&dir, &key("C", "D", None));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(exact.as_deref(), Some("[00:01.00]你好"));
        assert_eq!(scanned.as_deref(), Some("[00:01.00]好"));
    }

    #[test]
    fn scan_ci_matches_different_case() {
        let dir = std::env::temp_dir().join(format!("islet-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ac_dc - song.lrc"), "body").unwrap();
        let hit = scan_ci(&dir, "AC_DC - SONG.LRC");
        let miss = scan_ci(&dir, "other - song.lrc");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(hit.as_deref(), Some("body"));
        assert_eq!(miss, None);
    }

    #[test]
    fn scan_ci_no_match_none() {
        let dir = std::env::temp_dir().join(format!("islet-scan2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a - b.lrc"), "x").unwrap();
        let r = scan_ci(&dir, "c - d.lrc");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(r, None);
    }

    #[test]
    fn url_encodes_utf8() {
        let u = lrclib_url(&key("周杰倫", "a b&c", Some(215)));
        assert!(u.contains("artist_name=%E5%91%A8%E6%9D%B0%E5%80%AB"), "{u}");
        assert!(u.contains("track_name=a%20b%26c"), "{u}");
        assert!(u.ends_with("&duration=215"), "{u}");
    }

    #[test]
    fn url_omits_missing_duration() {
        assert!(!lrclib_url(&key("A", "B", None)).contains("duration"));
    }

    #[test]
    fn lrclib_prefers_synced() {
        let j = r#"{"instrumental":false,"plainLyrics":"p","syncedLyrics":"[00:01.00]hello"}"#;
        match parse_lrclib(j) {
            Some(LyricsBody::Synced(l)) => assert_eq!(l.lines[0].text, "hello"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn lrclib_plain_fallback() {
        let j = r#"{"plainLyrics":"just text","syncedLyrics":""}"#;
        match parse_lrclib(j) {
            Some(LyricsBody::Plain(s)) => assert_eq!(s, "just text"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn lrclib_instrumental_none() {
        let j = r#"{"instrumental":true,"plainLyrics":"x","syncedLyrics":"[00:01.00]x"}"#;
        assert!(parse_lrclib(j).is_none());
    }

    #[test]
    fn lrclib_garbage_none() {
        assert!(parse_lrclib("not json").is_none());
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("islet-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const LRCLIB_JSON: &str = r#"{"syncedLyrics":"[00:01.00]online"}"#;

    #[test]
    fn resolve_prefers_local_and_skips_network() {
        let dir = temp_dir("res-local");
        std::fs::write(dir.join("A - B.lrc"), "[00:02.00]local").unwrap();
        let mut cache = Lru::new(50);
        let mut calls = 0;
        let r = resolve(&key("A", "B", None), true, || true, Some(&dir), &mut cache, |_| {
            calls += 1;
            Some(LRCLIB_JSON.into())
        });
        let _ = std::fs::remove_dir_all(&dir);
        match r {
            Some(LyricsBody::Synced(l)) => assert_eq!(l.lines[0].text, "local"),
            other => panic!("{other:?}"),
        }
        assert_eq!(calls, 0);
    }

    #[test]
    fn resolve_offline_never_fetches() {
        let mut cache = Lru::new(50);
        let mut calls = 0;
        let r = resolve(&key("A", "B", None), false, || true, None, &mut cache, |_| {
            calls += 1;
            Some(LRCLIB_JSON.into())
        });
        assert!(r.is_none());
        assert_eq!(calls, 0);
    }

    #[test]
    fn resolve_online_fetches_lrclib_url() {
        let mut cache = Lru::new(50);
        let k = key("A", "B", Some(200));
        let mut seen = Vec::new();
        let r = resolve(&k, true, || true, Some(Path::new("Z:/islet-missing-dir")), &mut cache, |u| {
            seen.push(u.to_string());
            Some(LRCLIB_JSON.into())
        });
        assert_eq!(seen, vec![lrclib_url(&k)]);
        assert!(matches!(r, Some(LyricsBody::Synced(_))));
    }

    #[test]
    fn resolve_caches_hits_and_misses() {
        let mut cache = Lru::new(50);
        let calls = std::cell::Cell::new(0);
        let fetch = |_: &str| {
            calls.set(calls.get() + 1);
            None
        };
        let k = key("A", "B", None);
        assert!(resolve(&k, true, || true, None, &mut cache, fetch).is_none());
        let first = calls.get();
        assert!(first > 0);
        assert!(resolve(&k, true, || true, None, &mut cache, fetch).is_none());
        assert_eq!(calls.get(), first, "a network miss is not retried this run");
    }

    #[test]
    fn traditional_body_converts_chinese() {
        match traditional_body(&LyricsBody::Synced(parse_lrc("[00:01.00]我爱你的头发
[00:02.00]Love"))) {
            LyricsBody::Synced(l) => {
                assert_eq!(l.lines[0].text, "我愛你的頭髮");
                assert_eq!(l.lines[0].time_ms, 1000);
                assert_eq!(l.lines[1].text, "Love");
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(traditional_body(&LyricsBody::Plain("后来".into())), LyricsBody::Plain(p) if p == "後來"));
    }

    #[test]
    fn traditional_body_leaves_japanese_alone() {
        // 国 and 気 would change; a song with kana is Japanese.
        let jp = "[00:01.00]この国の空
[00:02.00]気持ち";
        match traditional_body(&LyricsBody::Synced(parse_lrc(jp))) {
            LyricsBody::Synced(l) => assert_eq!(l.lines[0].text, "この国の空"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn clean_title_drops_version_tags() {
        assert_eq!(clean_title("晴天 (Live)"), "晴天");
        assert_eq!(clean_title("告白氣球（電影版）"), "告白氣球");
        assert_eq!(clean_title("Song - Remastered 2011"), "Song");
        assert_eq!(clean_title("小幸運 - 電影《我的少女時代》主題曲"), "小幸運");
        assert_eq!(clean_title("Song [feat. X] (Live)"), "Song");
        assert_eq!(clean_title("【MV】"), "【MV】", "never empty");
        assert_eq!(clean_title("Plain"), "Plain");
    }

    #[test]
    fn search_urls() {
        assert_eq!(
            lrclib_search_url("晴天", Some("周杰倫")),
            "https://lrclib.net/api/search?track_name=%E6%99%B4%E5%A4%A9&artist_name=%E5%91%A8%E6%9D%B0%E5%80%AB"
        );
        assert_eq!(lrclib_search_url("a b", None), "https://lrclib.net/api/search?track_name=a%20b");
    }

    const SEARCH_JSON: &str = r#"[
        {"duration":100.0,"instrumental":false,"syncedLyrics":"[00:01.00]too short"},
        {"duration":201.4,"instrumental":true,"syncedLyrics":"[00:01.00]instrumental"},
        {"duration":200.6,"instrumental":false,"syncedLyrics":null,"plainLyrics":"plain one"},
        {"duration":199.0,"instrumental":false,"syncedLyrics":"[00:01.00]right one"}
    ]"#;

    #[test]
    fn search_picks_synced_with_matching_duration() {
        match parse_search(SEARCH_JSON, Some(200), false) {
            Some(LyricsBody::Synced(l)) => assert_eq!(l.lines[0].text, "right one"),
            other => panic!("{other:?}"),
        }
        // Without a duration: the first synced one that is not instrumental.
        match parse_search(SEARCH_JSON, None, false) {
            Some(LyricsBody::Synced(l)) => assert_eq!(l.lines[0].text, "too short"),
            other => panic!("{other:?}"),
        }
        assert!(parse_search(SEARCH_JSON, Some(400), false).is_none());
        assert!(parse_search("[]", Some(200), false).is_none());
        assert!(parse_search("garbage", Some(200), false).is_none());
    }

    #[test]
    fn search_plain_when_no_synced() {
        let j = r#"[{"duration":200.0,"plainLyrics":"words"}]"#;
        assert!(matches!(parse_search(j, Some(200), false), Some(LyricsBody::Plain(s)) if s == "words"));
    }

    const PINYIN: &str = "[00:05.33] Ai mei rang ren shou jin wei qu";
    const HANZI: &str = "[00:05.33]暧昧让人受尽委屈";

    fn hit(dur: f64, synced: &str) -> String {
        format!(r#"{{"duration":{dur},"syncedLyrics":{}}}"#, serde_json::to_string(synced).unwrap())
    }

    #[test]
    fn search_prefers_chinese_characters_over_pinyin() {
        let j = format!("[{},{}]", hit(250.0, PINYIN), hit(250.0, HANZI));
        match parse_search(&j, Some(250), true) {
            Some(LyricsBody::Synced(l)) => assert_eq!(l.lines[0].text, "暧昧让人受尽委屈"),
            other => panic!("{other:?}"),
        }
        // Not asked for (title without Chinese): the first one, as before.
        match parse_search(&j, Some(250), false) {
            Some(LyricsBody::Synced(l)) => assert!(l.lines[0].text.starts_with("Ai mei")),
            other => panic!("{other:?}"),
        }
        // Only pinyin: still better than nothing.
        let only = format!("[{}]", hit(250.0, PINYIN));
        assert!(matches!(parse_search(&only, Some(250), true), Some(LyricsBody::Synced(_))));
    }

    #[test]
    fn pinyin_from_get_keeps_looking_for_chinese() {
        // LRCLIB's exact entry for 曖昧 (Rainie Yang) is pinyin; the Chinese
        // lyrics only turn up under the Simplified title 暧昧.
        let mut cache = Lru::new(50);
        let k = key("Rainie Yang", "曖昧", Some(250));
        let mut seen = 0;
        let r = resolve(&k, true, || true, None, &mut cache, |u| {
            seen += 1;
            if u.contains("/api/get") {
                Some(format!(r#"{{"syncedLyrics":{}}}"#, serde_json::to_string(PINYIN).unwrap()))
            } else if u == lrclib_search_url("暧昧", None) {
                Some(format!("[{}]", hit(250.0, HANZI)))
            } else {
                Some(format!("[{}]", hit(250.0, PINYIN)))
            }
        });
        assert_eq!(seen, 4);
        match r {
            Some(LyricsBody::Synced(l)) => assert_eq!(l.lines[0].text, "暧昧让人受尽委屈"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn pinyin_is_kept_when_nothing_better_turns_up() {
        let mut cache = Lru::new(50);
        let k = key("Rainie Yang", "曖昧", Some(250));
        let r = resolve(&k, true, || true, None, &mut cache, |u| {
            if u.contains("/api/get") {
                Some(format!(r#"{{"syncedLyrics":{}}}"#, serde_json::to_string(PINYIN).unwrap()))
            } else {
                Some("[]".into())
            }
        });
        assert!(matches!(r, Some(LyricsBody::Synced(l)) if l.lines[0].text.starts_with("Ai mei")));
    }

    #[test]
    fn resolve_falls_back_to_search() {
        let mut cache = Lru::new(50);
        let k = key("Jay Chou", "晴天 (Live)", Some(199));
        let mut seen = Vec::new();
        let r = resolve(&k, true, || true, None, &mut cache, |u| {
            seen.push(u.to_string());
            if u.contains("/api/search") && !u.contains("artist_name") {
                Some(r#"[{"duration":200.0,"syncedLyrics":"[00:01.00]found"}]"#.into())
            } else if u.contains("/api/search") {
                Some("[]".into())
            } else {
                None // /api/get: 404
            }
        });
        assert_eq!(
            seen,
            vec![
                lrclib_url(&k),
                lrclib_search_url("晴天", Some("Jay Chou")),
                lrclib_search_url("晴天", None),
            ]
        );
        assert!(matches!(r, Some(LyricsBody::Synced(l)) if l.lines[0].text == "found"));
    }

    #[test]
    fn title_only_search_needs_a_duration() {
        let mut cache = Lru::new(50);
        let mut seen = Vec::new();
        let r = resolve(&key("A", "B", None), true, || true, None, &mut cache, |u| {
            seen.push(u.to_string());
            None
        });
        assert!(r.is_none());
        assert_eq!(seen, vec![lrclib_url(&key("A", "B", None)), lrclib_search_url("B", Some("A"))]);
    }

    #[test]
    fn simplified_title_is_searched_last() {
        let mut cache = Lru::new(50);
        let k = key("周杰倫", "告白氣球", Some(215));
        let mut seen = Vec::new();
        let r = resolve(&k, true, || true, None, &mut cache, |u| {
            seen.push(u.to_string());
            if u == lrclib_search_url("告白气球", None) {
                Some(r#"[{"duration":215.0,"syncedLyrics":"[00:01.00]s"}]"#.into())
            } else {
                None
            }
        });
        assert_eq!(seen.len(), 4, "{seen:?}");
        assert_eq!(seen[3], lrclib_search_url("告白气球", None));
        assert!(matches!(r, Some(LyricsBody::Synced(_))));
    }

    #[test]
    fn synced_search_beats_plain_get() {
        let mut cache = Lru::new(50);
        let k = key("A", "B", Some(200));
        let r = resolve(&k, true, || true, None, &mut cache, |u| {
            if u.contains("/api/get") {
                Some(r#"{"plainLyrics":"plain"}"#.into())
            } else {
                Some(r#"[{"duration":200.0,"syncedLyrics":"[00:01.00]synced"}]"#.into())
            }
        });
        assert!(matches!(r, Some(LyricsBody::Synced(_))));
        // Nothing synced anywhere: the plain lyrics from /api/get.
        let mut cache = Lru::new(50);
        let r = resolve(&k, true, || true, None, &mut cache, |u| {
            if u.contains("/api/get") { Some(r#"{"plainLyrics":"plain"}"#.into()) } else { Some("[]".into()) }
        });
        assert!(matches!(r, Some(LyricsBody::Plain(p)) if p == "plain"));
    }

    #[test]
    fn opting_out_between_requests_stops_the_search() {
        let mut cache = Lru::new(50);
        let k = key("A", "B", Some(200));
        let checks = std::cell::Cell::new(0);
        let mut calls = 0;
        let r = resolve(
            &k,
            true,
            || {
                checks.set(checks.get() + 1);
                checks.get() == 1
            },
            None,
            &mut cache,
            |_| {
                calls += 1;
                None
            },
        );
        assert!(r.is_none());
        assert_eq!(calls, 1, "only the request made before the opt-out");
        // Not cached: opting in again looks it up.
        let mut again = 0;
        resolve(&k, true, || true, None, &mut cache, |_| {
            again += 1;
            None
        });
        assert!(again > 0);
    }

    #[test]
    fn offline_miss_does_not_block_online_lookup() {
        let mut cache = Lru::new(50);
        let k = key("A", "B", None);
        assert!(resolve(&k, false, || true, None, &mut cache, |_| panic!("offline fetch")).is_none());
        let r = resolve(&k, true, || true, None, &mut cache, |_| Some(LRCLIB_JSON.into()));
        assert!(matches!(r, Some(LyricsBody::Synced(_))));
    }

    #[test]
    fn blank_artist_or_title_is_never_looked_up() {
        let dir = temp_dir("res-blank");
        std::fs::write(dir.join("A - .lrc"), "[00:02.00]local").unwrap();
        std::fs::write(dir.join(" - B.lrc"), "[00:02.00]local").unwrap();
        let mut cache = Lru::new(50);
        for k in [key("A", "  ", None), key("", "B", None), key(" 	", "B", Some(10))] {
            assert!(!k.is_searchable());
            let r = resolve(&k, true, || true, Some(&dir), &mut cache, |_| panic!("fetched {k:?}"));
            assert!(r.is_none(), "{k:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(key("A", "B", None).is_searchable());
    }

    #[test]
    fn online_turned_off_before_fetch_sends_nothing() {
        let mut cache = Lru::new(50);
        let k = key("A", "B", None);
        let r = resolve(&k, true, || false, None, &mut cache, |_| panic!("fetched after opt-out"));
        assert!(r.is_none());
        // Nothing was cached for it: opting in again does look it up.
        let mut calls = 0;
        let r = resolve(&k, true, || true, None, &mut cache, |_| {
            calls += 1;
            Some(LRCLIB_JSON.into())
        });
        assert_eq!(calls, 1);
        assert!(matches!(r, Some(LyricsBody::Synced(_))));
    }

    #[test]
    fn worker_rechecks_online_flag() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        // Online is off by the time the worker runs: a key with no local
        // file must come back empty (http_get would otherwise be tried).
        let flag = Arc::new(AtomicBool::new(false));
        let dir = temp_dir("worker-flag");
        let (tx, rx) = spawn_worker_in(HWND::default(), Some(dir.clone()), flag.clone());
        let k = key("islet-no-such-artist", "islet-no-such-song", None);
        tx.send(k.clone()).unwrap();
        let (rk, body) = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(rk, k);
        assert!(body.is_none());
        assert!(!flag.load(Ordering::SeqCst));
    }

    #[test]
    fn newest_takes_last_queued() {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(2).unwrap();
        tx.send(3).unwrap();
        assert_eq!(newest(1, &rx), 3);
        assert_eq!(newest(4, &rx), 4);
    }

    #[test]
    fn worker_reads_local_dir_offline() {
        let dir = temp_dir("worker");
        std::fs::write(dir.join("YUI - feel my soul.lrc"), "[00:01.00]x\n[00:03.00]y").unwrap();
        let offline = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = spawn_worker_in(HWND::default(), Some(dir.clone()), offline);
        let k = key("YUI", "feel my soul", None);
        tx.send(key("Other", "Song", None)).unwrap();
        tx.send(k.clone()).unwrap();
        let mut got = None;
        while let Ok((rk, body)) = rx.recv_timeout(std::time::Duration::from_secs(5)) {
            if rk == k {
                got = Some(body);
                break;
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        match got {
            Some(Some(LyricsBody::Synced(l))) => assert_eq!(l.lines.len(), 2),
            other => panic!("{other:?}"),
        }
    }

    /// Hits lrclib.net. Run explicitly: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn http_get_lrclib_live() {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let k = TrackKey { artist: "YUI".into(), title: "feel my soul".into(), album: String::new(), duration_s: None };
        let url = format!(
            "https://lrclib.net/api/get?artist_name={}&track_name={}",
            percent_encode(&k.artist),
            percent_encode(&k.title)
        );
        let body = http_get(&url).expect("response");
        match parse_lrclib(&body) {
            Some(LyricsBody::Synced(l)) => println!("synced lines: {}", l.lines.len()),
            other => panic!("expected synced lyrics: {other:?}"),
        }
    }

    #[test]
    fn lru_evicts_oldest() {
        let mut c = Lru::new(2);
        c.put("a", 1);
        c.put("b", 2);
        assert_eq!(c.get(&"a"), Some(&1));
        c.put("c", 3);
        assert_eq!(c.get(&"b"), None);
        assert_eq!(c.get(&"a"), Some(&1));
        assert_eq!(c.get(&"c"), Some(&3));
    }
}
