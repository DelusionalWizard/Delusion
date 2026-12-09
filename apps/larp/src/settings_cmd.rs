//! `larp settings list|set`: the launcher's way to the game's settings file
//! (`larp_hle::settings::shared`), so the launcher and the menu over the game
//! check and write values one way.
//!
//! `list` prints one line per option, tab-separated: key, section, label,
//! when (`now`, `reset`, `start`), value, values (`|`-separated, `default`
//! first), what default means, the environment variable or `-`, the option
//! it depends on or `-`, the values it needs there (`|`) or `-`, the file's
//! text where it is not valid or `-`, the sentence on when it takes effect,
//! and what it does. `set` prints one line per change: key, then `set`,
//! `unchanged`, `newer` (the file's value kept), `invalid` (the values it
//! takes), `unknown` or `at-launch`.

use std::path::Path;

use anyhow::{Result, bail};
use larp_hle::settings::shared::{self, Outcome};

fn clean(t: &str) -> String {
    t.replace(['\t', '\n', '\r'], " ")
}

pub fn list(file: &Path) -> Result<()> {
    for o in shared::list(file)? {
        let (needs_on, needs_values) = o.needs.map_or(("-".to_owned(), "-".to_owned()), |(k, v)| (k.to_owned(), v.join("|")));
        println!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            o.def.key,
            o.section,
            clean(o.def.label),
            o.when,
            o.value,
            o.values.join("|"),
            clean(&o.default_is),
            o.def.env.unwrap_or("-"),
            needs_on,
            needs_values,
            o.invalid.as_deref().map_or("-".to_owned(), clean),
            clean(&o.when_text),
            clean(o.def.about),
        );
    }
    Ok(())
}

pub fn set(file: &Path, seen: &[String], changes: &[String]) -> Result<()> {
    let pair = |t: &String| -> Result<(String, String)> {
        match t.split_once('=') {
            Some((k, v)) => Ok((k.trim().to_owned(), v.trim().to_owned())),
            None => bail!("`{t}` is not key=value"),
        }
    };
    let seen: Vec<(String, String)> = seen.iter().map(pair).collect::<Result<_>>()?;
    let asked: Vec<(String, String, Option<String>)> = changes
        .iter()
        .map(|c| {
            let (k, v) = pair(c)?;
            let s = seen.iter().find(|(sk, _)| *sk == k).map(|(_, sv)| sv.clone());
            Ok((k, v, s))
        })
        .collect::<Result<_>>()?;
    let outcomes = shared::set(file, &asked)?;
    for ((key, _, _), o) in asked.iter().zip(outcomes) {
        match o {
            Outcome::Set => println!("{key}\tset"),
            Outcome::Unchanged => println!("{key}\tunchanged"),
            Outcome::Newer(v) => println!("{key}\tnewer\t{v}"),
            Outcome::Invalid(values) => println!("{key}\tinvalid\t{values}"),
            Outcome::Unknown => println!("{key}\tunknown"),
            Outcome::AtLaunch => println!("{key}\tat-launch"),
        }
    }
    Ok(())
}
