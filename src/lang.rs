//! Interface language: English, Portuguese or Spanish, following Windows unless told otherwise.

use std::sync::atomic::{AtomicU8, Ordering};

use windows::Win32::Globalization::GetUserDefaultUILanguage;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Lang {
    En = 1,
    Pt = 2,
    Es = 3,
}

impl Lang {
    pub const ALL: [Lang; 3] = [Lang::En, Lang::Pt, Lang::Es];

    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Pt => "pt",
            Lang::Es => "es",
        }
    }

    pub fn parse(code: &str) -> Option<Lang> {
        Lang::ALL.into_iter().find(|lang| lang.code() == code)
    }

    fn from_windows(id: u16) -> Lang {
        // The low 10 bits are the language; the rest is the country.
        match id & 0x3FF {
            0x16 => Lang::Pt,
            0x0A => Lang::Es,
            _ => Lang::En,
        }
    }
}

static CHOSEN: AtomicU8 = AtomicU8::new(0);

pub fn set(lang: Lang) {
    CHOSEN.store(lang as u8, Ordering::Relaxed);
}

pub fn current() -> Lang {
    match CHOSEN.load(Ordering::Relaxed) {
        1 => Lang::En,
        2 => Lang::Pt,
        3 => Lang::Es,
        _ => Lang::from_windows(unsafe { GetUserDefaultUILanguage() }),
    }
}

/// Picks the text for the current language.
pub fn tr(en: &'static str, pt: &'static str, es: &'static str) -> &'static str {
    match current() {
        Lang::En => en,
        Lang::Pt => pt,
        Lang::Es => es,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_windows_language() {
        for (id, lang) in [
            (0x0416, Lang::Pt), // Brazil
            (0x0816, Lang::Pt), // Portugal
            (0x080A, Lang::Es), // Mexico
            (0x0C0A, Lang::Es), // Spain
            (0x0409, Lang::En),
            (0x0411, Lang::En), // Japanese falls back to English
        ] {
            assert_eq!(Lang::from_windows(id), lang, "{id:#06x}");
        }
    }

    #[test]
    fn parses_only_known_codes() {
        assert_eq!(Lang::parse("es"), Some(Lang::Es));
        assert_eq!(Lang::parse("fr"), None);
    }
}
