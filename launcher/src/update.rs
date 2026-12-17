//! Updates from GitHub Releases. The check is one small API request (at
//! most once a day, off the window's thread); the download only happens
//! when the player clicks Update. An update is staged in full under
//! `<package>\.update` (download, SHA-256 check, unpack) before anything in
//! the package changes, and the swap itself is a list of renames that is
//! undone in reverse if any of them fails.
//!
//! What a release needs: an asset named `Delusion.zip` holding the
//! package (`bin\larp.exe` and `Delusion.exe` at its top or one folder in),
//! and a SHA-256 for it: GitHub's own asset digest (added to every upload),
//! a `Delusion.zip.sha256` / `SHA256SUMS` asset, or a line in the
//! release notes naming `Delusion.zip` and its hash. Every hash found
//! must match.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const API: &str = "https://api.github.com/repos/DelusionalWizard/Delusion/releases/latest";
pub const ASSET: &str = "Delusion.zip";
/// The package's name before the repository became Delusion; still taken from a release.
const OLD_ASSET: &str = "DelusionFix.zip";
/// The staging folder inside the package.
pub const STAGE: &str = ".update";
/// Where the running launcher moves itself during an update.
pub const OLD_EXE: &str = "Delusion.old.exe";
pub const DAY: u64 = 24 * 60 * 60;

/// The package's version (the repository's `VERSION` file).
pub fn current() -> &'static str {
    include_str!("../../VERSION").trim()
}

/// The release API, or `DELUSION_UPDATE_API` (a test release server).
pub fn api() -> String {
    std::env::var("DELUSION_UPDATE_API").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| {
        if current().contains('-') {
            API.trim_end_matches("/latest").to_owned()
        } else {
            API.into()
        }
    })
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// ---- versions ---------------------------------------------------------------

/// `major.minor.patch`; a pre-release (`1.5.2-cpu.1`) sorts before its release.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
    pub release: bool,
    suffix: Vec<Identifier>,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Identifier {
    Number(u64),
    Label(String),
}

pub fn parse_version(s: &str) -> Option<Version> {
    let s = s.trim();
    let s = s.strip_prefix(['v', 'V']).unwrap_or(s);
    let s = s.split('+').next()?;
    let (core, pre) = match s.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (s, None),
    };
    let mut parts = core.split('.');
    let mut next = |required: bool| -> Option<u32> {
        match parts.next() {
            Some(p) => p.parse().ok(),
            None if required => None,
            None => Some(0),
        }
    };
    let mut suffix = Vec::new();
    if let Some(pre) = pre {
        for part in pre.split('.') {
            if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-') {
                return None;
            }
            suffix.push(if part.bytes().all(|byte| byte.is_ascii_digit()) {
                Identifier::Number(part.parse().ok()?)
            } else {
                Identifier::Label(part.to_owned())
            });
        }
    }
    let v = Version { major: next(true)?, minor: next(false)?, patch: next(false)?, release: pre.is_none(), suffix };
    parts.next().is_none().then_some(v)
}

/// Whether `latest` is a newer version than `current` (false if either is unreadable).
pub fn is_newer(latest: &str, current: &str) -> bool {
    matches!((parse_version(latest), parse_version(current)), (Some(l), Some(c)) if l > c)
}

// ---- the release ------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Release {
    /// Without the `v`.
    pub version: String,
    pub zip_url: String,
    pub size: u64,
    /// Hashes published with the release (GitHub's digest, the notes).
    pub sha256: Vec<String>,
    /// A checksum file to fetch.
    pub sha_url: Option<String>,
}

/// Reads what [`check`]'s script prints: `tag=`, `asset=name|url|size|digest`, `body=` lines.
pub fn parse_release(text: &str) -> Result<Release, String> {
    let mut r = Release::default();
    let mut body = Vec::new();
    for line in text.lines() {
        if let Some(t) = line.strip_prefix("tag=") {
            r.version = t.trim().trim_start_matches(['v', 'V']).to_owned();
        } else if let Some(a) = line.strip_prefix("asset=") {
            let f: Vec<&str> = a.trim().split('|').collect();
            let (name, url) = (f.first().copied().unwrap_or(""), f.get(1).copied().unwrap_or(""));
            if name.eq_ignore_ascii_case(ASSET) || (name.eq_ignore_ascii_case(OLD_ASSET) && r.zip_url.is_empty()) {
                r.zip_url = url.into();
                r.size = f.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
                if let Some(h) = f.get(3).and_then(|d| d.strip_prefix("sha256:")).filter(|h| is_hex64(h)) {
                    r.sha256.push(h.to_ascii_lowercase());
                }
            } else if ["delusion.zip.sha256", "delusionfix.zip.sha256", "sha256sums", "sha256sums.txt", "checksums.txt"].contains(&name.to_ascii_lowercase().as_str()) {
                r.sha_url = Some(url.into());
            }
        } else if let Some(b) = line.strip_prefix("body=") {
            body.push(b);
        }
    }
    if let Some(h) = hash_for_zip(&body.join("\n")) {
        r.sha256.push(h);
    }
    if parse_version(&r.version).is_none() {
        return Err("GitHub didn't say which version the latest release is.".into());
    }
    Ok(r)
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The SHA-256 of `Delusion.zip` in a checksum file or release notes: the
/// hash on a line naming the zip, else the only hash in the text.
pub fn hash_for_zip(text: &str) -> Option<String> {
    let hashes = |l: &str| -> Vec<String> {
        l.split(|c: char| !c.is_ascii_hexdigit()).filter(|t| is_hex64(t)).map(str::to_ascii_lowercase).collect()
    };
    if let Some(h) = text.lines().filter(|l| { let l = l.to_ascii_lowercase(); l.contains("delusion.zip") || l.contains("delusionfix.zip") }).find_map(|l| hashes(l).into_iter().next()) {
        return Some(h);
    }
    let all = hashes(text);
    (all.len() == 1).then(|| all[0].clone())
}

// ---- processes --------------------------------------------------------------

fn powershell(script: &str) -> Command {
    let mut c = Command::new("powershell.exe");
    c.creation_flags(CREATE_NO_WINDOW).args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script]);
    c.env_remove("PSModulePath"); // as `tasks::powershell`
    c
}

