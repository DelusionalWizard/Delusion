use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::transfer::{atomic_write, copy_file, regular, same_contents, temp_name};
#[path = "../../crates/larp-core/src/save_format.rs"]
mod save_format;
use save_format::{MANIFEST, container_dir, decode, manifest, parse_manifest, valid_container};

pub struct Snapshot {
    container: PathBuf,
    version: u64,
    entries: Vec<PathBuf>,
    legacy: Option<Legacy>,
}

struct Legacy {
    source: PathBuf,
    files: Vec<PathBuf>,
    manifest: Vec<u8>,
}

/// Recognizes committed generations in the on-disk XGameSave hierarchy.
fn location(path: &Path) -> Option<(PathBuf, u64)> {
    let parts: Vec<_> = path.iter().collect();
    if parts.len() != 8 || parts[0] != "data" || parts[2] != "saves" {
        return None;
    }
    let version = parts[6].to_str()?.strip_prefix('v')?.parse().ok()?;
    if parts[6] != std::ffi::OsStr::new(&generation(version)) {
        return None;
    }
    let container: PathBuf = parts[..6].iter().collect();
    Some((container, version))
}

fn generation(version: u64) -> String {
    format!("v{version}")
}

fn complete(root: &Path, container: &Path, version: u64) -> io::Result<Option<Snapshot>> {
    let directory = root.join(container).join(generation(version));
    let Some(entries) = validated(root, container, &directory)? else { return Ok(None) };
    Ok(Some(Snapshot { container: container.to_owned(), version, entries, legacy: None }))
}

fn validated(root: &Path, container: &Path, dir: &Path) -> io::Result<Option<Vec<PathBuf>>> {
    let manifest = dir.join(MANIFEST);
    if !regular(root, &manifest)?.is_some_and(|meta| meta.is_file() && meta.len() <= 1 << 20) {
        return Ok(None);
    }
    let Some(names) = parse_manifest(&fs::read(&manifest)?) else { return Ok(None) };
    if !valid_container(&names[0])
        || container_dir(Path::new(""), &names[0]).file_name() != container.file_name()
    {
        return Ok(None);
    }
    let mut entries = vec![PathBuf::from(MANIFEST)];
    for i in 0..names.len() - 2 {
        let name = PathBuf::from(i.to_string());
        if !regular(root, &dir.join(&name))?.is_some_and(|meta| meta.is_file()) {
            return Ok(None);
        }
        entries.push(name);
    }
    Ok(Some(entries))
}

fn legacy_location(path: &Path) -> Option<(PathBuf, PathBuf)> {
    let parts: Vec<_> = path.iter().collect();
    if parts.len() != 7 || parts[0] != "data" || parts[2] != "saves" {
        return None;
    }
    let name = decode(parts[5].to_str()?)?;
    if !valid_container(&name) || parts[5].to_str()?.contains('~') {
        return None;
    }
    let provider: PathBuf = parts[..5].iter().collect();
    Some((container_dir(&provider, &name), parts[..6].iter().collect()))
}

fn old_snapshot(root: &Path, container: PathBuf, source: PathBuf, files: Vec<PathBuf>) -> io::Result<Snapshot> {
    let bad = || io::Error::new(io::ErrorKind::InvalidData, format!("Unrecognized legacy save in {}", source.display()));
    let name = source.file_name().and_then(|file| file.to_str()).and_then(decode).ok_or_else(bad)?;
    let mut blobs = BTreeMap::new();
    let mut display = String::new();
    for file in files {
        let file_name = file.file_name().and_then(|name| name.to_str()).ok_or_else(bad)?;
        if file_name == ".display" {
            display = fs::read_to_string(root.join(&file))?;
        } else {
            let blob = decode(file_name).ok_or_else(bad)?;
            if blobs.insert(blob, PathBuf::from(file_name)).is_some() {
                return Err(bad());
            }
        }
    }
    let names: Vec<_> = blobs.keys().map(String::as_str).collect();
    let manifest = manifest(&name, &display, &names);
    let entries = std::iter::once(PathBuf::from(MANIFEST)).chain((0..blobs.len()).map(|index| index.to_string().into())).collect();
    let legacy = Legacy { source, files: blobs.into_values().collect(), manifest };
    Ok(Snapshot { container, version: 1, entries, legacy: Some(legacy) })
}

pub fn select(from: &Path, paths: &mut Vec<PathBuf>) -> io::Result<Vec<Snapshot>> {
    let mut containers = BTreeMap::<PathBuf, Vec<u64>>::new();
    let mut legacy = BTreeMap::<PathBuf, (PathBuf, Vec<PathBuf>)>::new();
    paths.retain(|path| {
        if let Some((container, version)) = location(path) {
            containers.entry(container).or_default().push(version);
            false
        } else if let Some((container, source)) = legacy_location(path) {
            legacy.entry(container).or_insert_with(|| (source, Vec::new())).1.push(path.clone());
            false
        } else {
            // Ignore unfinished XGameSave generations left by a crash.
            !path.iter().any(|part| {
                part.to_str()
                    .is_some_and(|part| part.starts_with('v') && part.ends_with(".new"))
            })
        }
    });
    let mut snapshots = Vec::new();
    for (container, mut versions) in containers {
        versions.sort_unstable_by(|a, b| b.cmp(a));
        versions.dedup();
        let mut chosen = None;
        for version in versions {
            if let Some(snapshot) = complete(from, &container, version)? {
                chosen = Some(snapshot);
                break;
            }
        }
        if let Some(snapshot) = chosen {
            legacy.remove(&container);
            snapshots.push(snapshot);
        } else if !legacy.contains_key(&container) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("No complete save found in {}.", container.display()),
            ));
        }
    }
    for (container, (source, files)) in legacy {
        snapshots.push(old_snapshot(from, container, source, files)?);
    }
    Ok(snapshots)
}

