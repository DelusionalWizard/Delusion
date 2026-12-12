use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub const FOLDER: &str = "mods";
const ORDER: &str = "load-order.txt";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Toggle,
    Earlier,
    Later,
}

fn missing<T: Default>(result: io::Result<T>) -> io::Result<T> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        result => result,
    }
}

fn linked(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.file_type().is_symlink()
}

fn plain_dir(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() && !linked(&meta) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Expected a regular mod folder",
        ))
    }
}

fn valid_name(name: &str) -> bool {
    !name.starts_with('.')
        && !name.trim().is_empty()
        && name == name.trim()
        && !name.chars().any(char::is_control)
}

pub fn entries(root: &Path) -> io::Result<Vec<Entry>> {
    match plain_dir(root) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    }
    let mut candidates = BTreeMap::new();
    for file in fs::read_dir(root)? {
        let file = file?;
        let Ok(name) = file.file_name().into_string() else {
            continue;
        };
        if valid_name(&name)
            && plain_dir(&file.path()).is_ok()
            && plain_dir(&file.path().join("files")).is_ok()
        {
            candidates.insert(name.to_lowercase(), name);
        }
    }
    let order = root.join(ORDER);
    if fs::symlink_metadata(&order).is_ok_and(|meta| !meta.is_file() || linked(&meta)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Expected a regular mod load-order file",
        ));
    }
    let config = missing(fs::read_to_string(order))?;
    let mut ordered = Vec::new();
    for line in config.lines() {
        let Some((enabled, name)) = line.split_once('\t') else {
            continue;
        };
        if matches!(enabled, "0" | "1")
            && let Some(name) = candidates.remove(&name.to_lowercase())
        {
            ordered.push(Entry {
                name,
                enabled: enabled == "1",
            });
        }
    }
    ordered.extend(candidates.into_values().map(|name| Entry {
        name,
        enabled: false,
    }));
    Ok(ordered)
}

pub fn change(root: &Path, name: &str, change: Change) -> io::Result<Vec<Entry>> {
    plain_dir(root)?;
    let lock_path = root.join(".load-order.lock");
    if fs::symlink_metadata(&lock_path).is_ok_and(|meta| !meta.is_file() || linked(&meta)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Expected a regular mod lock file",
        ));
    }
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)?;
    lock.lock()?;
    let mut entries = entries(root)?;
    let at = entries
        .iter()
        .position(|entry| entry.name == name)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Mod folder was removed"))?;
    match change {
        Change::Toggle => entries[at].enabled = !entries[at].enabled,
        Change::Earlier if at > 0 => entries.swap(at, at - 1),
        Change::Later if at + 1 < entries.len() => entries.swap(at, at + 1),
        _ => return Ok(entries),
    }
    let temp = root.join(".load-order.tmp");
    match fs::remove_file(&temp) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut file = File::create_new(&temp)?;
    for entry in &entries {
        writeln!(file, "{}\t{}", u8::from(entry.enabled), entry.name)?;
    }
    file.sync_all()?;
    drop(file);
    fs::rename(temp, root.join(ORDER))?;
    Ok(entries)
}

pub fn asset_key(path: &str) -> Option<String> {
    let path = path.trim_start_matches(['/', '\\']);
    if !path.is_ascii() {
        return None;
    }
    let normalized = path.replace('\\', "/").to_ascii_lowercase();
    if normalized.split('/').any(|part| {
        part.is_empty()
            || part.ends_with(['.', ' '])
            || part
                .chars()
                .any(|c| c.is_control() || ":*?\"<>|".contains(c))
    }) {
        return None;
    }
    matches!(normalized.rsplit_once('.')?.1, "rpf" | "bik" | "bk2").then_some(normalized)
}

fn collect_assets(
    root: &Path,
    dir: &Path,
    game: &Path,
    assets: &mut HashMap<String, PathBuf>,
    depth: usize,
) -> io::Result<()> {
    if depth >= 32 {
        return Ok(());
    }
    for child in fs::read_dir(dir)? {
        let child = child?;
        let path = child.path();
        let meta = fs::symlink_metadata(&path)?;
        if linked(&meta) {
            continue;
        }
        if meta.is_dir() {
            collect_assets(root, &path, game, assets, depth + 1)?;
        } else if meta.is_file()
            && let Ok(tail) = path.strip_prefix(root)
            && let Some(key) = tail.to_str().and_then(asset_key)
            && game.join(tail).is_file()
        {
            assets.entry(key).or_insert(path.canonicalize()?);
        }
    }
    Ok(())
}

/// The first enabled mod with a matching file wins. Each application consumes
/// an immutable launch-time snapshot so archive handles stay consistent.
pub fn overrides(
    root: &Path,
    game: &Path,
    entries: &[Entry],
) -> io::Result<HashMap<String, PathBuf>> {
    let mut assets = HashMap::new();
    for entry in entries.iter().filter(|entry| entry.enabled) {
        let folder = root.join(&entry.name).join("files");
        plain_dir(&folder)?;
        collect_assets(&folder, &folder, game, &mut assets, 0)?;
    }
    Ok(assets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_order_and_read_only_asset_scope() {
        let root = std::env::temp_dir().join(format!("larp-mod-catalog-{}", std::process::id()));
        let mods = root.join("mods");
        let game = root.join("game");
        fs::create_dir_all(&game).unwrap();
        for name in ["A", "B"] {
            let folder = mods.join(name).join("files");
            fs::create_dir_all(&folder).unwrap();
            for file in ["common.rpf", "missing.rpf", "game.dll"] {
                fs::write(folder.join(file), name).unwrap();
            }
        }
        for file in ["common.rpf", "game.dll"] {
            fs::write(game.join(file), "original").unwrap();
        }
        let start = entries(&mods).unwrap();
        assert_eq!(start.iter().filter(|e| e.enabled).count(), 0);
        change(&mods, "A", Change::Toggle).unwrap();
        change(&mods, "B", Change::Toggle).unwrap();
        let order = change(&mods, "B", Change::Earlier).unwrap();
        assert_eq!(entries(&mods).unwrap(), order);
        let active = overrides(&mods, &game, &order).unwrap();
        assert_eq!(active.len(), 1);
        assert_eq!(fs::read_to_string(&active["common.rpf"]).unwrap(), "B");
        let order = change(&mods, "B", Change::Later).unwrap();
        assert_eq!(order[0].name, "A");
        assert_eq!(asset_key("data/../common.rpf"), None);
        assert_eq!(
            asset_key("data\\COMMON.RPF"),
            Some("data/common.rpf".into())
        );
        assert_eq!(asset_key("common.rpf:stream.rpf"), None);
        fs::remove_dir_all(root).unwrap();
    }
}