const PREAMBLE: &str = "$ErrorActionPreference = 'Stop'; $ProgressPreference = 'SilentlyContinue'; \
    try { [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12 } catch {}; \
    [Console]::OutputEncoding = [Text.Encoding]::UTF8; ";

/// A network failure in plain English.
fn net_error(stderr: &str) -> String {
    let s = stderr.to_ascii_lowercase();
    if s.contains("unable to connect") || s.contains("could not be resolved") || s.contains("no such host") || s.contains("timed out") {
        "Couldn't reach GitHub: check your internet connection, then try again.".into()
    } else if s.contains("(403)") || s.contains("rate limit") {
        "GitHub turned the request away for now (too many requests). Try again in an hour.".into()
    } else if s.contains("(404)") {
        "No Delusion release was found on GitHub.".into()
    } else {
        let last = stderr.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("no reason given");
        format!("The download from GitHub didn't finish ({last}). Try again.")
    }
}

/// The latest release (the small API request).
pub fn check(api: &str) -> Result<Release, String> {
    let script = format!(
        "{PREAMBLE}$releases = Invoke-RestMethod -UseBasicParsing -TimeoutSec 30 -Uri $env:DELUSION_URL \
         -Headers @{{ 'User-Agent' = 'Delusion-launcher'; 'Accept' = 'application/vnd.github+json' }}; \
         foreach ($r in @($releases)) {{ if ($r.draft) {{ continue }}; \
         'tag=' + $r.tag_name; \
         foreach ($a in $r.assets) {{ 'asset=' + $a.name + '|' + $a.browser_download_url + '|' + $a.size + '|' + $a.digest }}; \
         foreach ($l in ([string]$r.body -split \"`n\")) {{ 'body=' + $l.TrimEnd() }} }}"
    );
    let out = powershell(&script).env("DELUSION_URL", api).output().map_err(|e| format!("Couldn't start PowerShell: {e}"))?;
    if !out.status.success() {
        return Err(net_error(&String::from_utf8_lossy(&out.stderr)));
    }
    choose_release(&String::from_utf8_lossy(&out.stdout), current())
}

/// Experimental installations follow their own preview channel and stable
/// releases. Capture each release's asset and checksums together.
fn choose_release(text: &str, installed: &str) -> Result<Release, String> {
    let current = parse_version(installed).ok_or("Invalid installed version.")?;
    let mut selected = None;
    let mut section = String::new();
    for line in text.lines().chain(std::iter::once("tag=")) {
        if line.starts_with("tag=") && !section.is_empty() {
            if let Ok(release) = parse_release(&section)
                && let Some(version) = parse_version(&release.version)
                && (version.release || version.suffix.first() == current.suffix.first())
                && selected.as_ref().is_none_or(|(best, _)| version > *best)
            {
                selected = Some((version, release));
            }
            section.clear();
        }
        section.push_str(line);
        section.push('\n');
    }
    selected.map(|(_, release)| release).ok_or_else(|| "No release found for this update channel.".into())
}

/// Downloads `url` to `to`, reporting the bytes so far every quarter second.
fn download(url: &str, to: &Path, progress: &dyn Fn(u64)) -> Result<(), String> {
    let script = format!(
        "{PREAMBLE}Invoke-WebRequest -UseBasicParsing -Uri $env:DELUSION_URL -OutFile $env:DELUSION_OUT \
         -Headers @{{ 'User-Agent' = 'Delusion-launcher' }}"
    );
    let mut child = powershell(&script)
        .env("DELUSION_URL", url)
        .env("DELUSION_OUT", to)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Couldn't start PowerShell: {e}"))?;
    let stderr = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut e) = stderr {
            let _ = std::io::Read::read_to_string(&mut e, &mut s);
        }
        s
    });
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break s;
        }
        progress(std::fs::metadata(to).map(|m| m.len()).unwrap_or(0));
        std::thread::sleep(std::time::Duration::from_millis(250));
    };
    let err = reader.join().unwrap_or_default();
    if status.success() && to.is_file() { Ok(()) } else { Err(net_error(&err)) }
}

/// Unpacks `zip` into `to` with Windows' own `tar.exe` (PowerShell's
/// `Expand-Archive` where that is missing).
fn extract(zip: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("Couldn't make a folder to unpack the update into ({e})."))?;
    let tar = PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())).join(r"System32\tar.exe");
    if tar.is_file() {
        let ok = Command::new(&tar).creation_flags(CREATE_NO_WINDOW).arg("-xf").arg(zip).arg("-C").arg(to).output().is_ok_and(|o| o.status.success());
        if ok {
            return Ok(());
        }
        let _ = std::fs::remove_dir_all(to);
        let _ = std::fs::create_dir_all(to);
    }
    let out = powershell(&format!("{PREAMBLE}Expand-Archive -LiteralPath $env:DELUSION_ZIP -DestinationPath $env:DELUSION_OUT -Force"))
        .env("DELUSION_ZIP", zip)
        .env("DELUSION_OUT", to)
        .output()
        .map_err(|e| format!("Couldn't start PowerShell: {e}"))?;
    if out.status.success() { Ok(()) } else { Err("The update couldn't be unpacked: the download may be damaged. Try again.".into()) }
}

