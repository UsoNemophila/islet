//! Jumping from the player to the app that plays: which executable an SMTC
//! source id names, whether it is a browser, and which tab is the song's.
//! The Win32 side is in `jump_win`.

/// The executable (lowercase file name) behind an SMTC source id:
/// `Spotify.exe`, a Store app's `Package!App`, `Chrome`, `MSEdge`, or
/// Firefox's install hash (16 hex digits).
pub fn exe_for(app_id: &str) -> Option<String> {
    let id = app_id.trim();
    let id = id.rsplit('!').next().unwrap_or(id);
    let name = id.rsplit(['\\', '/']).next().unwrap_or(id).trim().to_lowercase();
    if name.is_empty() {
        return None;
    }
    if name.len() == 16 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some("firefox.exe".into());
    }
    Some(if name.ends_with(".exe") { name } else { format!("{name}.exe") })
}

const BROWSERS: [&str; 6] = ["chrome.exe", "msedge.exe", "firefox.exe", "brave.exe", "opera.exe", "vivaldi.exe"];

pub fn is_browser(exe: &str) -> bool {
    BROWSERS.contains(&exe)
}

/// The tab shows the song: its name contains the title, ignoring case
/// (sites add counts and suffixes such as `(3) … - YouTube`). An empty
/// title matches nothing.
pub fn tab_matches(tab_name: &str, title: &str) -> bool {
    let title = visible(title);
    let title = title.trim();
    !title.is_empty() && visible(tab_name).contains(title)
}

/// Lowercase, without invisible formatting marks: zero-width spaces and
/// joiners, direction marks, embeddings and isolates (Firefox wraps
/// YouTube's `@handle` in U+202A … U+202C), word joiners, BOM.
fn visible(s: &str) -> String {
    s.chars()
        .filter(|&c| !matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}'))
        .collect::<String>()
        .to_lowercase()
}

/// How to bring back an app whose window is closed to the tray.
pub fn relaunch_uri(exe: &str) -> Option<&'static str> {
    (exe == "spotify.exe").then_some("spotify:")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_ids_map_to_executables() {
        assert_eq!(exe_for("Spotify.exe").as_deref(), Some("spotify.exe"));
        assert_eq!(exe_for("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify").as_deref(), Some("spotify.exe"));
        assert_eq!(exe_for("Chrome").as_deref(), Some("chrome.exe"));
        assert_eq!(exe_for("MSEdge").as_deref(), Some("msedge.exe"));
        assert_eq!(exe_for("308046B0AF4A39CB").as_deref(), Some("firefox.exe"));
        assert_eq!(exe_for(r"C:\Apps\foobar2000.exe").as_deref(), Some("foobar2000.exe"));
        assert_eq!(exe_for("  ").as_deref(), None);
    }

    #[test]
    fn browsers_are_known() {
        for b in ["chrome.exe", "msedge.exe", "firefox.exe", "brave.exe", "opera.exe", "vivaldi.exe"] {
            assert!(is_browser(b), "{b}");
        }
        assert!(!is_browser("spotify.exe"));
    }

    #[test]
    fn tabs_match_the_song_title() {
        assert!(tab_matches("Lofi beats - YouTube", "Lofi beats"));
        assert!(tab_matches("(3) Lofi Beats - YouTube - Audio playing", "lofi beats"));
        assert!(tab_matches("立即收聽 - YouTube", " 立即收聽 "));
        assert!(!tab_matches("Other video - YouTube", "Lofi beats"));
        assert!(!tab_matches("Anything - YouTube", ""));
        assert!(!tab_matches("Anything - YouTube", "   "));
    }

    #[test]
    fn invisible_direction_marks_are_ignored() {
        // Firefox wraps YouTube's `@handle` in U+202A … U+202C; SMTC's title has none.
        let tab = "【🔴LIVE直播中】九合一直擊全台投票特別報導 20261128 \u{202A}@中天新聞CtiNews\u{202C} - YouTube";
        let title = "【🔴LIVE直播中】九合一直擊全台投票特別報導 20261128 @中天新聞CtiNews";
        assert!(tab_matches(tab, title));
        assert!(tab_matches("a\u{200B}b - YouTube", "a\u{2066}b\u{2069}"));
        assert!(!tab_matches("Anything", "\u{202A}\u{202C}"), "only marks = empty");
    }

    #[test]
    fn only_spotify_is_reopened() {
        assert_eq!(relaunch_uri("spotify.exe"), Some("spotify:"));
        assert_eq!(relaunch_uri("chrome.exe"), None);
    }
}
