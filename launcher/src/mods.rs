use std::fs;
use std::io;
use std::path::Path;

use crate::mod_catalog::{self, Entry};

pub fn import(root: &Path, source: &Path, game: &Path) -> io::Result<String> {
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "Select the mod folder that contains files.",
        )
    };
    let name = source
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(invalid)?;
    let parent = source.parent().ok_or_else(invalid)?;
    let catalog = mod_catalog::entries(parent)?;
    let selected = catalog
        .into_iter()
        .find(|entry| entry.name == name)
        .ok_or_else(invalid)?;
    let matching = mod_catalog::overrides(
        parent,
        game,
        &[Entry {
            enabled: true,
            ..selected
        }],
    )?;
    if matching.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "No supported files match this game's package.",
        ));
    }
    mod_catalog::entries(root)?;
    fs::create_dir_all(root)?;
    let destination = root.join(name);
    if destination.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "A mod with that folder name is already installed.",
        ));
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let staging = root.join(format!(".import-{}-{stamp}", std::process::id()));
    fs::create_dir(&staging)?;
    let result = (|| {
        for (asset, input) in matching {
            let output = staging.join("files").join(asset);
            fs::create_dir_all(output.parent().expect("staged file has a parent"))?;
            fs::copy(input, output)?;
        }
        fs::rename(&staging, destination)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result.map(|()| name.to_owned())
}