/// Whether the game (or anything else from `bin\larp.exe`) is running.
pub fn game_running() -> bool {
    let Ok(out) = Command::new("tasklist.exe").creation_flags(CREATE_NO_WINDOW).args(["/NH", "/FO", "CSV"]).output() else { return false };
    let text = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
    text.contains("\"larp.exe\"") || text.contains(&format!("\"{}\"", crate::model::GAME_EXE))
}

// ---- SHA-256 ----------------------------------------------------------------

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
    0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
    0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
    0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

pub struct Sha256 {
    h: [u32; 8],
    buf: [u8; 64],
    used: usize,
    total: u64,
}

impl Sha256 {
    pub fn new() -> Sha256 {
        Sha256 {
            h: [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19],
            buf: [0; 64],
            used: 0,
            total: 0,
        }
    }

    fn block(&mut self, b: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.h;
        for i in 0..64 {
            let t1 = h
                .wrapping_add(e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25))
                .wrapping_add((e & f) ^ (!e & g))
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let t2 = (a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22)).wrapping_add((a & b) ^ (a & c) ^ (b & c));
            (h, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(t2));
        }
        for (s, v) in self.h.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *s = s.wrapping_add(v);
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total += data.len() as u64;
        while !data.is_empty() {
            let n = (64 - self.used).min(data.len());
            self.buf[self.used..self.used + n].copy_from_slice(&data[..n]);
            self.used += n;
            data = &data[n..];
            if self.used == 64 {
                let b = self.buf;
                self.block(&b);
                self.used = 0;
            }
        }
    }

    pub fn hex(mut self) -> String {
        let bits = self.total * 8;
        self.update(&[0x80]);
        while self.used != 56 {
            self.update(&[0]);
        }
        self.update(&bits.to_be_bytes());
        self.h.iter().map(|v| format!("{v:08x}")).collect()
    }
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut s = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            return Ok(s.hex());
        }
        s.update(&buf[..n]);
    }
}

// ---- what is kept, staging and the swap ------------------------------------

/// Package-level entries that belong to the player: never replaced (a new
/// package's copy is only added where the player has none).
const KEEP_TOP: [&str; 9] = ["options.ini", "bindings.ini", "controller-bindings.ini", "launcher.ini", "data", "cache", "logs", "mods", "backups"];
/// Entries of `bin` that Setup downloaded: moved into the new `bin`.
const KEEP_BIN: [&str; 8] = ["dlss", "fsr", "streamline", "directstorage", "xess", "D3D12", "SDL3.dll", "mfg"];

pub fn kept_top(name: &str) -> bool {
    KEEP_TOP.iter().any(|k| k.eq_ignore_ascii_case(name)) || name.eq_ignore_ascii_case(STAGE) || name.eq_ignore_ascii_case(OLD_EXE)
}

pub fn kept_in_bin(name: &str) -> bool {
    KEEP_BIN.iter().any(|k| k.eq_ignore_ascii_case(name))
}

/// The release checksum covers the whole ZIP. Check the file set too,
/// before letting a bundled runtime supersede the installed one. Never mix
/// versions. Missing or partial sets keep the player's entire directory.
fn bundled_runtime(bin: &Path, name: &str) -> std::io::Result<bool> {
    let required: &[&str] = if name.eq_ignore_ascii_case("streamline") {
        crate::model::STREAMLINE_SETUP_FILES
    } else if name.eq_ignore_ascii_case("directstorage") {
        crate::model::DIRECTSTORAGE_SETUP_FILES
    } else {
        return Ok(false);
    };
    let folder = bin.join(name);
    for file in required {
        match std::fs::symlink_metadata(folder.join(file)) {
            Ok(info) if info.is_file() && info.len() > 0 => {}
            Ok(_) => return Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

/// The package inside an unpacked zip: its top, or the one folder holding it.
pub fn find_package(dir: &Path) -> Option<PathBuf> {
    let is_pkg = |d: &Path| d.join("bin").join("larp.exe").is_file() && d.join("Delusion.exe").is_file();
    if is_pkg(dir) {
        return Some(dir.to_path_buf());
    }
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| p.is_dir() && is_pkg(p))
}

fn names(dir: &Path) -> std::io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        names.push(entry?.file_name().into_string().map_err(|_| std::io::Error::other("Invalid file name."))?);
    }
    names.sort();
    Ok(names)
}

