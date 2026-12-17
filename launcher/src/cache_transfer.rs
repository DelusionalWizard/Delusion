use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use crate::transfer::{atomic_write, regular};

pub enum Entry {
    Imported(u64),
    Kept,
    Ignored,
}

pub struct CacheTransfer {
    legacy: Option<String>,
}

fn hex(name: &str, size: usize) -> bool {
    name.len() == size
        && name
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn sharded(path: &Path, length: usize) -> bool {
    path.components().count() == 2
        && path
            .parent()
            .and_then(Path::to_str)
            .is_some_and(|name| hex(name, 2))
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|name| hex(name, length - 2))
}

fn dxbc(bytes: &[u8]) -> bool {
    bytes.starts_with(b"DXBC")
        && bytes
            .get(24..28)
            .is_some_and(|n| u32::from_le_bytes(n.try_into().unwrap()) as usize == bytes.len())
}

fn shader(bytes: &[u8]) -> bool {
    let Some(mut rest) = bytes.strip_prefix(b"VSH1") else {
        return false;
    };
    let word = |head: &mut &[u8]| -> Option<usize> {
        let (raw, next) = head.split_first_chunk::<4>()?;
        *head = next;
        Some(u32::from_le_bytes(*raw) as usize)
    };
    let valid = (|| {
        if word(&mut rest)? >= 8 {
            return None;
        }
        let length = word(&mut rest)?;
        let (code, after) = rest.split_at_checked(length)?;
        if !dxbc(code) {
            return None;
        }
        rest = after;
        for stride in [16, 16, 40, 1, 1, 1, 20, 8] {
            let count = word(&mut rest)?;
            rest = rest.get(count.checked_mul(stride)?..)?;
        }
        rest = rest.get(12..)?;
        for stride in [16, 8] {
            let count = word(&mut rest)?;
            rest = rest.get(count.checked_mul(stride)?..)?;
        }
        rest.is_empty().then_some(())
    })();
    valid.is_some()
}

fn blob(bytes: &[u8]) -> bool {
    bytes.len() > 32
        && bytes.starts_with(b"VICBLOB1")
        && u64::from_le_bytes(bytes[8..16].try_into().unwrap()) == (bytes.len() - 32) as u64
        && bytes[16..32] == blake3::hash(&bytes[32..]).as_bytes()[..16]
}

fn blob_folder(adapter: &str) -> Option<String> {
    let (gpu, driver) = adapter.split_once(" driver 0x")?;
    let (vendor, device) = gpu.split_once(':')?;
    if !hex(vendor, 4) || !hex(device, 4) || u64::from_str_radix(driver, 16).ok()? == 0 {
        return None;
    }
    Some(format!(
        "blobs-native-{}",
        &blake3::hash(adapter.as_bytes()).to_hex()[..16]
    ))
}

fn legacy_adapter(root: &Path) -> Option<String> {
    let read = |name| {
        let path = root.join("cache/pipelines").join(name);
        regular(root, &path)
            .ok()
            .flatten()
            .filter(|meta| meta.is_file() && meta.len() < 16_384)?;
        fs::read_to_string(path).ok()
    };
    if let Some(id) = read("legacy-blob-adapter.txt") {
        return blob_folder(id.trim());
    }
    let stamp = read("precompiled.txt")?;
    blob_folder(
        stamp
            .lines()
            .find_map(|line| line.strip_prefix("adapter "))?,
    )
}

fn verified_copy(
    src: &Path,
    root: &Path,
    rel: &Path,
    verify: fn(&[u8]) -> bool,
) -> io::Result<Entry> {
    let meta = fs::metadata(src)?;
    if meta.len() > 64 << 20 {
        return Ok(Entry::Ignored);
    }
    let bytes = fs::read(src)?;
    if !verify(&bytes) {
        return Ok(Entry::Ignored);
    }
    let dest = root.join(rel);
    if regular(root, &dest)?.is_some_and(|meta| meta.is_file() && meta.len() <= 64 << 20)
        && fs::read(&dest).is_ok_and(|existing| verify(&existing))
    {
        return Ok(Entry::Kept);
    }
    atomic_write(root, &dest, false, |out| out.write_all(&bytes))?;
    Ok(Entry::Imported(bytes.len() as u64))
}

