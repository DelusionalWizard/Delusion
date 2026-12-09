//! The settings file as the launcher reads and writes it (`larp settings`), through the same
//! parsing, values and writing as the menu over the game (F10) and the start ([`super::load`]):
//! one validation for both. A launcher's change names the value it last saw; where the file
//! holds another (changed in the game since), the file's newer value stays.

use std::path::Path;

use larp_game::settings::{DEPENDS, Page, SETTINGS, Setting, When};

use super::{Pick, file, parse, save};

/// One option of the file, as `larp settings list` prints it.
pub struct Listed {
    pub def: &'static Setting,
    /// `picture` or `untested`.
    pub section: &'static str,
    /// When a change reaches the game: `now`, `reset` (the title makes its renderer's
    /// resources again, in the game) or `start` (the next start).
    pub when: &'static str,
    /// The sentence the file's comment and the menu give.
    pub when_text: String,
    /// `default`, then every choice's text.
    pub values: Vec<&'static str>,
    /// The file's value (one of `values`), or `default` where it holds none or one not valid.
    pub value: &'static str,
    /// The file's text where it is not a value of the option.
    pub invalid: Option<String>,
    /// What `default` means for it.
    pub default_is: String,
    /// The option it depends on and the values with which it does something ([`DEPENDS`]).
    pub needs: Option<(&'static str, &'static [&'static str])>,
}

/// The file's text, or the text the start writes when there is none.
fn read(path: &Path) -> std::io::Result<String> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(file::default_text()),
        Err(e) => Err(e),
    }
}

/// The file's value of `def` as its pick: `None` where there is no line, `Some(Err(text))`
/// where the line's value is not one of the option's.
fn file_pick(f: &file::File, def: &Setting) -> Option<Result<Pick, String>> {
    let e = f.entries().filter(|e| e.key == def.key).last()?;
    Some(parse(def, e.value).ok_or_else(|| e.value.to_owned()))
}

fn text(def: &Setting, pick: Pick) -> &'static str {
    pick.map_or("default", |i| def.choices[i].text)
}

/// Every option the file holds (those given at the launch alone are not in it).
pub fn list(path: &Path) -> std::io::Result<Vec<Listed>> {
    let f = file::File::parse(&read(path)?);
    Ok(SETTINGS
        .iter()
        .filter(|d| !d.at_launch())
        .map(|def| {
            let (value, invalid) = match file_pick(&f, def) {
                None => ("default", None),
                Some(Ok(p)) => (text(def, p), None),
                Some(Err(t)) => ("default", Some(t)),
            };
            Listed {
                def,
                section: file::section(def.page),
                when: match def.when {
                    When::Now => "now",
                    When::Reset => "reset",
                    When::Start(_) => "start",
                },
                when_text: file::when(def.when),
                values: std::iter::once("default").chain(def.choices.iter().map(|c| c.text)).collect(),
                value,
                invalid,
                default_is: def.target.layer_default().map_or_else(|| "the game's own value".to_owned(), str::to_owned),
                needs: DEPENDS.iter().find(|d| d.0 == def.key).map(|d| (d.1, d.2)),
            }
        })
        .collect())
}

/// What became of one asked change.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Set,
    /// The file held that value already.
    Unchanged,
    /// The file holds another value than the one the change was made from (the game changed it
    /// since): kept, with its text.
    Newer(String),
    /// Not one of the option's values.
    Invalid(String),
    Unknown,
    /// Given at the launch alone (its variable), not in the file.
    AtLaunch,
}

/// Sets `(key, value, seen)` changes in the file, each checked as the start and the menu
/// check it; `seen`, the value the change was made from, keeps a newer value of the file.
/// Written once, through a new file put in its place, keeping every comment.
pub fn set(path: &Path, changes: &[(String, String, Option<String>)]) -> std::io::Result<Vec<Outcome>> {
    let mut f = file::File::parse(&read(path)?);
    let mut out = Vec::new();
    let mut changed = false;
    for (key, value, seen) in changes {
        let Some(def) = SETTINGS.iter().find(|d| d.key == key) else {
            out.push(Outcome::Unknown);
            continue;
        };
        if def.at_launch() {
            out.push(Outcome::AtLaunch);
            continue;
        }
        let Some(to) = parse(def, value) else {
            out.push(Outcome::Invalid(super::file::values(def)));
            continue;
        };
        let now = match file_pick(&f, def) {
            None => None,
            Some(Ok(p)) => p,
            Some(Err(_)) => None,
        };
        if let Some(seen) = seen {
            let seen = parse(def, seen).unwrap_or(None);
            if seen != now {
                out.push(Outcome::Newer(text(def, now).to_owned()));
                continue;
            }
        }
        if now == to && file_pick(&f, def).is_some() {
            out.push(Outcome::Unchanged);
            continue;
        }
        f.set(def.key, text(def, to), def.page);
        changed = true;
        out.push(Outcome::Set);
    }
    if changed {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        save(path, &f.text())?;
    }
    Ok(out)
}

