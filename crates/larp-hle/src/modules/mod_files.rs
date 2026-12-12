use std::collections::HashMap;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use larp_core::mods::{self, Change, Entry};

struct Active {
    root: PathBuf,
    game: String,
    order: Vec<Entry>,
    assets: HashMap<String, Vec<u16>>,
}

static ACTIVE: OnceLock<Active> = OnceLock::new();

pub fn mount_mods(game: &Path) {
    let Some(path) = std::env::var_os("LARP_MODS_DIR") else {
        return;
    };
    mount_mods_at(game, PathBuf::from(path));
}

fn mount_mods_at(game: &Path, root: PathBuf) {
    let order = match mods::entries(&root) {
        Ok(order) => order,
        Err(error) => {
            tracing::warn!(%error, path = %root.display(), "could not read mods");
            Vec::new()
        }
    };
    let mut assets = HashMap::new();
    // A broken mod leaves the rest of the load order usable.
    for entry in order.iter().filter(|entry| entry.enabled) {
        match mods::overrides(&root, game, std::slice::from_ref(entry)) {
            Ok(files) => {
                tracing::info!(name = %entry.name, files = files.len(), "mod scanned");
                for (key, file) in files {
                    if let std::collections::hash_map::Entry::Vacant(slot) = assets.entry(key) {
                        tracing::info!(asset = %slot.key(), replacement = %file.display(), "mod override mounted");
                        slot.insert(file.as_os_str().encode_wide().chain([0]).collect());
                    }
                }
            }
            Err(error) => tracing::warn!(%error, name = %entry.name, "mod skipped"),
        }
    }
    let game = std::path::absolute(game).unwrap_or_else(|_| game.to_owned());
    let game = game
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    let game = game
        .strip_prefix("//?/")
        .unwrap_or(&game)
        .trim_end_matches('/')
        .to_owned()
        + "/";
    let _ = ACTIVE.set(Active {
        root,
        game,
        order,
        assets,
    });
}

pub(crate) fn mod_catalog() -> std::io::Result<Vec<Entry>> {
    ACTIVE
        .get()
        .map_or_else(|| Ok(Vec::new()), |active| mods::entries(&active.root))
}

pub(crate) fn change_mod(name: &str, change: Change) -> std::io::Result<Vec<Entry>> {
    let active = ACTIVE
        .get()
        .ok_or_else(|| std::io::Error::other("Mod folder is unavailable"))?;
    mods::change(&active.root, name, change)
}

pub(crate) fn mod_restart_pending(entries: &[Entry]) -> bool {
    ACTIVE.get().is_some_and(|active| {
        entries
            .iter()
            .filter(|entry| entry.enabled)
            .ne(active.order.iter().filter(|entry| entry.enabled))
    })
}

fn asset_tail<'a>(full: &'a str, game: &str) -> Option<&'a str> {
    let full = full.strip_prefix("//?/").unwrap_or(full);
    let tail = full
        .strip_prefix("g:")
        .or_else(|| full.strip_prefix(game))?;
    // On a mounted virtual drive, G:foo resolves at the package root.
    Some(tail)
}

pub(super) fn replacement(path: &[u16]) -> Option<Vec<u16>> {
    let active = ACTIVE.get()?;
    if active.assets.is_empty() {
        return None;
    }
    let path = String::from_utf16(path)
        .ok()?
        .replace('\\', "/")
        .to_ascii_lowercase();
    let key = mods::asset_key(asset_tail(&path, &active.game)?)?;
    active.assets.get(&key).cloned()
}

#[cfg(test)]
#[test]
fn path_scope_is_the_title_mount_or_its_host_path() {
    let game = "c:/game/";
    assert_eq!(asset_tail("g:/common.rpf", game), Some("/common.rpf"));
    assert_eq!(
        asset_tail("//?/c:/game/common.rpf", game),
        Some("common.rpf")
    );
    assert_eq!(asset_tail("c:/game-copy/common.rpf", game), None);
    assert_eq!(asset_tail("t:/common.rpf", game), None);
    assert_eq!(asset_tail("common.rpf", game), None);
}

#[cfg(test)]
#[test]
fn title_opens_the_selected_mod_for_reads_but_writes_the_base_file() {
    use std::io::{Read, Write};
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::OPEN_EXISTING;

    let temp = std::env::temp_dir().join(format!("larp-mod-files-{}", std::process::id()));
    let title = temp.join("game");
    let mods = temp.join("mods");
    let pack = mods.join("Sample/files");
    std::fs::create_dir_all(&title).unwrap();
    std::fs::create_dir_all(&pack).unwrap();
    std::fs::write(title.join("common.rpf"), "base").unwrap();
    std::fs::write(pack.join("common.rpf"), "override").unwrap();
    mods::change(&mods, "Sample", Change::Toggle).unwrap();
    super::files::mount_at('G', &title);
    mount_mods_at(&title, mods.clone());

    let filename: Vec<u16> = "G:/COMMON.RPF".encode_utf16().chain([0]).collect();
    let open = |access| {
        let handle = super::files::CreateFileW(
            filename.as_ptr(),
            access,
            0,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        );
        assert_ne!(handle, INVALID_HANDLE_VALUE);
        // The file owns the successful Win32 handle.
        unsafe { std::fs::File::from_raw_handle(handle) }
    };
    let changed = mods::change(&mods, "Sample", Change::Toggle).unwrap();
    assert!(mod_restart_pending(&changed));
    let mut contents = String::new();
    open(GENERIC_READ).read_to_string(&mut contents).unwrap();
    assert_eq!(contents, "override");
    open(GENERIC_WRITE).write_all(b"edit").unwrap();
    assert_eq!(
        std::fs::read_to_string(title.join("common.rpf")).unwrap(),
        "edit"
    );
    assert_eq!(
        std::fs::read_to_string(pack.join("common.rpf")).unwrap(),
        "override"
    );
    std::fs::remove_dir_all(temp).unwrap();
}
