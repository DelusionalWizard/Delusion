pub struct Language {
    pub tag: &'static str,
    pub name: &'static str,
    pub game: bool,
}

pub const LANGUAGES: &[Language] = &[
    Language {
        tag: "en-US",
        name: "English",
        game: true,
    },
    Language {
        tag: "pt-BR",
        name: "Português (Brasil)",
        game: true,
    },
    Language {
        tag: "es-ES",
        name: "Español",
        game: true,
    },
    Language {
        tag: "fr-FR",
        name: "Français",
        game: true,
    },
    Language {
        tag: "de-DE",
        name: "Deutsch",
        game: true,
    },
    Language {
        tag: "pl-PL",
        name: "Polski",
        game: true,
    },
    Language {
        tag: "ru-RU",
        name: "Русский",
        game: true,
    },
    Language {
        tag: "it-IT",
        name: "Italiano",
        game: true,
    },
    Language {
        tag: "hi-IN",
        name: "हिन्दी",
        game: false,
    },
    Language {
        tag: "tr-TR",
        name: "Türkçe",
        game: false,
    },
    Language {
        tag: "cs-CZ",
        name: "Čeština",
        game: false,
    },
    Language {
        tag: "hu-HU",
        name: "Magyar",
        game: false,
    },
    Language {
        tag: "vi-VN",
        name: "Tiếng Việt",
        game: false,
    },
    Language {
        tag: "zh-CN",
        name: "简体中文",
        game: true,
    },
];

pub fn find(tag: &str) -> Option<&'static Language> {
    LANGUAGES
        .iter()
        .find(|language| language.tag.eq_ignore_ascii_case(tag.trim()))
}

pub fn game_tag(tag: &str) -> Option<&'static str> {
    find(tag)
        .filter(|language| language.game)
        .map(|language| language.tag)
}