/// The renames that put the package at `new` in place of `root`'s, with
/// everything replaced parked under `backup`.
fn plan(root: &Path, new: &Path, backup: &Path) -> std::io::Result<Vec<(PathBuf, PathBuf)>> {
    let mut m = Vec::new();
    if root.join("Delusion.exe").exists() {
        m.push((root.join("Delusion.exe"), root.join(OLD_EXE)));
    }
    for n in names(new)? {
        if n.eq_ignore_ascii_case("bin") || n.eq_ignore_ascii_case("Delusion.exe") {
            continue;
        }
        let here = root.join(&n);
        if kept_top(&n) {
            if !here.exists() {
                m.push((new.join(&n), here));
            }
            continue;
        }
        if here.exists() {
            m.push((here.clone(), backup.join(&n)));
        }
        m.push((new.join(&n), here));
    }
    let (old_bin, new_bin) = (root.join("bin"), new.join("bin"));
    let old_names = names(&old_bin)?;
    if old_bin.exists() {
        m.push((old_bin.clone(), backup.join("bin")));
    }
    m.push((new_bin.clone(), old_bin.clone()));
    for n in old_names.iter().filter(|n| kept_in_bin(n)) {
        // Inspect the staged package before moving either bin. The previous
        // copy stays in the backup until the whole transaction succeeds.
        if bundled_runtime(&new_bin, n)? {
            continue;
        }
        if new_bin.join(n).try_exists()? {
            m.push((old_bin.join(n), backup.join("bin-new").join(n)));
        }
        m.push((backup.join("bin").join(n), old_bin.join(n)));
    }
    m.push((new.join("Delusion.exe"), root.join("Delusion.exe")));
    Ok(m)
}

/// Why a swap failed; `restored` when every rename was undone.
#[derive(Debug)]
pub struct SwapError {
    pub message: String,
    pub restored: bool,
}

pub fn swap(root: &Path, new: &Path, backup: &Path) -> Result<(), SwapError> {
    swap_failing_at(root, new, backup, None)
}

fn swap_failing_at(root: &Path, new: &Path, backup: &Path, fail_at: Option<usize>) -> Result<(), SwapError> {
    let early = |message: String| SwapError { message, restored: true };
    let old = root.join(OLD_EXE);
    if old.exists() && std::fs::remove_file(&old).is_err() {
        return Err(early("An older Delusion.exe from the last update is still running. Close it, then try again.".into()));
    }
    if backup.exists() {
        std::fs::remove_dir_all(backup).map_err(|e| early(format!("Couldn't clear {} ({e}).", backup.display())))?;
    }
    std::fs::create_dir_all(backup.join("bin-new")).map_err(|e| early(format!("Couldn't make {} ({e}).", backup.display())))?;
    let moves = plan(root, new, backup).map_err(|e| early(format!("Couldn't scan the installation ({e}).")))?;
    let mut done: Vec<&(PathBuf, PathBuf)> = Vec::new();
    for (i, mv) in moves.iter().enumerate() {
        let r = if fail_at == Some(i) { Err(std::io::Error::other("test failure")) } else { std::fs::rename(&mv.0, &mv.1) };
        if let Err(e) = r {
            let what = mv.0.strip_prefix(root).or_else(|_| mv.0.strip_prefix(new)).unwrap_or(&mv.0).display().to_string();
            let mut restored = true;
            for (from, to) in done.iter().rev().map(|m| (&m.0, &m.1)) {
                restored &= std::fs::rename(to, from).is_ok();
            }
            let why = if e.raw_os_error() == Some(32) || e.raw_os_error() == Some(5) {
                format!("{what} is in use. Close the game and any window showing the Delusion folder, then try again.")
            } else {
                format!("Couldn't replace {what} ({e}).")
            };
            let message = if restored {
                format!("{why} Nothing was changed.")
            } else {
                format!("{why} Putting the old files back failed too: they are in {}.", backup.display())
            };
            return Err(SwapError { message, restored });
        }
        done.push(mv);
    }
    Ok(())
}

/// Keep files displaced by a successful upgrade outside the executable
/// search path. Unmanaged files in the old bin can include local tools or
/// custom folders. They must neither disappear with staging nor become
/// active DLLs in a new installation. If the backup cannot be parked, the
/// next startup can retry with the original staging directory intact.
fn finish_install(root: &Path) -> std::io::Result<()> {
    let stage = root.join(STAGE);
    let old = stage.join("old");
    if old.join("bin").try_exists()? {
        let backups = root.join("backups");
        std::fs::create_dir_all(&backups)?;
        let destination = backups.join(format!("update-{}", crate::transfer::unique_stamp()));
        std::fs::rename(old, destination)?;
    }
    if stage.try_exists()? {
        std::fs::remove_dir_all(stage)?;
    }
    Ok(())
}

