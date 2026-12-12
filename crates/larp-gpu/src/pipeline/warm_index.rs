//! A title recipe can skip eager work when its driver blob is present and
//! the shared compiler, host and applicable shader inputs still agree.
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

const FILE: &str = "warm-index-v3.txt";
static RECORDING: AtomicBool = AtomicBool::new(false);
static RECORDED: Mutex<Vec<(String, Entry)>> = Mutex::new(Vec::new());
static INDEX: OnceLock<Index> = OnceLock::new();
thread_local! { static FOUND: RefCell<Option<String>> = const { RefCell::new(None) }; }

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Off,
    On,
    Verify,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    blob: String,
    dependencies: blake3::Hash,
}

#[derive(Default)]
struct Index {
    current: bool,
    entries: HashMap<String, Entry>,
}

impl Entry {
    fn applies(&self, current: bool, proof: Option<blake3::Hash>) -> bool {
        current || proof == Some(self.dependencies)
    }
}

fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("LARP_WARM_MANIFEST").as_deref() {
        Ok("0") => Mode::Off,
        Ok("verify") => Mode::Verify,
        _ => Mode::On,
    })
}

fn identity() -> Option<String> {
    if crate::pix::capturing() {
        return None;
    }
    Some(format!(
        "{} {} {} diagnostic={}",
        super::precompile::pipeline_abi(),
        super::precompile::adapter(),
        crate::shader_cache::key_hex(),
        cfg!(feature = "diagnostics")
    ))
}

pub(super) fn policy() -> &'static blake3::Hash {
    static POLICY: OnceLock<blake3::Hash> = OnceLock::new();
    POLICY.get_or_init(|| {
        let mut key = blake3::Hasher::new();
        key.update(larp_shader::emit::rules_revision().as_bytes());
        key.update(crate::shader_replace::precompile_key().as_bytes());
        key.finalize()
    })
}

fn is_key(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn parse(text: &str, identity: &str, policy: &str) -> Index {
    let mut lines = text.lines();
    if lines.next() != Some(identity) {
        return Index::default();
    }
    let Some(old_policy) = lines.next() else {
        return Index::default();
    };
    let entries = lines
        .filter_map(|line| {
            let (key, rest) = line.split_once(' ')?;
            let (blob, proof) = rest.split_once(' ')?;
            let dependencies = blake3::Hash::from_hex(proof).ok()?;
            (is_key(key) && is_key(blob)).then(|| {
                (
                    key.to_owned(),
                    Entry {
                        blob: blob.to_owned(),
                        dependencies,
                    },
                )
            })
        })
        .collect();
    Index {
        current: old_policy == policy,
        entries,
    }
}

fn index() -> &'static Index {
    INDEX.get_or_init(|| {
        let loaded = (|| {
            let path = super::blobs::dir()?.join(FILE);
            Some(parse(
                &std::fs::read_to_string(path).ok()?,
                &identity()?,
                policy().to_hex().as_str(),
            ))
        })()
        .unwrap_or_default();
        tracing::info!(
            entries = loaded.entries.len(),
            policy_current = loaded.current,
            "pipeline warm index loaded"
        );
        loaded
    })
}

fn present(setting: Mode, blob: &str) -> bool {
    match setting {
        Mode::Off => false,
        Mode::Verify => super::blobs::valid_blob(blob),
        Mode::On => super::blobs::indexed_exists(blob),
    }
}

pub(super) fn needs_population() -> bool {
    let setting = mode();
    if setting == Mode::Off {
        return false;
    }
    let index = index();
    !index.current
        || index.entries.is_empty()
        || !index
            .entries
            .values()
            .all(|entry| present(setting, &entry.blob))
}

pub(super) fn needs_proofs() -> bool {
    mode() != Mode::Off && !index().current && !index().entries.is_empty()
}

pub(super) fn cached(key: &str) -> bool {
    cached_with(key, None)
}

pub(super) fn cached_with(key: &str, proof: Option<blake3::Hash>) -> bool {
    let setting = mode();
    if setting == Mode::Off || RECORDING.load(Ordering::Acquire) {
        return false;
    }
    let index = index();
    index
        .entries
        .get(key)
        .is_some_and(|entry| entry.applies(index.current, proof) && present(setting, &entry.blob))
}

pub(super) fn start_population() -> bool {
    let enabled = mode() != Mode::Off && identity().is_some();
    RECORDING.store(enabled, Ordering::Release);
    enabled
}

pub(super) fn found_blob(name: &str) {
    if RECORDING.load(Ordering::Acquire) {
        FOUND.with_borrow_mut(|found| *found = Some(name.to_owned()));
    }
}

pub(super) fn around<T>(key: &str, dependencies: blake3::Hash, work: impl FnOnce() -> T) -> T {
    if !RECORDING.load(Ordering::Acquire) {
        return work();
    }
    FOUND.with_borrow_mut(|found| *found = None);
    let result = work();
    if let Some(blob) = FOUND.with_borrow_mut(Option::take) {
        RECORDED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((key.to_owned(), Entry { blob, dependencies }));
    }
    result
}

pub(super) fn save(rechecked: &HashSet<String>) {
    RECORDING.store(false, Ordering::Release);
    let observed = std::mem::take(&mut *RECORDED.lock().unwrap_or_else(|e| e.into_inner()));
    let index = index();
    let mut merged = index.entries.clone();
    // A prior policy must never be relabelled as current without validating
    // its individual shader inputs. New observations supersede old mappings.
    merged.retain(|key, entry| {
        (index.current || rechecked.contains(key)) && super::blobs::indexed_exists(&entry.blob)
    });
    if index.current && observed.is_empty() && merged.len() == index.entries.len() {
        return;
    }
    let Some(header) = identity() else { return };
    let Some(dir) = super::blobs::dir() else {
        return;
    };
    merged.extend(
        observed
            .into_iter()
            .filter(|(_, entry)| super::blobs::on_disk(&entry.blob)),
    );
    let mut entries: Vec<_> = merged.into_iter().collect();
    entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let mut text = format!("{header}\n{}\n", policy());
    use std::fmt::Write;
    for (key, entry) in &entries {
        let _ = writeln!(text, "{key} {} {}", entry.blob, entry.dependencies);
    }
    let temp = dir.join(format!("warm-index-{}.tmp", std::process::id()));
    match std::fs::write(&temp, text).and_then(|()| std::fs::rename(&temp, dir.join(FILE))) {
        Ok(()) => tracing::info!(entries = entries.len(), "pipeline warm index saved"),
        Err(e) => tracing::warn!(error = %e, "pipeline warm index could not be saved"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_in_policy_requires_individual_proofs_and_shared_changes_reject_the_index() {
        let key = "1".repeat(32);
        let blob = "2".repeat(32);
        let proof = blake3::hash(b"shader dependencies");
        let text = format!("build-a\npolicy-a\n{key} {blob} {proof}\n{blob} ../outside {proof}\n");
        assert!(parse(&text, "build-b", "policy-a").entries.is_empty());
        let same = parse(&text, "build-a", "policy-a");
        assert!(same.current);
        assert_eq!(same.entries.len(), 1);
        assert!(same.entries[&key].applies(same.current, None));
        let changed = parse(&text, "build-a", "policy-b");
        let entry = &changed.entries[&key];
        assert!(!entry.applies(changed.current, None));
        assert!(entry.applies(changed.current, Some(proof)));
        assert!(!entry.applies(changed.current, Some(blake3::hash(b"replacement changed"))));
    }
}
