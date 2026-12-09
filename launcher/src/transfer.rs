//! Moving saves, settings and caches between Delusion installs (and from a plain larp's
//! `%LOCALAPPDATA%\larp`, which has the same `cache\` and `data\` layout). An export is a
//! folder of that same layout, so it can be copied in again like any install.
//!
//! Nothing is deleted. Saves and settings this install already has are copied to
//! `backups\<time>\` before they're replaced; cache files are only added or refreshed.

use std::path::{Path, PathBuf};

/// What can be moved: (key, label, help, on by default).
pub const ITEMS: [(&str, &str, &str, bool); 4] = [
    (
        "saves",
        "Saves and profile",
        "Your story saves and the game's profile (data\\<title>\\saves and storage). Before anything here is replaced, the current ones are copied to backups\\ in this Delusion folder.",
        true,
    ),
    (
        "settings",
        "Game settings and key bindings",
        "settings.ini (the F10 menu's options) and bindings.ini (keyboard and mouse). Launcher choices tied to this PC, like the game folder and resolution, are not moved. Also backed up first.",
        true,
    ),
    (
        "shaders",
        "Shader cache",
        "Compiled shaders and pipelines (cache\\shaders, cache\\pipelines). Copying them skips most of the long first start. Ones from a different larp build may be rebuilt anyway; that's safe.",
        true,
    ),
    (
        "streaming",
        "Texture and streaming cache",
        "Decoded textures and streaming data (cache\\images, cache\\dstorage), often several GB. Rebuilt as you play if left out.",
        false,
    ),
];

/// Files and bytes of each item in one install (none: it has none).
pub type Scan = [Option<(u64, u64)>; 4];

/// The folders and files of item `i` under `root`, as paths relative to it.
fn parts(root: &Path, i: usize) -> Vec<PathBuf> {
    let titles = || -> Vec<PathBuf> {
        let Ok(rd) = std::fs::read_dir(root.join("data")) else { return Vec::new() };
        let mut v: Vec<PathBuf> = rd.flatten().filter(|e| e.path().is_dir()).map(|e| PathBuf::from("data").join(e.file_name())).collect();
        v.sort();
        v
    };
    let candidates: Vec<PathBuf> = match ITEMS[i].0 {
        "saves" => titles().into_iter().flat_map(|t| [t.join("saves"), t.join("storage")]).collect(),
        "settings" => {
            let mut v: Vec<PathBuf> = titles().into_iter().map(|t| t.join("settings.ini")).collect();
            v.push("bindings.ini".into());
            v
        }
        "shaders" => vec!["cache/shaders".into(), "cache/pipelines".into()],
        _ => vec!["cache/images".into(), "cache/dstorage".into()],
    };
    candidates.into_iter().filter(|p| root.join(p).exists()).collect()
}

/// Every file under `root`'s `rel` (a file or a folder), relative to `root`.
fn files(root: &Path, rel: &Path, out: &mut Vec<PathBuf>) {
    let at = root.join(rel);
    if at.is_file() {
        out.push(rel.to_path_buf());
        return;
    }
    let Ok(rd) = std::fs::read_dir(&at) else { return };
    for e in rd.flatten() {
        let r = rel.join(e.file_name());
        match e.file_type() {
            Ok(t) if t.is_dir() => files(root, &r, out),
            Ok(t) if t.is_file() => out.push(r),
            _ => {}
        }
    }
}

fn item_files(root: &Path, i: usize) -> Vec<PathBuf> {
    let mut v = Vec::new();
    for p in parts(root, i) {
        files(root, &p, &mut v);
    }
    v
}

/// What each item holds in the install at `root`.
pub fn scan(root: &Path) -> Scan {
    std::array::from_fn(|i| {
        let f = item_files(root, i);
        if f.is_empty() {
            return None;
        }
        let bytes = f.iter().filter_map(|p| std::fs::metadata(root.join(p)).ok()).map(|m| m.len()).sum();
        Some((f.len() as u64, bytes))
    })
}

/// The install root a picked folder stands for: the folder itself, its parent (a `data` or
/// `cache` folder was picked) or its `larp` child (`%LOCALAPPDATA%` was picked). None: no
/// install there.
pub fn root_of(picked: &Path) -> Option<PathBuf> {
    let is_root = |p: &Path| p.join("data").is_dir() || p.join("cache").is_dir();
    if is_root(picked) {
        return Some(picked.to_path_buf());
    }
    if is_root(&picked.join("larp")) {
        return Some(picked.join("larp"));
    }
    // a data, cache, title (data\<title>) or saves folder inside an install
    picked.ancestors().skip(1).take(3).find(|p| is_root(p)).map(Path::to_path_buf)
}

/// Plain larp's own folders (`%LOCALAPPDATA%\larp`), where it has any.
pub fn plain_larp() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("larp");
    (p.join("data").is_dir() || p.join("cache").is_dir()).then_some(p)
}