/// At start: finish what an update left (the old launcher, the staging
/// folder), and put `bin` back if an update was cut off half-way.
pub fn cleanup_at_start(root: &Path) {
    let stage = root.join(STAGE);
    let backup_bin = stage.join("old").join("bin");
    let bin = root.join("bin");
    if !bin.join("larp.exe").is_file() && backup_bin.join("larp.exe").is_file() && !bin.exists() {
        let _ = std::fs::rename(&backup_bin, &bin);
    }
    // A power loss between swapping bin and restoring the runtime folders
    // leaves user files in staging. Never clean up those files on failure.
    if backup_bin.exists() {
        let Ok(entries) = names(&backup_bin) else { return };
        for name in entries.into_iter().filter(|name| kept_in_bin(name)) {
            // The in-place bin is now the staged release. Use the same
            // precedence as plan(), even if power failed mid-swap.
            match bundled_runtime(&bin, &name) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(_) => return, // retain staging so recovery can retry
            }
            let destination = bin.join(&name);
            if destination.exists() {
                let template = stage.join("old").join("bin-new").join(&name);
                if std::fs::rename(&destination, template).is_err() {
                    return;
                }
            }
            if std::fs::rename(backup_bin.join(name), destination).is_err() {
                return;
            }
        }
    }
    if !root.join("Delusion.exe").exists() && root.join(OLD_EXE).exists() {
        let _ = std::fs::rename(root.join(OLD_EXE), root.join("Delusion.exe"));
    }
    if !backup_bin.exists() || root.join("bin").join("larp.exe").is_file() {
        let _ = finish_install(root);
    }
    // the previous launcher may still be closing
    for _ in 0..20 {
        if !root.join(OLD_EXE).exists() || std::fs::remove_file(root.join(OLD_EXE)).is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

/// The whole update: check, download, verify, unpack, swap. `progress`
/// gets one plain line per step. Leaves the package as it was on failure.
pub fn run(root: &Path, api: &str, progress: &dyn Fn(String)) -> Result<String, String> {
    if !root.join("bin").join("larp.exe").is_file() {
        return Err("This Delusion.exe isn't in the Delusion folder, so it can't update the package.".into());
    }
    if game_running() {
        return Err("The game is running. Close it, then update.".into());
    }
    let _session_guard = session_guard(root)?;
    progress("Looking at the latest release…".into());
    let rel = check(api)?;
    if !is_newer(&rel.version, current()) {
        return Err(format!("Delusion {} is already the latest version.", current()));
    }
    if rel.zip_url.is_empty() {
        return Err(format!("The {} release has no {ASSET} to download yet. Try again later.", rel.version));
    }
    let stage = root.join(STAGE);
    if stage.exists() {
        return Err(format!("An unfinished update still has files in {}. Restart Delusion to recover them.", stage.display()));
    }
    let result = stage_and_swap(root, &stage, &rel, progress);
    match &result {
        Ok(()) => {
            let _ = finish_install(root);
        }
        Err((_, false)) => {} // the backup still holds the player's files
        Err((_, true)) => {
            let _ = std::fs::remove_dir_all(&stage);
        }
    }
    result.map(|()| rel.version).map_err(|(m, _)| m)
}

fn session_guard(root: &Path) -> Result<std::fs::File, String> {
    use std::os::windows::fs::OpenOptionsExt;
    let logs = root.join("logs");
    std::fs::create_dir_all(&logs).map_err(|e| format!("Couldn't open the logs folder ({e})."))?;
    std::fs::OpenOptions::new()
        .create(true).truncate(false).read(true).write(true).share_mode(0)
        .open(logs.join("session.lock"))
        .map_err(|e| match e.raw_os_error() {
            Some(32) => "This installation is already preparing shaders or running the game.".into(),
            _ => format!("Couldn't lock the installation ({e})."),
        })
}

fn stage_and_swap(root: &Path, stage: &Path, rel: &Release, progress: &dyn Fn(String)) -> Result<(), (String, bool)> {
    let fail = |m: String| (m, true);
    let dl = stage.join("download");
    std::fs::create_dir_all(&dl).map_err(|e| fail(format!("Couldn't make a folder for the download in the Delusion folder ({e}). Is it read-only?")))?;
    let zip = dl.join(ASSET);
    let v = &rel.version;
    download(&rel.zip_url, &zip, &|bytes| {
        let mb = bytes as f64 / 1048576.0;
        progress(if rel.size > 0 {
            format!("Downloading Delusion {v}… {}%", (bytes * 100 / rel.size).min(100))
        } else {
            format!("Downloading Delusion {v}… {mb:.0} MB")
        })
    })
    .map_err(fail)?;
    let mut expected = rel.sha256.clone();
    if let Some(url) = &rel.sha_url {
        let file = dl.join("checksum.txt");
        download(url, &file, &|_| {}).map_err(fail)?;
        if let Some(h) = std::fs::read_to_string(&file).ok().as_deref().and_then(hash_for_zip) {
            expected.push(h);
        }
    }
    if expected.is_empty() {
        return Err(fail(format!("The {v} release has no SHA-256 for {ASSET}, so Delusion can't check the download. Get it from GitHub instead.")));
    }
    progress("Checking the download…".into());
    let got = sha256_file(&zip).map_err(|e| fail(format!("Couldn't read the download ({e}).")))?;
    if expected.iter().any(|h| *h != got) {
        return Err(fail("The download doesn't match the checksum published with the release, so it wasn't used. Try again.".into()));
    }
    progress("Unpacking…".into());
    let unpacked = stage.join("new");
    extract(&zip, &unpacked).map_err(fail)?;
    let new = find_package(&unpacked).ok_or_else(|| fail(format!("The {v} download doesn't hold a Delusion package (no bin\\larp.exe and Delusion.exe).")))?;
    progress("Installing…".into());
    if game_running() {
        return Err(fail("The game is running. Close it, then update.".into()));
    }
    swap(root, &new, &stage.join("old")).map_err(|e| (e.message, e.restored))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("delusion-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn put(p: PathBuf, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn read(p: PathBuf) -> String {
        std::fs::read_to_string(&p).unwrap_or_else(|_| panic!("{} missing", p.display()))
    }

    #[test]
    fn versions_compare() {
        assert!(is_newer("2.0.0-experimental.10", "2.0.0-experimental.9"));
        assert!(!is_newer("2.0.0-experimental.2", "2.0.0-experimental.3"));
        assert!(!is_newer("2.0.0-experimental.10", "2.0.0"));
        assert!(is_newer("v1.8.0", "1.7.2"));
        assert!(is_newer("1.7.10", "1.7.9"));
        assert!(is_newer("v2", "1.9.9"));
        assert!(!is_newer("v1.7.2", "1.7.2"));
        assert!(!is_newer("1.7.1", "1.7.2"));
        assert!(!is_newer("v1.5.2-cpu.3", "1.5.2"), "a pre-release isn't newer than its release");
        assert!(is_newer("v1.5.2", "1.5.2-exp.1"));
        assert!(is_newer("1.8.0-exp.1", "1.7.2"));
        assert!(!is_newer("nightly", "1.7.2"));
        assert!(!is_newer("1.8.0", "garbage"));
        assert!(parse_version("1.2.3.4").is_none());
        assert!(!current().is_empty() && parse_version(current()).is_some(), "VERSION reads as a version");
    }

    #[test]
    fn channel_selects_a_whole_release() {
        let feed = "tag=v2.0.0-experimental.10\nasset=Delusion.zip|preferred|1|\n\
            tag=v2.0.0-experimental.9\nasset=Delusion.zip|older|1|\n\
            tag=v3.0.0-dev.1\nasset=Delusion.zip|foreign|1|\ntag=v1.8.0\nasset=Delusion.zip|stable|1|\n";
        assert_eq!(choose_release(feed, "2.0.0-experimental.3").unwrap().zip_url, "preferred");
        assert_eq!(choose_release(feed, "1.7.0").unwrap().zip_url, "stable");
    }

    #[test]
    fn experimental_rc_is_ordered_and_has_its_own_assets() {
        let rc = "v2.0.0-experimental.3.rc.1";
        assert!(is_newer(rc, "2.0.0-experimental.3"));
        assert!(is_newer("2.0.0-experimental.3.rc.2", rc));
        assert!(is_newer("2.0.0-experimental.4", rc));
        assert!(!is_newer(rc, "2.0.0"));
        let feed = format!("tag=v2.0.0-experimental.3\nasset=Delusion.zip|old|1|\n\
            tag={rc}\nasset=Delusion-source.zip|source|2|\nasset=Delusion.zip|windows|3|\n\
            asset=Delusion.zip.sha256|checksum|4|\n");
        let picked = choose_release(&feed, "2.0.0-experimental.3").unwrap();
        assert_eq!(picked.version, "2.0.0-experimental.3.rc.1");
        assert_eq!(picked.zip_url, "windows");
        assert_eq!(picked.sha_url.as_deref(), Some("checksum"));
        assert!(choose_release(&feed, "1.8.0").is_err());
    }

    #[test]
    fn sha256_vectors() {
        let h = |d: &[u8]| {
            let mut s = Sha256::new();
            s.update(d);
            s.hex()
        };
        assert_eq!(h(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(h(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(
            h(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        let mut s = Sha256::new();
        for _ in 0..1000 {
            s.update(&[b'a'; 1000]);
        }
        assert_eq!(s.hex(), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
    }

    #[test]
    fn release_lines_parse() {
        let digest = "a".repeat(64);
        let text = format!(
            "tag=v1.8.0\nasset=DelusionFix.zip|https://x/DelusionFix.zip|1234|sha256:{digest}\nasset=other.zip|https://x/o|5|\nasset=SHA256SUMS|https://x/sums|9|\nbody=## Notes\nbody=SHA-256 (DelusionFix.zip): {}\n",
            "B".repeat(64)
        );
        let r = parse_release(&text).unwrap();
        assert_eq!(r.version, "1.8.0");
        assert_eq!((r.zip_url.as_str(), r.size), ("https://x/DelusionFix.zip", 1234));
        assert_eq!(r.sha256, vec![digest, "b".repeat(64)]);
        assert_eq!(r.sha_url.as_deref(), Some("https://x/sums"));
        assert!(parse_release("tag=\n").is_err());
        let sums = format!("{}  other.zip\n{}  DelusionFix.zip\n", "1".repeat(64), "2".repeat(64));
        assert_eq!(hash_for_zip(&sums), Some("2".repeat(64)));
        assert_eq!(hash_for_zip(&"3".repeat(64)), Some("3".repeat(64)));
        assert_eq!(hash_for_zip("no hash here"), None);
    }

    #[test]
    fn which_files_are_kept() {
        for k in ["options.ini", "Bindings.ini", "controller-bindings.ini", "launcher.ini", "data", "cache", "logs", "mods", STAGE, OLD_EXE] {
            assert!(kept_top(k), "{k}");
        }
        for r in ["Delusion.exe", "series-x.cmd", "configure.cmd", "LarpGpuFixer.exe", "BUILD.txt", "bin"] {
            assert!(!kept_top(r), "{r}");
        }
        for k in ["dlss", "fsr", "streamline", "DirectStorage", "D3D12", "SDL3.dll", "sdl3.dll", "MFG", "xess"] {
            assert!(kept_in_bin(k), "{k}");
        }
        for r in ["larp.exe", "launch.ps1", "shader-replace", "install-set.ps1"] {
            assert!(!kept_in_bin(r), "{r}");
        }
    }

    /// An installed package (old) and an unpacked release (new, one folder in).
    fn packages(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let base = temp(name);
        let root = base.join("Delusion");
        for f in ["Delusion.exe", "LarpGpuFixer.exe", "series-x.cmd", "configure.cmd", "bin/larp.exe", "bin/launch.ps1", "bin/old-only.ps1", "bin/my-tools/data.ini"] {
            put(root.join(f), "old");
        }
        for f in ["options.ini", "bindings.ini", "controller-bindings.ini", "launcher.ini", "data/7952987A/settings.ini", "cache/shaders/a.bin", "logs/play.log", "mods/example/asset.rpf"] {
            put(root.join(f), "mine");
        }
        for f in ["bin/SDL3.dll", "bin/dlss/nvngx_dlss.dll", "bin/fsr/amd_fidelityfx_loader_dx12.dll", "bin/D3D12/D3D12Core.dll", "bin/streamline/sl.interposer.dll", "bin/directstorage/dstorage.dll", "bin/directstorage/dstoragecore.dll",
                  "bin/directstorage/LICENSE.txt", "bin/xess/libxess_fg.dll", "bin/xess/libxell.dll", "bin/mfg/winmm.dll"] {
            put(root.join(f), "downloaded");
        }
        let unpacked = root.join(STAGE).join("new");
        let new = unpacked.join("DelusionFix");
        for f in ["Delusion.exe", "LarpGpuFixer.exe", "series-x.cmd", "series-s.cmd", "configure.cmd", "BUILD.txt", "bin/larp.exe", "bin/launch.ps1", "bin/new-only.ps1"] {
            put(new.join(f), "new");
        }
        for f in ["options.ini", "bindings.ini", "controller-bindings.ini", "bin/SDL3.dll"] {
            put(new.join(f), "template");
        }
        assert_eq!(find_package(&unpacked), Some(new.clone()));
        (base, root, new)
    }

    #[test]
    fn swap_replaces_the_package_and_keeps_the_players_files() {
        let (base, root, new) = packages("swap");
        swap(&root, &new, &root.join(STAGE).join("old")).unwrap();
        for f in ["Delusion.exe", "LarpGpuFixer.exe", "series-x.cmd", "series-s.cmd", "configure.cmd", "BUILD.txt", "bin/larp.exe", "bin/launch.ps1", "bin/new-only.ps1"] {
            assert_eq!(read(root.join(f)), "new", "{f}");
        }
        assert_eq!(read(root.join(OLD_EXE)), "old", "the running launcher moved aside");
        assert!(!root.join("bin/old-only.ps1").exists());
        assert!(!root.join("bin/my-tools").exists());
        for f in ["options.ini", "bindings.ini", "controller-bindings.ini", "launcher.ini", "data/7952987A/settings.ini", "cache/shaders/a.bin", "logs/play.log", "mods/example/asset.rpf"] {
            assert_eq!(read(root.join(f)), "mine", "{f}");
        }
        for f in ["bin/SDL3.dll", "bin/dlss/nvngx_dlss.dll", "bin/fsr/amd_fidelityfx_loader_dx12.dll", "bin/D3D12/D3D12Core.dll", "bin/streamline/sl.interposer.dll", "bin/directstorage/dstorage.dll", "bin/directstorage/dstoragecore.dll",
                  "bin/directstorage/LICENSE.txt", "bin/xess/libxess_fg.dll", "bin/xess/libxell.dll", "bin/mfg/winmm.dll"] {
            assert_eq!(read(root.join(f)), "downloaded", "{f}");
        }
        cleanup_at_start(&root);
        assert!(!root.join(OLD_EXE).exists() && !root.join(STAGE).exists());
        std::fs::remove_dir_all(base).unwrap();
    }

    fn archived_bin(root: &Path) -> PathBuf {
        let entries = names(&root.join("backups")).unwrap();
        let mut archives = entries.iter().filter(|s| s.starts_with("update-"));
        let path = root.join("backups").join(archives.next().unwrap()).join("bin");
        assert!(archives.next().is_none());
        path
    }

    fn runtimes(package: &Path, content: &str) {
        for (name, files) in [
            ("streamline", crate::model::STREAMLINE_SETUP_FILES),
            ("directstorage", crate::model::DIRECTSTORAGE_SETUP_FILES),
        ] {
            for file in files {
                put(package.join("bin").join(name).join(file), content);
            }
        }
    }

    #[test]
    fn runtime_free_update_keeps_both_sets_and_archives_custom_bin_entries() {
        let (base, root, new) = packages("no-runtime-sets");
        runtimes(&root, "installed");
        put(root.join("backups/existing/data.txt"), "previous backup");
        swap(&root, &new, &root.join(STAGE).join("old")).unwrap();
        finish_install(&root).unwrap();
        cleanup_at_start(&root);
        for (name, files) in [
            ("streamline", crate::model::STREAMLINE_SETUP_FILES),
            ("directstorage", crate::model::DIRECTSTORAGE_SETUP_FILES),
        ] {
            for file in files {
                assert_eq!(read(root.join("bin").join(name).join(file)), "installed");
            }
        }
        assert_eq!(read(root.join("backups/existing/data.txt")), "previous backup");
        let saved = archived_bin(&root);
        assert_eq!(read(saved.join("old-only.ps1")), "old");
        assert_eq!(read(saved.join("my-tools/data.ini")), "old");
        assert!(!root.join("bin/my-tools").exists() && !root.join(STAGE).exists());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn complete_packages_win_across_rollback_and_restart() {
        let (base, root, new) = packages("upgraded-runtimes");
        let backup = root.join(STAGE).join("old");
        runtimes(&root, "installed");
        runtimes(&new, "replacement");
        put(root.join("bin/streamline/retired.dll"), "retired");
        let last = plan(&root, &new, &backup).unwrap().len() - 1;
        assert!(swap_failing_at(&root, &new, &backup, Some(last)).unwrap_err().restored);
        assert_eq!(read(root.join("bin/streamline/sl.common.dll")), "installed");
        assert_eq!(read(root.join("bin/directstorage/dstorage.dll")), "installed");
        assert_eq!(read(new.join("bin/streamline/sl.common.dll")), "replacement");
        swap(&root, &new, &backup).unwrap();
        // Simulate a restart before normal post-swap cleanup.
        cleanup_at_start(&root);
        assert_eq!(read(root.join("bin/streamline/sl.common.dll")), "replacement");
        assert_eq!(read(root.join("bin/directstorage/dstorage.dll")), "replacement");
        assert!(!root.join("bin/streamline/retired.dll").exists());
        assert_eq!(read(archived_bin(&root).join("streamline/retired.dll")), "retired");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn incomplete_bundles_never_mix_runtime_files() {
        let (base, root, new) = packages("partial-runtimes");
        runtimes(&root, "installed");
        runtimes(&new, "replacement");
        put(new.join("bin/streamline/sl.reflex.dll"), "");
        std::fs::remove_file(new.join("bin/directstorage/dstoragecore.dll")).unwrap();
        swap(&root, &new, &root.join(STAGE).join("old")).unwrap();
        assert_eq!(read(root.join("bin/streamline/sl.reflex.dll")), "installed");
        assert_eq!(read(root.join("bin/streamline/sl.common.dll")), "installed");
        assert_eq!(read(root.join("bin/directstorage/dstoragecore.dll")), "installed");
        assert_eq!(read(root.join("bin/directstorage/dstorage.dll")), "installed");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn backup_failure_keeps_unmanaged_files_for_next_start() {
        let (base, root, new) = packages("retained-backup");
        let backup = root.join(STAGE).join("old");
        swap(&root, &new, &backup).unwrap();
        put(root.join("backups"), "occupied");
        assert!(finish_install(&root).is_err());
        assert_eq!(read(backup.join("bin/my-tools/data.ini")), "old");
        std::fs::remove_file(root.join("backups")).unwrap();
        cleanup_at_start(&root);
        assert_eq!(read(archived_bin(&root).join("my-tools/data.ini")), "old");
        assert!(!root.join(STAGE).exists());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_failed_swap_changes_nothing() {
        let (base, root, new) = packages("rollback");
        let steps = plan(&root, &new, &root.join(STAGE).join("old")).unwrap().len();
        for at in [0, steps / 2, steps - 1] {
            let e = swap_failing_at(&root, &new, &root.join(STAGE).join("old"), Some(at)).unwrap_err();
            assert!(e.restored && e.message.contains("Nothing was changed"), "{}", e.message);
            for f in ["Delusion.exe", "series-x.cmd", "bin/larp.exe", "bin/old-only.ps1", "bin/my-tools/data.ini"] {
                assert_eq!(read(root.join(f)), "old", "{f} after a failure at step {at}");
            }
            assert_eq!(read(root.join("bin/dlss/nvngx_dlss.dll")), "downloaded");
            assert_eq!(read(root.join("bin/directstorage/dstoragecore.dll")), "downloaded");
            assert_eq!(read(root.join("bin/streamline/sl.interposer.dll")), "downloaded");
            assert_eq!(read(root.join("options.ini")), "mine");
            assert!(!root.join(OLD_EXE).exists() && !root.join("series-s.cmd").exists());
            assert_eq!(read(new.join("bin/larp.exe")), "new", "the staged package is intact for another try");
        }
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_cut_off_update_is_put_back_at_start() {
        let (base, root, _new) = packages("cutoff");
        let backup = root.join(STAGE).join("old");
        std::fs::create_dir_all(&backup).unwrap();
        std::fs::rename(root.join("bin"), backup.join("bin")).unwrap();
        std::fs::rename(root.join("Delusion.exe"), root.join(OLD_EXE)).unwrap();
        cleanup_at_start(&root);
        assert_eq!(read(root.join("bin/larp.exe")), "old");
        assert_eq!(read(root.join("Delusion.exe")), "old");
        assert!(!root.join(STAGE).exists());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn interrupted_update_restores_the_players_runtime_folders() {
        let (base, root, new) = packages("interrupted-runtime");
        let backup = root.join(STAGE).join("old");
        std::fs::create_dir_all(backup.join("bin-new")).unwrap();
        std::fs::rename(root.join("bin"), backup.join("bin")).unwrap();
        std::fs::rename(new.join("bin"), root.join("bin")).unwrap();
        cleanup_at_start(&root);
        assert_eq!(read(root.join("bin/mfg/winmm.dll")), "downloaded");
        assert_eq!(read(root.join("bin/directstorage/dstoragecore.dll")), "downloaded");
        assert_eq!(read(root.join("bin/streamline/sl.interposer.dll")), "downloaded");
        assert_eq!(read(root.join("bin/SDL3.dll")), "downloaded");
        assert_eq!(read(root.join("bin/larp.exe")), "new");
        assert!(!root.join(STAGE).exists());
        std::fs::remove_dir_all(base).unwrap();
    }

    /// The whole flow against a local fake release: set `DELUSION_FAKE_API`
    /// to its API URL and `DELUSION_FAKE_PACKAGE` to a copy of a package.
    #[test]
    #[ignore]
    fn fake_release_end_to_end() {
        let api = std::env::var("DELUSION_FAKE_API").expect("DELUSION_FAKE_API");
        let root = PathBuf::from(std::env::var("DELUSION_FAKE_PACKAGE").expect("DELUSION_FAKE_PACKAGE"));
        let r = run(&root, &api, &|s| eprintln!("progress: {s}"));
        eprintln!("result: {r:?}");
        let expect = std::env::var("DELUSION_FAKE_EXPECT").unwrap_or_else(|_| "ok".into());
        if expect == "ok" { r.unwrap(); } else { assert!(r.unwrap_err().contains(&expect)); }
    }
}
