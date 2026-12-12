use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::transfer::{copy_file, regular, same_contents, temp_name};

pub struct Snapshot {
    container: PathBuf,
    version: u64,
    entries: Vec<PathBuf>,
}

/// Recognizes the on-disk XGameSave hierarchy. Old, unversioned profiles
/// and persistent storage still use ordinary per-file transfer.
fn location(path: &Path) -> Option<(PathBuf, u64)> {
    let parts: Vec<_> = path.iter().collect();
    if parts.len() != 8 || parts[0] != "data" || parts[2] != "saves" {
        return None;
    }
    let version = parts[6].to_str()?.strip_prefix('v')?.parse().ok()?;
    let container: PathBuf = parts[..6].iter().collect();
    Some((container, version))
}

fn generation(version: u64) -> String {
    format!("v{version}")
}

fn complete(root: &Path, container: &Path, version: u64) -> io::Result<Option<Snapshot>> {
    let prefix = container.join(generation(version));
    let manifest = root.join(&prefix).join("manifest");
    let Some(meta) = regular(root, &manifest)? else {
        return Ok(None);
    };
    if !meta.is_file() || meta.len() > 1 << 20 {
        return Ok(None);
    }
    let bytes = fs::read(&manifest)?;
    let mut tail = bytes.as_slice();
    let mut count = 0;
    while !tail.is_empty() {
        let Some((length, data)) = tail.split_first_chunk::<4>() else {
            return Ok(None);
        };
        let size = u32::from_le_bytes(*length) as usize;
        let Some((name, rest)) = data.split_at_checked(size) else {
            return Ok(None);
        };
        if std::str::from_utf8(name).is_err() {
            return Ok(None);
        }
        tail = rest;
        count += 1;
    }
    if count < 2 {
        return Ok(None);
    }
    let mut entries = vec![PathBuf::from("manifest")];
    for i in 0..count - 2 {
        let name = PathBuf::from(i.to_string());
        if !regular(root, &root.join(&prefix).join(&name))?.is_some_and(|meta| meta.is_file()) {
            return Ok(None);
        }
        entries.push(name);
    }
    Ok(Some(Snapshot {
        container: container.to_owned(),
        version,
        entries,
    }))
}

pub fn select(from: &Path, paths: &mut Vec<PathBuf>) -> io::Result<Vec<Snapshot>> {
    let mut containers = BTreeMap::<PathBuf, Vec<u64>>::new();
    paths.retain(|path| {
        if let Some((container, version)) = location(path) {
            containers.entry(container).or_default().push(version);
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
        snapshots.push(chosen.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("No complete save found in {}.", container.display()),
            )
        })?);
    }
    Ok(snapshots)
}

impl Snapshot {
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
            && self.entries.iter().all(|entry| {
                same_contents(
                    &source.join(entry),
                    &target.join(generation(current)).join(entry),
                )
            })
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
            for entry in &self.entries {
                bytes += copy_file(&source, &staging, entry, true)?;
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
    let base = Path::new("data/T/saves/user/config/Story~0000000000000001");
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
    crate::transfer::files(&from, base, &mut paths);
    let stages = select(&from, &mut paths).unwrap();
    assert!(paths.is_empty());
    assert_eq!(stages[0].publish(&from, &to).unwrap().0, 2);
    assert_eq!(fs::read(to.join(base).join("v8/0")).unwrap(), b"import");
    assert_eq!(stages[0].publish(&from, &to).unwrap().1, 2);
    fs::remove_dir_all(root).unwrap();
}