fn same_place(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Whether the copy at `to` already matches `from` (same size and time): skipped.
fn same_file(from: &Path, to: &Path) -> bool {
    let (Ok(a), Ok(b)) = (std::fs::metadata(from), std::fs::metadata(to)) else { return false };
    a.len() == b.len() && a.modified().ok().is_some() && a.modified().ok() == b.modified().ok()
}

/// `YYYY-MM-DD HHMMSS` (UTC) for folder names.
pub fn stamp() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // civil from days (Howard Hinnant)
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}{:02}{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

fn mb(bytes: u64) -> String {
    if bytes >= 1 << 30 {
        format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64)
    } else if bytes >= 1 << 20 {
        format!("{} MB", (bytes + (1 << 19)) >> 20)
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

/// A short "N files, X MB" for an item.
pub fn size_text(s: Option<(u64, u64)>) -> String {
    match s {
        None => "none".into(),
        Some((n, b)) => format!("{n} file{}, {}", if n == 1 { "" } else { "s" }, mb(b)),
    }
}

/// Copies the `chosen` items from the install at `from` to the one at `to`. Saves and
/// settings already at `to` go to `backup` first (when given). `progress` hears how far it is.
pub fn copy(from: &Path, to: &Path, chosen: &[bool; 4], backup: Option<&Path>, progress: &dyn Fn(String)) -> Result<String, String> {
    if same_place(from, to) {
        return Err("That's this install's own folder: choose another one.".into());
    }
    let mut copied = 0u64;
    let mut skipped = 0u64;
    let mut bytes = 0u64;
    let mut backed = 0u64;
    let mut failed: Vec<String> = Vec::new();
    for (i, item) in ITEMS.iter().enumerate() {
        if !chosen[i] {
            continue;
        }
        let list = item_files(from, i);
        let total = list.len();
        if let (Some(b), "saves" | "settings") = (backup, item.0) {
            for rel in item_files(to, i) {
                let (src, dst) = (to.join(&rel), b.join(&rel));
                if let Some(d) = dst.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                match std::fs::copy(&src, &dst) {
                    Ok(_) => backed += 1,
                    Err(e) => return Err(format!("Couldn't back up {} ({e}), so nothing of {} was replaced.", rel.display(), item.1.to_lowercase())),
                }
            }
        }
        for (n, rel) in list.iter().enumerate() {
            if n % 200 == 0 {
                progress(format!("Copying {}… {} of {} files", item.1.to_lowercase(), n, total));
            }
            let (src, dst) = (from.join(rel), to.join(rel));
            if same_file(&src, &dst) {
                skipped += 1;
                continue;
            }
            if let Some(d) = dst.parent()
                && let Err(e) = std::fs::create_dir_all(d)
            {
                failed.push(format!("{} ({e})", rel.display()));
                continue;
            }
            match std::fs::copy(&src, &dst) {
                Ok(b) => {
                    copied += 1;
                    bytes += b;
                }
                Err(e) => failed.push(format!("{} ({e})", rel.display())),
            }
        }
    }
    let mut msg = format!("Copied {copied} file{} ({})", if copied == 1 { "" } else { "s" }, mb(bytes));
    if skipped > 0 {
        msg += &format!(", {skipped} already up to date");
    }
    if backed > 0
        && let Some(b) = backup
    {
        msg += &format!(". The {backed} replaced save and settings files are in {}", b.display());
    }
    if !failed.is_empty() {
        msg += &format!(". {} couldn't be copied, first: {}", failed.len(), failed[0]);
        return Err(msg);
    }
    Ok(msg + ".")
}

/// Whether the game (larp.exe) is running now.
pub fn game_running() -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("tasklist")
        .creation_flags(0x0800_0000)
        .args(["/FI", "IMAGENAME eq larp.exe", "/NH"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains("larp.exe"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(root: &Path, files: &[(&str, &str)]) {
        for (p, body) in files {
            let f = root.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, body).unwrap();
        }
    }

    #[test]
    fn copies_the_chosen_items_and_backs_up_saves_first() {
        let base = std::env::temp_dir().join(format!("delusion-transfer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (a, b, bk) = (base.join("a"), base.join("b"), base.join("b/backups/now"));
        tree(&a, &[("data/T/saves/s1", "new save"), ("data/T/settings.ini", "x=1"), ("bindings.ini", "k"), ("cache/shaders/s", "sh"), ("cache/images/i", "img")]);
        tree(&b, &[("data/T/saves/s1", "old save"), ("data/T/settings.ini", "x=0")]);
        let s = scan(&a);
        assert_eq!(s[0], Some((1, 8)));
        assert_eq!(s[3], Some((1, 3)));
        let r = copy(&a, &b, &[true, true, true, false], Some(&bk), &|_| {}).unwrap();
        assert!(r.starts_with("Copied 4 files"), "{r}");
        assert_eq!(std::fs::read_to_string(b.join("data/T/saves/s1")).unwrap(), "new save");
        assert_eq!(std::fs::read_to_string(bk.join("data/T/saves/s1")).unwrap(), "old save");
        assert_eq!(std::fs::read_to_string(bk.join("data/T/settings.ini")).unwrap(), "x=0");
        assert!(!b.join("cache/images/i").exists(), "streaming cache not chosen");
        // Again: everything is up to date.
        let r = copy(&a, &b, &[false, false, true, false], None, &|_| {}).unwrap();
        assert!(r.contains("1 already up to date"), "{r}");
        assert!(copy(&a, &a, &[true; 4], None, &|_| {}).is_err());
        assert_eq!(root_of(&a.join("data")).as_deref(), Some(a.as_path()));
        assert_eq!(root_of(&a.join("data/T/saves")).as_deref(), Some(a.as_path()));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn stamps_a_date() {
        let s = stamp();
        assert_eq!(s.len(), 17, "{s}");
        assert!(s.starts_with("20"));
    }
}