fn recipe(bytes: &[u8]) -> bool {
    let Some((&count, mut tail)) = bytes.split_first() else {
        return false;
    };
    if count == 0 || count > 8 {
        return false;
    }
    for _ in 0..count {
        let Some((stage, rest)) = tail.split_first_chunk::<9>() else {
            return false;
        };
        if stage[0] >= 8 {
            return false;
        }
        tail = rest;
    }
    match tail.split_first() {
        Some((&0, [])) => true,
        Some((&1, mut rest)) => {
            while !rest.is_empty() {
                let Some((header, next)) = rest.split_first_chunk::<8>() else {
                    return false;
                };
                let len = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
                let Some(tail) = next.get(len..) else {
                    return false;
                };
                rest = tail;
            }
            true
        }
        _ => false,
    }
}

/// Keep a good prefix after a torn cache log. An unknown format is ignored.
fn records(
    path: &Path,
    tag: &[u8],
    mut record: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<bool> {
    let mut input = BufReader::new(File::open(path)?);
    let mut header = [0; 8];
    if input.read_exact(&mut header).is_err() || header != tag {
        return Ok(false);
    }
    let mut body = Vec::new();
    loop {
        let mut size = [0; 4];
        if let Err(error) = input.read_exact(&mut size) {
            if error.kind() == io::ErrorKind::UnexpectedEof {
                break;
            }
            return Err(error);
        }
        let length = u32::from_le_bytes(size) as usize;
        if length == 0 || length > 16 << 20 {
            break;
        }
        body.resize(length, 0);
        if let Err(error) = input.read_exact(&mut body) {
            if error.kind() == io::ErrorKind::UnexpectedEof {
                break;
            }
            return Err(error);
        }
        record(&body)?;
    }
    Ok(true)
}

fn merge_records(
    src: &Path,
    root: &Path,
    dst: &Path,
    tag: &[u8],
    valid: fn(&[u8]) -> bool,
) -> io::Result<Entry> {
    let exists = regular(root, dst)?.is_some();
    // Validate header before creating a destination. Write a union to a
    // temporary file so a failed merge leaves the current recipes in place.
    let mut header = [0; 8];
    if File::open(src)?.read_exact(&mut header).is_err() || header != tag {
        return Ok(Entry::Ignored);
    }
    let mut added = 0;
    atomic_write(root, dst, false, |file| {
        let mut out = BufWriter::new(file);
        out.write_all(tag)?;
        let mut seen = HashSet::new();
        let mut emit = |bytes: &[u8]| -> io::Result<bool> {
            if !valid(bytes) || !seen.insert(blake3::hash(bytes)) {
                return Ok(false);
            }
            out.write_all(&(bytes.len() as u32).to_le_bytes())?;
            out.write_all(bytes)?;
            Ok(true)
        };
        if exists && !records(dst, tag, |bytes| emit(bytes).map(drop))? {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Destination pipeline recipe format is unsupported.",
            ));
        }
        records(src, tag, |bytes| {
            if emit(bytes)? {
                added += bytes.len() as u64 + 4;
            }
            Ok(())
        })?;
        out.flush()
    })?;
    Ok(if added > 0 {
        Entry::Imported(added)
    } else {
        Entry::Kept
    })
}

// Title draw hints affect how many host PSOs are kept alive. Allow one
// ordinary three-session history (~2,500 keys), with room for local
// additions. Never evict local keys to make an import fit.
const HISTORY_KEYS: usize = 3072;
const HISTORY_BYTES: u64 = 256 << 10;

