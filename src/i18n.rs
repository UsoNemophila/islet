//! The interface language: Traditional Chinese or English. Text is written
//! where it is drawn as a pair, `t("設定", "Settings")`; text built with
//! numbers branches on `en()`. The language lives on the UI thread (each
//! test thread has its own, so tests may switch it freely).

use std::cell::Cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Zh,
    En,
}

impl Lang {
    /// As saved in `config.json` (`language`): 0 Chinese, 1 English;
    /// anything else is Chinese.
    pub fn from_u8(v: u8) -> Lang {
        if v == 1 { Lang::En } else { Lang::Zh }
    }

    pub fn as_u8(self) -> u8 {
        match self {
            Lang::Zh => 0,
            Lang::En => 1,
        }
    }
}

thread_local! {
    static LANG: Cell<Lang> = const { Cell::new(Lang::Zh) };
}

pub fn set(lang: Lang) {
    LANG.set(lang);
}

pub fn get() -> Lang {
    LANG.get()
}

pub fn en() -> bool {
    get() == Lang::En
}

/// `zh` or `en`, whichever the interface uses.
pub fn t(zh: &'static str, en: &'static str) -> &'static str {
    if self::en() { en } else { zh }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_text_of_the_language_set() {
        set(Lang::Zh);
        assert_eq!(t("設定", "Settings"), "設定");
        assert!(!en());
        set(Lang::En);
        assert_eq!(t("設定", "Settings"), "Settings");
        assert!(en());
        set(Lang::Zh);
    }

    #[test]
    fn saved_values_round_trip_and_unknown_is_chinese() {
        for l in [Lang::Zh, Lang::En] {
            assert_eq!(Lang::from_u8(l.as_u8()), l);
        }
        assert_eq!(Lang::from_u8(7), Lang::Zh);
    }
}
