//! Decode lyric files that are not UTF-8: UTF-16 (with a BOM), and the two
//! common Chinese code pages, Big5 (950) and GBK (936).

use windows::Win32::Globalization::{MultiByteToWideChar, MB_ERR_INVALID_CHARS};

const CP_BIG5: u32 = 950;
const CP_GBK: u32 = 936;

/// Decode the bytes of a text file: a UTF-8 or UTF-16 BOM decides; else
/// UTF-8 when it is valid; else whichever of Big5 and GBK decodes cleanly
/// and looks least like a wrong guess (see `oddness`), GBK on a tie; else
/// lossy UTF-8. The BOM is never part of the result.
pub fn decode_text(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(rest, u16::from_le_bytes);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(rest, u16::from_be_bytes);
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    let gbk = code_page(CP_GBK, bytes);
    let big5 = code_page(CP_BIG5, bytes);
    match (gbk, big5) {
        (Some(g), Some(b)) => {
            if oddness(&b) < oddness(&g) {
                b
            } else {
                g
            }
        }
        (Some(g), None) => g,
        (None, Some(b)) => b,
        (None, None) => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn utf16(bytes: &[u8], word: fn([u8; 2]) -> u16) -> String {
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| word([c[0], c[1]])).collect();
    String::from_utf16_lossy(&units)
}

/// Strict decode in a Windows code page; `None` when any byte is invalid.
fn code_page(cp: u32, bytes: &[u8]) -> Option<String> {
    unsafe {
        let n = MultiByteToWideChar(cp, MB_ERR_INVALID_CHARS, bytes, None);
        if n <= 0 {
            return None;
        }
        let mut wide = vec![0u16; n as usize];
        let n = MultiByteToWideChar(cp, MB_ERR_INVALID_CHARS, bytes, Some(&mut wide));
        if n <= 0 {
            return None;
        }
        wide.truncate(n as usize);
        String::from_utf16(&wide).ok()
    }
}

/// How many characters look like a wrong code page: kana, private use,
/// Cyrillic, Greek, box drawing. Big5 text read as GBK lands on GB2312's
/// kana rows and GBK's private-use rows (Big5's most common characters,
/// such as 的 and 不, sit there); GBK text read as Big5 rarely gets this far,
/// since Big5 lacks the rows of 前, 請, 人 and 日.
pub(crate) fn oddness(s: &str) -> usize {
    s.chars()
        .filter(|&c| {
            matches!(c as u32,
                0x0370..=0x04FF    // Greek, Cyrillic
                | 0x2500..=0x257F  // box drawing
                | 0x3040..=0x30FF  // kana
                | 0xE000..=0xF8FF  // private use
            )
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Globalization::{WideCharToMultiByte, WC_NO_BEST_FIT_CHARS};

    fn encode(cp: u32, s: &str) -> Vec<u8> {
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let n = WideCharToMultiByte(cp, WC_NO_BEST_FIT_CHARS, &wide, None, None, None);
            let mut out = vec![0u8; n as usize];
            WideCharToMultiByte(cp, WC_NO_BEST_FIT_CHARS, &wide, Some(&mut out), None, None);
            out
        }
    }

    const BIG5_TEXT: &str = "[00:01.00]我愛你的眼睛\n[00:05.00]請你不要走，留在我身邊";
    const GBK_TEXT: &str = "[00:01.00]我爱你的眼睛\n[00:05.00]请你不要走，留在我身边";

    #[test]
    fn utf8_passes_through() {
        assert_eq!(decode_text("[00:01.00]你好".as_bytes()), "[00:01.00]你好");
    }

    #[test]
    fn utf8_bom_is_dropped() {
        let mut b = vec![0xEF, 0xBB, 0xBF];
        b.extend_from_slice("你好".as_bytes());
        assert_eq!(decode_text(&b), "你好");
    }

    #[test]
    fn utf16_le_and_be_with_bom() {
        let le: Vec<u8> = [0xFF, 0xFE].into_iter().chain("你好a".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let be: Vec<u8> = [0xFE, 0xFF].into_iter().chain("你好a".encode_utf16().flat_map(u16::to_be_bytes)).collect();
        assert_eq!(decode_text(&le), "你好a");
        assert_eq!(decode_text(&be), "你好a");
    }

    #[test]
    fn big5_file() {
        assert_eq!(decode_text(&encode(950, BIG5_TEXT)), BIG5_TEXT);
    }

    #[test]
    fn gbk_file() {
        assert_eq!(decode_text(&encode(936, GBK_TEXT)), GBK_TEXT);
    }

    #[test]
    fn short_lines_in_each() {
        // No GBK rows that Big5 lacks, so both decodings are valid.
        for s in ["我爱你", "你好", "我們的歌", "我爱你的歌"] {
            for cp in [936, 950] {
                let b = encode(cp, s);
                if String::from_utf8(b.clone()).is_ok() {
                    continue;
                }
                let back = decode_text(&b);
                // Only check pairs the code page can actually encode.
                if !b.contains(&b'?') {
                    assert_eq!(back, s, "cp {cp}");
                }
            }
        }
    }

    #[test]
    fn ascii_only_is_unchanged() {
        assert_eq!(decode_text(b"[00:01.00]hello"), "[00:01.00]hello");
    }
}