fn history(root: &Path, path: &Path) -> io::Result<Option<String>> {
    let Some(meta) = regular(root, path)? else {
        return Ok(Some(String::new()));
    };
    if !meta.is_file() || meta.len() > HISTORY_BYTES {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(HISTORY_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != meta.len() {
        return Err(io::Error::other(
            "Pipeline history changed during transfer.",
        ));
    }
    Ok(String::from_utf8(bytes).ok())
}

fn history_row(line: &str) -> Option<(&str, &str)> {
    let (age, key) = line.split_once(' ')?;
    (matches!(age, "0" | "1" | "2") && hex(key, 32)).then_some((age, key))
}

/// Merge only title keys. The active build still resolves its own
/// descriptions, shader policy and driver-specific blobs for each key.
fn merge_history(from: &Path, to: &Path, rel: &Path) -> io::Result<Entry> {
    let (src, dst) = (from.join(rel), to.join(rel));
    let Some(source) = history(from, &src)? else {
        return Ok(Entry::Ignored);
    };
    let mut candidates: Vec<_> = source.lines().filter_map(history_row).collect();
    if candidates.is_empty() {
        return Ok(Entry::Ignored);
    }
    let Some(local) = history(to, &dst)? else {
        return Ok(Entry::Kept);
    };
    let mut seen = HashSet::new();
    for line in local.lines() {
        let Some((_, key)) = history_row(line) else {
            // Preserve an unknown local format or an incomplete file.
            return Ok(Entry::Kept);
        };
        seen.insert(key);
    }
    // Most recent first. An existing local age always takes precedence.
    candidates.sort_unstable();
    let mut added = String::new();
    for (age, key) in candidates {
        if seen.len() >= HISTORY_KEYS {
            break;
        }
        if seen.insert(key) {
            added.push_str(&format!("{age} {key}\n"));
        }
    }
    if added.is_empty() || (local.len() + added.len() + 1) as u64 > HISTORY_BYTES {
        return Ok(Entry::Kept);
    }
    atomic_write(to, &dst, false, |out| {
        out.write_all(local.as_bytes())?;
        if !local.is_empty() && !local.ends_with('\n') {
            out.write_all(b"\n")?;
        }
        out.write_all(added.as_bytes())?;
        if history(from, &src)?.as_ref() != Some(&source)
            || history(to, &dst)?.as_ref() != Some(&local)
        {
            return Err(io::Error::other(
                "Pipeline history changed during transfer.",
            ));
        }
        Ok(())
    })?;
    Ok(Entry::Imported(added.len() as u64))
}

impl CacheTransfer {
    pub fn new(from: &Path) -> Self {
        Self {
            legacy: legacy_adapter(from),
        }
    }

    pub fn entry(&self, from: &Path, to: &Path, rel: &Path) -> io::Result<Entry> {
        let src = from.join(rel);
        if let Ok(shard) = rel.strip_prefix("cache/shaders") {
            return if sharded(shard, 64) {
                verified_copy(&src, to, rel, shader)
            } else {
                Ok(Entry::Ignored)
            };
        }
        let Ok(path) = rel.strip_prefix("cache/pipelines") else {
            return Ok(Entry::Ignored);
        };
        let into = to.join(rel);
        match path.to_str().unwrap_or("") {
            "created-shaders.bin" => return merge_records(&src, to, &into, b"VICPSHD1", dxbc),
            "created-pipelines.bin" => return merge_records(&src, to, &into, b"VICPSOS1", recipe),
            "quad-pipelines.txt" => {
                let names = fs::read_to_string(&src)?;
                let local = if regular(to, &into)?.is_some() {
                    fs::read_to_string(&into)?
                } else {
                    String::new()
                };
                let mut keys: Vec<_> = local
                    .lines()
                    .chain(names.lines())
                    .filter(|s| hex(s, 32))
                    .collect();
                keys.sort_unstable();
                keys.dedup();
                let mut result = keys.join("\n");
                if !result.is_empty() {
                    result.push('\n');
                }
                if result == local {
                    return Ok(Entry::Kept);
                }
                atomic_write(to, &into, false, |out| out.write_all(result.as_bytes()))?;
                return Ok(Entry::Imported(result.len() as u64));
            }
            "drawn-pipelines.txt" => return merge_history(from, to, rel),
            _ => {}
        }
        let Some(folder) = path.iter().next().and_then(|s| s.to_str()) else {
            return Ok(Entry::Ignored);
        };
        let Ok(shard) = path.strip_prefix(folder) else {
            return Ok(Entry::Ignored);
        };
        if !sharded(shard, 32) {
            return Ok(Entry::Ignored);
        }
        let target = if folder == "blobs" {
            self.legacy.as_deref()
        } else if folder
            .strip_prefix("blobs-native-")
            .is_some_and(|key| hex(key, 16))
            || folder
                .strip_prefix("blobs-")
                .is_some_and(|key| hex(key, 16))
        {
            Some(folder)
        } else {
            None
        };
        match target {
            Some(folder) => verified_copy(
                &src,
                to,
                &PathBuf::from("cache/pipelines").join(folder).join(shard),
                blob,
            ),
            None => Ok(Entry::Ignored),
        }
    }
}

#[test]
fn draw_history_preserves_local_ages_and_bounds_explicit_imports() {
    let root = crate::transfer::temp_name(&std::env::temp_dir());
    fs::create_dir(&root).unwrap();
    let from = root.join("from");
    let to = root.join("to");
    let rel = Path::new("cache/pipelines/drawn-pipelines.txt");
    let (src, dst) = (from.join(rel), to.join(rel));
    fs::create_dir_all(src.parent().unwrap()).unwrap();
    let run = || CacheTransfer::new(&from).entry(&from, &to, rel).unwrap();
    let row = |age: u32, key: usize| format!("{age} {key:032x}\n");
    fs::write(
        &src,
        format!("{}0 {}\n0 short\n", row(3, 0), "A".repeat(32)),
    )
    .unwrap();
    assert!(matches!(run(), Entry::Ignored));
    assert!(!dst.exists());
    let menu = [row(0, 1), row(2, 2), row(0, 3)].concat();
    fs::write(&src, &menu).unwrap();
    assert!(matches!(run(), Entry::Imported(105)));
    let local = fs::read_to_string(&dst).unwrap();
    fs::write(
        &src,
        [row(0, 2), row(2, 4), row(1, 4), "0 torn".into()].concat(),
    )
    .unwrap();
    assert!(matches!(run(), Entry::Imported(35)));
    let merged = format!("{local}{}", row(1, 4));
    assert_eq!(fs::read_to_string(&dst).unwrap(), merged);
    assert!(matches!(run(), Entry::Kept));
    fs::write(&src, vec![0; HISTORY_BYTES as usize + 1]).unwrap();
    assert!(matches!(run(), Entry::Ignored));
    assert_eq!(fs::read_to_string(&dst).unwrap(), merged);

    let mut many = row(2, 0);
    for i in 5..=HISTORY_KEYS + 5 {
        many.push_str(&row(0, i));
    }
    fs::write(&src, &many).unwrap();
    assert!(matches!(run(), Entry::Imported(n) if n == (HISTORY_KEYS - 4) as u64 * 35));
    let full = fs::read_to_string(&dst).unwrap();
    assert!(full.starts_with(&merged));
    assert_eq!(full.lines().count(), HISTORY_KEYS);
    assert!(!full.contains(&row(2, 0)));
    assert!(matches!(run(), Entry::Kept));
    fs::write(&dst, &many).unwrap();
    fs::write(&src, &menu).unwrap();
    assert!(matches!(run(), Entry::Kept));
    assert_eq!(fs::read_to_string(&dst).unwrap(), many);
    fs::remove_dir_all(&root).unwrap();
}

#[cfg(test)]
#[test]
fn reuses_valid_cache_keys_and_keeps_driver_blobs_in_their_own_namespace() {
    let root = std::env::temp_dir().join(format!("delusion-cache-transfer-{}", std::process::id()));
    let from = root.join("from");
    let to = root.join("to");
    let test_path = |base: &Path, path: &Path, bytes: &[u8]| {
        let file = base.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, bytes).unwrap();
    };
    let mut code = [0; 32];
    code[..4].copy_from_slice(b"DXBC");
    code[24..28].copy_from_slice(&32u32.to_le_bytes());
    let mut payload = b"VSH1".to_vec();
    payload.extend(0u32.to_le_bytes());
    payload.extend(32u32.to_le_bytes());
    payload.extend(code);
    payload.extend([0; 52]);
    let shader_path = Path::new("cache/shaders/ab").join("2".repeat(62));
    test_path(&from, &shader_path, &payload);
    test_path(&to, &shader_path, b"bad shader");
    let other_shader = Path::new("cache/shaders/ab").join("3".repeat(62));
    test_path(&from, &other_shader, b"bad shader");
    let stamp = Path::new("cache/pipelines/precompiled.txt");
    test_path(&from, stamp, b"adapter 10de:2d19 driver 0x123\n");
    let mut pipeline = b"VICBLOB1".to_vec();
    let bytes = b"host cache";
    pipeline.extend((bytes.len() as u64).to_le_bytes());
    pipeline.extend(&blake3::hash(bytes).as_bytes()[..16]);
    pipeline.extend(bytes);
    let blob = Path::new("cache/pipelines/blobs/ab").join("1".repeat(30));
    test_path(&from, &blob, &pipeline);
    let transfer = CacheTransfer::new(&from);
    assert!(matches!(
        transfer.entry(&from, &to, &shader_path).unwrap(),
        Entry::Imported(_)
    ));
    assert!(matches!(
        transfer.entry(&from, &to, &shader_path).unwrap(),
        Entry::Kept
    ));
    assert!(matches!(
        transfer.entry(&from, &to, &other_shader).unwrap(),
        Entry::Ignored
    ));
    assert!(matches!(
        transfer.entry(&from, &to, stamp).unwrap(),
        Entry::Ignored
    ));
    assert!(matches!(
        transfer.entry(&from, &to, &blob).unwrap(),
        Entry::Imported(_)
    ));
    let folder = transfer.legacy.unwrap();
    assert!(!to.join(blob).exists());
    assert!(
        to.join("cache/pipelines")
            .join(folder)
            .join("ab")
            .join("1".repeat(30))
            .is_file()
    );
    let recipe = Path::new("cache/pipelines/created-pipelines.bin");
    let records = |hash: u64| {
        let mut data = b"VICPSOS1".to_vec();
        data.extend(11u32.to_le_bytes());
        data.extend([1, 5]);
        data.extend(hash.to_le_bytes());
        data.push(0);
        data
    };
    test_path(&from, recipe, &records(13));
    test_path(&to, recipe, &records(27));
    let transfer = CacheTransfer::new(&from);
    assert!(matches!(
        transfer.entry(&from, &to, recipe).unwrap(),
        Entry::Imported(_)
    ));
    let merged = fs::read(to.join(recipe)).unwrap();
    assert_eq!(&merged[..23], &records(27));
    assert_eq!(&merged[23..], &records(13)[8..]);
    fs::remove_dir_all(root).unwrap();
}

/// Exercise a transfer against two read-only captures without targeting
/// either installation. This is a key-coverage check, not a timing test.
#[test]
#[ignore = "requires two existing drawn-pipelines.txt files"]
fn replay_draw_transfer_preserves_existing_installation() {
    use std::collections::BTreeMap;
    let rel = Path::new("cache/pipelines/drawn-pipelines.txt");
    let read = |k| fs::read_to_string(std::env::var_os(k).unwrap()).unwrap();
    let src = read("LARP_HISTORY_SOURCE");
    let dst = read("LARP_HISTORY_TARGET");
    let source: BTreeMap<_, _> = src.lines().filter_map(history_row).map(|(a, k)| (k, a)).collect();
    let local: BTreeMap<_, _> = dst.lines().filter_map(history_row).map(|(a, k)| (k, a)).collect();
    assert!(!source.is_empty() && !local.is_empty());
    let root = crate::transfer::temp_name(&std::env::temp_dir());
    fs::create_dir(&root).unwrap();
    let from = root.join("from");
    let to = root.join("to");
    fs::create_dir_all(from.join(rel).parent().unwrap()).unwrap();
    fs::create_dir_all(to.join(rel).parent().unwrap()).unwrap();
    fs::write(from.join(rel), &src).unwrap();
    let transfer = CacheTransfer::new(&from);
    for n in [3, local.len()] {
        let seed = local.iter().take(n).map(|(k, a)| format!("{a} {k}\n")).collect::<String>();
        fs::write(to.join(rel), &seed).unwrap();
        transfer.entry(&from, &to, rel).unwrap();
        let text = fs::read_to_string(to.join(rel)).unwrap();
        assert!(text.starts_with(&seed));
        let result: BTreeMap<_, _> = text.lines().filter_map(history_row).map(|(a, k)| (k, a)).collect();
        let before = local.iter().take(n).filter(|(k, _)| source.contains_key(*k)).count();
        let union = n + source.len() - before;
        assert_eq!(result.len(), union.min(HISTORY_KEYS.max(n)));
        assert_eq!(result.len(), text.lines().count());
        assert!(matches!(transfer.entry(&from, &to, rel).unwrap(), Entry::Kept));
        assert_eq!(text, fs::read_to_string(to.join(rel)).unwrap());
        let overlap = local.keys().filter(|k| result.contains_key(*k)).count();
        eprintln!("local={n} source={} merged={} covers={overlap}/{}", source.len(), result.len(), local.len());
    }
    assert_eq!(src, fs::read_to_string(from.join(rel)).unwrap());
    fs::remove_dir_all(root).unwrap();
}