impl Snapshot {
    fn matches(&self, from: &Path, source: &Path, target: &Path) -> bool {
        if let Some(legacy) = &self.legacy {
            return fs::read(target.join(MANIFEST)).is_ok_and(|bytes| bytes == legacy.manifest)
                && legacy.files.iter().enumerate().all(|(i, file)| {
                    same_contents(&from.join(&legacy.source).join(file), &target.join(i.to_string()))
                });
        }
        self.entries.iter().all(|entry| same_contents(&source.join(entry), &target.join(entry)))
    }

    pub fn publish(&self, from: &Path, to: &Path) -> io::Result<(u64, u64, u64)> {
        let target = to.join(&self.container);
        let original = self.container.join(generation(self.version));
        let source = from.join(&original);
        let mut last = None;
        if let Some(meta) = regular(to, &target)? {
            if !meta.is_dir() {
                return Err(io::Error::other("Save destination is not a folder."));
            }
            for entry in fs::read_dir(&target)? {
                let entry = entry?;
                if let Some(n) = entry
                    .file_name()
                    .to_str()
                    .and_then(|name| name.strip_prefix('v'))
                    .and_then(|n| n.parse::<u64>().ok())
                {
                    regular(to, &entry.path())?;
                    last = last.max(Some(n));
                }
            }
        }
        if let Some(current) = last
            && let Some(existing) = complete(to, &self.container, current)?
            && existing.entries == self.entries
            && self.matches(from, &source, &target.join(generation(current)))
        {
            return Ok((0, self.entries.len() as u64, 0));
        }
        let next = match last {
            Some(last) => last
                .checked_add(1)
                .ok_or_else(|| io::Error::other("Save version limit reached."))?
                .max(self.version),
            None => self.version,
        };
        fs::create_dir_all(&target)?;
        let staging = loop {
            let staging = temp_name(&target);
            match fs::create_dir(&staging) {
                Ok(()) => break staging,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        };
        // Stage a whole committed version before it can be seen by the game.
        let result = (|| {
            let mut bytes = 0;
            if let Some(legacy) = &self.legacy {
                let source = from.join(&legacy.source);
                for (index, file) in legacy.files.iter().enumerate() {
                    let destination = staging.join(index.to_string());
                    let mut input = fs::File::open(source.join(file))?;
                    atomic_write(&staging, &destination, true, |output| {
                        bytes += io::copy(&mut input, output)?;
                        Ok(())
                    })?;
                }
                atomic_write(&staging, &staging.join(MANIFEST), true, |output| {
                    use std::io::Write;
                    output.write_all(&legacy.manifest)
                })?;
                bytes += legacy.manifest.len() as u64;
            } else {
                for entry in &self.entries {
                    bytes += copy_file(&source, &staging, entry, true)?;
                }
            }
            if validated(to, &self.container, &staging)?.as_ref() != Some(&self.entries)
                || !self.matches(from, &source, &staging)
            {
                return Err(io::Error::other("Staged save did not match the source."));
            }
            fs::rename(&staging, target.join(generation(next)))?;
            Ok((self.entries.len() as u64, 0, bytes))
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(staging);
        }
        result
    }
}

#[cfg(test)]
#[test]
fn earlier_save_becomes_current_and_incomplete_versions_are_skipped() {
    let root = std::env::temp_dir().join(format!("delusion-save-transfer-{}", std::process::id()));
    let from = root.join("from");
    let to = root.join("to");
    let base = container_dir(Path::new("data/T/saves/user/config"), "Story");
    let base = base.as_path();
    let complete = [
        b"\x05\0\0\0Story".as_slice(),
        b"\x05\0\0\0Story".as_slice(),
        b"\x04\0\0\0game".as_slice(),
    ]
    .concat();
    for (root, number, text) in [
        (&from, 2, b"import".as_slice()),
        (&to, 7, b"old".as_slice()),
    ] {
        let directory = root.join(base).join(generation(number));
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("manifest"), &complete).unwrap();
        fs::write(directory.join("0"), text).unwrap();
    }
    let torn = from.join(base).join("v3");
    fs::create_dir_all(&torn).unwrap();
    fs::write(torn.join("manifest"), &complete).unwrap();
    let mut paths = Vec::new();
    crate::transfer::files(&from, base, &mut paths).unwrap();
    let stages = select(&from, &mut paths).unwrap();
    assert!(paths.is_empty());
    assert_eq!(stages[0].publish(&from, &to).unwrap().0, 2);
    assert_eq!(fs::read(to.join(base).join("v8/0")).unwrap(), b"import");
    assert_eq!(stages[0].publish(&from, &to).unwrap().1, 2);
    let legacy_root = root.join("legacy");
    let old = Path::new("data/T/saves/user/config/Story");
    fs::create_dir_all(legacy_root.join(old)).unwrap();
    fs::write(legacy_root.join(old).join(".display"), "Old Story").unwrap();
    fs::write(legacy_root.join(old).join("game"), "legacy").unwrap();
    let mut paths = vec![old.join(".display"), old.join("game")];
    let stages = select(&legacy_root, &mut paths).unwrap();
    assert!(paths.is_empty());
    assert_eq!(stages[0].publish(&legacy_root, &to).unwrap().0, 2);
    assert_eq!(fs::read(to.join(base).join("v9/0")).unwrap(), b"legacy");
    assert_eq!(stages[0].publish(&legacy_root, &to).unwrap().1, 2);
    assert!(legacy_root.join(old).join("game").is_file());
    fs::remove_dir_all(root).unwrap();
}