/// The note the menu gives an option that does nothing with the other's value now: empty
/// where it does something. `value_of` gives another option's value text.
pub(super) fn idle_note(key: &str, value_of: impl Fn(&str) -> Option<String>) -> Option<String> {
    let (_, on, values) = DEPENDS.iter().find(|d| d.0 == key)?;
    let now = value_of(on)?;
    (!values.iter().any(|v| v.eq_ignore_ascii_case(&now))).then(|| format!("no effect while {on} is {now}"))
}

#[allow(dead_code)]
const _PAGES: [Page; 2] = [Page::Picture, Page::Untested];

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("larp-settings-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join("settings.ini")
    }

    fn change(k: &str, v: &str, seen: Option<&str>) -> (String, String, Option<String>) {
        (k.into(), v.into(), seen.map(Into::into))
    }

    #[test]
    fn a_missing_file_lists_every_option_at_default_and_trimming_off() {
        let p = tmp("missing");
        let l = list(&p).unwrap();
        assert!(l.iter().all(|o| o.value == "default"));
        let t = l.iter().find(|o| o.def.key == "vram_trimming").unwrap();
        assert_eq!((t.default_is.as_str(), t.when), ("off", "now"));
        assert!(!l.iter().any(|o| o.def.key == "resolution"), "given at the launch alone");
    }

    #[test]
    fn the_launcher_round_trip_keeps_a_newer_game_value() {
        let p = tmp("round");
        // The launcher saw `default` and sets dlss: written.
        assert_eq!(set(&p, &[change("upscaler", "dlss", Some("default"))]).unwrap(), [Outcome::Set]);
        // The game's menu changes it to fsr (as `change` in menu.rs writes it).
        let mut f = file::File::parse(&std::fs::read_to_string(&p).unwrap());
        f.set("upscaler", "fsr", Page::Picture);
        save(&p, &f.text()).unwrap();
        // The launcher, still with dlss seen, sets off: the game's fsr stays.
        assert_eq!(set(&p, &[change("upscaler", "off", Some("dlss"))]).unwrap(), [Outcome::Newer("fsr".into())]);
        let l = list(&p).unwrap();
        assert_eq!(l.iter().find(|o| o.def.key == "upscaler").unwrap().value, "fsr");
        // Reopened, it sees fsr, and its change goes in.
        assert_eq!(set(&p, &[change("upscaler", "off", Some("fsr"))]).unwrap(), [Outcome::Set]);
        // Comments stay.
        assert!(std::fs::read_to_string(&p).unwrap().contains("; Upscaler."));
    }

    #[test]
    fn values_are_checked_as_the_game_checks_them() {
        let p = tmp("checked");
        let r = set(
            &p,
            &[
                change("frame_rate", "120", None),
                change("frame_rate", "75", None),
                change("vram_trimming", "ON", None),
                change("nope", "1", None),
                change("resolution", "1920x1080", None),
            ],
        )
        .unwrap();
        assert_eq!(r[0], Outcome::Set);
        assert!(matches!(r[1], Outcome::Invalid(_)));
        assert_eq!(r[2], Outcome::Set);
        assert_eq!((&r[3], &r[4]), (&Outcome::Unknown, &Outcome::AtLaunch));
        let l = list(&p).unwrap();
        assert_eq!(l.iter().find(|o| o.def.key == "vram_trimming").unwrap().value, "on");
        assert_eq!(l.iter().find(|o| o.def.key == "frame_rate").unwrap().value, "120");
    }

    #[test]
    fn dependencies_name_real_options_and_values() {
        for (key, on, values) in DEPENDS {
            let k = SETTINGS.iter().find(|d| d.key == *key).expect(key);
            let o = SETTINGS.iter().find(|d| d.key == *on).expect(on);
            assert_eq!(k.page, o.page);
            for v in *values {
                assert!(*v == "default" || o.choices.iter().any(|c| c.text == *v), "{on}: {v}");
            }
        }
        assert_eq!(idle_note("frame_generator", |_| Some("off".into())).unwrap(), "no effect while frame_generation is off");
        assert_eq!(idle_note("frame_generator", |_| Some("2x".into())), None);
    }
}
