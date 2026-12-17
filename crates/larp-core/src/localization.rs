use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::OnceLock;

use crate::languages::LANGUAGES;

const TEXT: &str = include_str!("locales.tsv");

struct Catalog {
    phrases: HashMap<&'static str, Vec<&'static str>>,
    templates: Vec<Template>,
}

// Formatting tokens retain their Rust spelling in the catalog. The renderer
// binds them to the values already formatted by the caller, including paths,
// device names, environment variables and system error details.
struct Template {
    parts: Vec<&'static str>,
    slots: Vec<&'static str>,
    phrases: Vec<&'static str>,
}

fn parts(mut text: &str) -> (Vec<&str>, Vec<&str>) {
    let mut parts = Vec::new();
    let mut slots = Vec::new();
    while let Some((prefix, rest)) = text.split_once('{') {
        let Some((slot, tail)) = rest.split_once('}') else {
            break;
        };
        if slot.contains('{') || slot.contains(char::is_whitespace) {
            break;
        }
        parts.push(prefix);
        slots.push(slot);
        text = tail;
    }
    parts.push(text);
    (parts, slots)
}

fn match_values<'a>(parts: &[&str], message: &'a str) -> Option<Vec<&'a str>> {
    let mut rest = message.strip_prefix(parts[0])?;
    rest = rest.strip_suffix(parts.last()?)?;
    let mut values = Vec::with_capacity(parts.len() - 1);
    for separator in &parts[1..parts.len() - 1] {
        let (value, tail) = rest.split_once(separator)?;
        values.push(value);
        rest = tail;
    }
    values.push(rest);
    Some(values)
}

fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let mut phrases = HashMap::new();
        let mut templates = Vec::new();
        for line in TEXT
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
        {
            let row: Vec<_> = line.split('\t').collect();
            let Some(source) = row.first().copied() else {
                continue;
            };
            let (parts, slots) = parts(source);
            if !slots.is_empty()
                && parts.iter().map(|part| part.len()).sum::<usize>() >= 7
                && parts[1..parts.len() - 1]
                    .iter()
                    .all(|part| !part.is_empty())
            {
                templates.push(Template {
                    parts,
                    slots,
                    phrases: row.clone(),
                });
            }
            phrases.insert(source, row);
        }
        templates.sort_by_key(|template| {
            std::cmp::Reverse(template.parts.iter().map(|part| part.len()).sum::<usize>())
        });
        Catalog { phrases, templates }
    })
}

#[derive(Clone, Copy, Default)]
pub struct Locale(usize);

impl Locale {
    pub fn from_tag(tag: &str) -> Self {
        Self(
            LANGUAGES
                .iter()
                .position(|language| language.tag.eq_ignore_ascii_case(tag.trim()))
                .unwrap_or(0),
        )
    }

    pub fn tag(self) -> &'static str {
        LANGUAGES[self.0].tag
    }

    pub fn text<'a>(self, message: &'a str) -> &'a str {
        if self.0 == 0 {
            return message;
        }
        catalog()
            .phrases
            .get(message)
            .and_then(|row| row.get(self.0))
            .copied()
            .filter(|translated| !translated.is_empty())
            .unwrap_or(message)
    }

    pub fn message<'a>(self, message: &'a str) -> Cow<'a, str> {
        // Launcher help assembles separate catalog entries into one block.
        // Match each paragraph before a template can consume the rest.
        if self.0 != 0 && message.contains("\n\n") {
            let paragraphs = message.split("\n\n").map(|part| self.render(part, 2)).collect::<Vec<_>>();
            return Cow::Owned(paragraphs.join("\n\n"));
        }
        self.render(message, 2)
    }

    fn render<'a>(self, message: &'a str, depth: u8) -> Cow<'a, str> {
        let direct = self.text(message);
        if self.0 == 0 || direct != message || message.len() < 7 || depth == 0 {
            return Cow::Borrowed(direct);
        }
        for pattern in &catalog().templates {
            let Some(values) = match_values(&pattern.parts, message) else {
                continue;
            };
            let Some(translated) = pattern.phrases.get(self.0) else {
                continue;
            };
            let (literals, slots) = parts(translated);
            if slots.len() != values.len() {
                continue;
            }
            let mut used = vec![false; values.len()];
            let mut rendered = String::new();
            for (n, slot) in slots.into_iter().enumerate() {
                let Some(at) = pattern
                    .slots
                    .iter()
                    .enumerate()
                    .position(|(i, key)| !used[i] && key == &slot)
                else {
                    break;
                };
                used[at] = true;
                rendered.push_str(literals[n]);
                rendered.push_str(&self.render(values[at], depth - 1));
            }
            if used.iter().all(|was_used| *was_used) {
                rendered.push_str(literals.last().expect("final literal"));
                return Cow::Owned(rendered);
            }
        }
        Cow::Borrowed(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_locale_has_each_phrase() {
        assert_eq!(
            TEXT.lines()
                .next()
                .unwrap()
                .trim_start_matches("# ")
                .split('\t')
                .collect::<Vec<_>>(),
            LANGUAGES
                .iter()
                .map(|language| language.tag)
                .collect::<Vec<_>>()
        );
        assert_eq!(catalog().phrases.len() + 1, TEXT.lines().count());
        for (&key, row) in &catalog().phrases {
            assert_eq!(row.len(), LANGUAGES.len(), "{key}");
            assert!(row.iter().all(|field| !field.trim().is_empty()), "{key}");
        }
        assert_eq!(Locale::from_tag("hi-in").text("Play"), "खेलें");
        assert_eq!(Locale::from_tag("zh-CN").text("Languages"), "语言");
    }

    #[test]
    fn translated_help_and_key_names_survive_combined_paragraphs() {
        for language in LANGUAGES {
            let locale = Locale::from_tag(language.tag);
            let expected = format!("{}\n\n{}", locale.text("Jump / vault"), locale.text("Driving: fire"));
            assert_eq!(locale.message("Jump / vault\n\nDriving: fire"), expected);
            for key in ["Esc", "Mouse1", "WheelUp", "Delusion.zip", "SDL_GetError"] {
                assert_eq!(locale.text(key), key);
            }
        }
    }

    #[test]
    fn formatted_errors_keep_their_details() {
        let text = "Couldn't save controller profiles (C:\\Games\\bindings.ini).";
        let rendered = Locale::from_tag("pt-BR").message(text);
        assert_ne!(rendered, text);
        assert!(rendered.contains("C:\\Games\\bindings.ini"));
        assert_eq!(Locale::default().message(text), text);
    }
}
