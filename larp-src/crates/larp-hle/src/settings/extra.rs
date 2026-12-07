//! The new look's rows for what the layer reads at its start from
//! elsewhere than the settings file: the start options kept in the menu's
//! own file (read by `larp run` before the title starts, the environment
//! and the command line going first), the mouse and camera lines of
//! `controls.ini` (read by `crate::modules::gameinput`), NVIDIA's
//! shader heap (read at the start, set by `larp nv-profile` as
//! Administrator), and the GPU-matched MFG Unlocker auto-downloader.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use larp_gpu::vendor::NvidiaSeries;

use super::State;
use super::menu;

/// Where a start option is kept.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Store {
    /// The menu's own file, by its key.
    Menu,
    /// `controls.ini`, by its key.
    Controls,
}

/// A row the layer takes at its next start.
pub(super) struct Start {
    pub(super) key: &'static str,
    pub(super) store: Store,
    /// Its values as kept and the message key of each one's name (or the
    /// name itself when it has no key); the first is the default.
    pub(super) values: &'static [(&'static str, &'static str)],
    /// The variable or option of the command line that goes first.
    pub(super) first: Option<&'static str>,
}

const OFF_ON: &[(&str, &str)] = &[("0", "menu.choice.off"), ("1", "menu.choice.on")];
const ON_OFF: &[(&str, &str)] = &[("1", "menu.choice.on"), ("0", "menu.choice.off")];

/// Every start option, by its key in `LAYOUT` (`+key`).
pub(super) const STARTS: &[Start] = &[
    Start {
        key: "vehicle_auto_center",
        store: Store::Controls,
        values: &[("1", "menu.choice.on"), ("auto", "menu.choice.auto"), ("0", "menu.choice.off")],
        first: Some("LARP_VEHICLE_AUTO_CENTER"),
    },
    Start {
        key: "sensitivity",
        store: Store::Controls,
        values: &[("1", "1"), ("0.25", "0.25"), ("0.5", "0.5"), ("0.75", "0.75"), ("1.25", "1.25"), ("1.5", "1.5"), ("2", "2"), ("3", "3")],
        first: Some("LARP_MOUSE_SENS"),
    },
    Start { key: "invert_y", store: Store::Controls, values: OFF_ON, first: Some("LARP_MOUSE_INVERT_Y") },
    Start { key: "wheel_invert", store: Store::Controls, values: OFF_ON, first: Some("LARP_WHEEL_SCROLL_INVERT") },
    Start {
        key: "prompts",
        store: Store::Menu,
        values: &[("auto", "menu.choice.auto"), ("xbox", "Xbox"), ("playstation", "PlayStation"), ("keys", "look.prompts.keys")],
        first: Some("LARP_PROMPTS"),
    },
    Start { key: "ds_triggers", store: Store::Menu, values: OFF_ON, first: Some("LARP_DS_TRIGGERS") },
    Start { key: "mfg_unlocker", store: Store::Menu, values: OFF_ON, first: Some("LARP_MFG_UNLOCKER") },
    Start { key: "gpu_mfg_unlock", store: Store::Menu, values: OFF_ON, first: Some("LARP_GPU_MFG_UNLOCK") },
    Start { key: "perf_overlay", store: Store::Menu, values: OFF_ON, first: Some("LARP_PERF_OVERLAY") },
    Start { key: "advisor", store: Store::Menu, values: ON_OFF, first: Some("LARP_NO_ADVISOR") },
    Start {
        key: "display_mode",
        store: Store::Menu,
        values: &[("windowed", "look.display.windowed"), ("borderless", "look.display.borderless")],
        first: Some("LARP_DISPLAY_MODE"),
    },
    Start { key: "stretch", store: Store::Menu, values: OFF_ON, first: Some("LARP_STRETCH") },
    Start {
        key: "stream_budget",
        store: Store::Menu,
        values: &[("", "menu.value.default"), ("2000", "2000 MB"), ("3000", "3000 MB"), ("4000", "4000 MB"), ("5000", "5000 MB"), ("6000", "6000 MB")],
        first: Some("--stream-budget"),
    },
    Start {
        key: "card_budget",
        store: Store::Menu,
        values: &[("", "menu.value.default"), ("4096", "4096 MB"), ("6144", "6144 MB"), ("8192", "8192 MB"), ("10240", "10240 MB"), ("12288", "12288 MB")],
        first: Some("--card-budget"),
    },
];

pub(super) fn start(key: &str) -> Option<usize> {
    STARTS.iter().position(|s| s.key == key)
}

/// A value's name as shown.
pub(super) fn name(text: &'static str) -> &'static str {
    larp_core::i18n::lookup(text).unwrap_or(text)
}

/// The `controls.ini` the layer reads: the first of its places that is
/// there (as `crate::modules::gameinput` looks), else one beside larp.exe.
fn controls_path() -> PathBuf {
    let mut places = Vec::new();
    if let Ok(p) = std::env::var("LARP_CONTROLS_INI")
        && !p.trim().is_empty()
    {
        places.push(PathBuf::from(p.trim()));
    }
    let exe = std::env::current_exe().ok();
    if let Some(root) = exe.as_deref().and_then(|e| e.parent()).and_then(|p| p.parent()) {
        places.push(root.join("controls.ini"));
        places.push(root.join("data").join("7952987A").join("controls.ini"));
    }
    let beside = exe.as_deref().and_then(|e| e.parent()).map(|b| b.join("controls.ini"));
    places.extend(beside.clone());
    if let Ok(cwd) = std::env::current_dir() {
        places.push(cwd.join("controls.ini"));
    }
    places.into_iter().find(|p| p.is_file()).or(beside).unwrap_or_else(|| PathBuf::from("controls.ini"))
}

fn controls_value(key: &str) -> Option<String> {
    let text = std::fs::read_to_string(controls_path()).ok()?;
    text.lines().find_map(|l| {
        let t = l.split([';', '#']).next()?.trim();
        let (k, v) = t.split_once('=')?;
        k.trim().eq_ignore_ascii_case(key).then(|| v.trim().to_owned())
    })
}

/// `key = to` in `controls.ini`, its other lines kept.
fn set_controls_value(key: &str, to: &str) -> std::io::Result<()> {
    let path = controls_path();
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut found = false;
    let mut out: Vec<String> = text
        .lines()
        .map(|l| {
            let k = l.split([';', '#']).next().unwrap_or("").split_once('=').map(|(k, _)| k.trim().to_owned());
            if k.is_some_and(|k| k.eq_ignore_ascii_case(key)) {
                found = true;
                format!("{key} = {to}")
            } else {
                l.to_owned()
            }
        })
        .collect();
    if !found {
        out.push(format!("{key} = {to}"));
    }
    std::fs::write(path, out.join("\r\n") + "\r\n")
}

/// The index of a start option's value as kept (0, the default, when not kept).
pub(super) fn current(s: &State, i: usize) -> usize {
    let o = &STARTS[i];
    let kept = match o.store {
        Store::Menu => menu::value(s, o.key),
        Store::Controls => controls_value(o.key),
    };
    kept.and_then(|k| o.values.iter().position(|(v, _)| *v == k)).unwrap_or(0)
}

/// Whether what goes first (the environment, the command line) fixes the option.
pub(super) fn fixed(i: usize) -> bool {
    match STARTS[i].first {
        Some(first) if first.starts_with("--") => std::env::args().any(|a| a == first || a.starts_with(&format!("{first}="))),
        Some(var) => std::env::var_os(var).is_some_and(|v| !v.is_empty()) && !SET_BY_MENU.lock().unwrap_or_else(|e| e.into_inner()).contains(&var),
        None => false,
    }
}

/// The variables `larp run` set from the menu's file (not fixed by the user).
static SET_BY_MENU: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// Notes that `var` was set from the menu's file at the start.
pub fn set_by_menu(var: &'static str) {
    SET_BY_MENU.lock().unwrap_or_else(|e| e.into_inner()).push(var);
}

/// A start option set to its value `to` and kept.
pub(super) fn set(s: &mut State, i: usize, to: usize) {
    let o = &STARTS[i];
    let value = o.values[to].0;
    match o.store {
        Store::Menu => menu::set_value(s, o.key, (to != 0 && !value.is_empty()).then_some(value)),
        Store::Controls => {
            if let Err(e) = set_controls_value(o.key, value) {
                println!("settings       menu: controls.ini not written ({e})");
            }
        }
    }
    if o.key == "display_mode" {
        // Also at once, as Alt+Enter does.
        let now = larp_gpu::set_borderless(value == "borderless");
        println!("settings       menu: display_mode -> {}{}", name(o.values[to].1), if now { "" } else { " at the next start" });
        return;
    }
    if o.key == "gpu_mfg_unlock" {
        if value == "1" {
            // Auto-select Skodar (Streamline) so MFG-Unlocker / dlssg_for_sm86 takes effect on restart.
            if let Some(fg_idx) = s.opts.iter().position(|opt| opt.def.key == "frame_generator")
                && s.opts[fg_idx].env.is_none()
                && let Some(skodar_idx) = s.opts[fg_idx].def.choices.iter().position(|c| c.text == "skodar")
                && s.opts[fg_idx].wanted != Some(skodar_idx)
            {
                menu::change(s, fg_idx, Some(skodar_idx));
            }
            trigger_mfg_download();
        } else {
            set_mfg_state(MfgDownloadState::Idle);
        }
    }
    println!("settings       menu: {} at the next start -> {}", o.key, name(o.values[to].1));
}

// --------------------------------------------------- MFG unlocker download

/// Live status of the automatic GPU-matched MFG unlocker download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MfgDownloadState {
    Idle,
    Downloading { series: &'static str, package: &'static str },
    Ready { series: &'static str, package: &'static str, already: bool },
    Unsupported { gpu: String },
    Failed { message: String },
}

static MFG_STATE: Mutex<MfgDownloadState> = Mutex::new(MfgDownloadState::Idle);
static MFG_DIRTY: AtomicBool = AtomicBool::new(false);
static MFG_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

fn set_mfg_state(state: MfgDownloadState) {
    *MFG_STATE.lock().unwrap_or_else(|e| e.into_inner()) = state;
    MFG_DIRTY.store(true, Ordering::Release);
}

pub(super) fn mfg_state() -> MfgDownloadState {
    MFG_STATE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Returns true once when the background MFG download changes state so the
/// open settings menu redraws itself automatically.
pub(super) fn take_mfg_dirty() -> bool {
    MFG_DIRTY.swap(false, Ordering::AcqRel)
}

fn bin_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Returns the installed unlocker DLL path for `series`, if present on disk.
pub(super) fn mfg_installed_for(series: NvidiaSeries) -> Option<PathBuf> {
    let dll = series.unlocker_dll()?;
    let bin = bin_dir();
    let series_path = bin.join("mfg").join(series.tag()).join(dll);
    if series_path.is_file() {
        return Some(series_path);
    }
    if let Some(root) = bin.parent() {
        let root_series = root.join("mfg").join(series.tag()).join(dll);
        if root_series.is_file() {
            return Some(root_series);
        }
    }
    None
}

fn write_active_marker(bin: &std::path::Path, series: NvidiaSeries) {
    let (Some(dll), Some(pkg)) = (series.unlocker_dll(), series.package_name()) else {
        return;
    };
    let mfg_dir = bin.join("mfg");
    let _ = std::fs::create_dir_all(&mfg_dir);
    let _ = std::fs::write(mfg_dir.join("active.txt"), format!("{}|{}|{}\n", series.tag(), dll, pkg));
}

/// Auto-detects the active GPU generation and downloads the matching
/// high-multiplier frame generation unlocker in a background thread.
fn trigger_mfg_download() {
    let series = larp_gpu::vendor::nvidia_series();
    let card = larp_gpu::vendor::card_name().unwrap_or("Unknown GPU").to_owned();

    let Some(series) = series.filter(|s| s.supports_mfg_unlocker()) else {
        tracing::warn!(gpu = %card, "mfg_unlocker: unsupported GPU for RTX 20/30/40/50 unlocker");
        set_mfg_state(MfgDownloadState::Unsupported { gpu: card });
        return;
    };

    let package = series.package_name().unwrap_or("MFG Unlocker");
    let bin = bin_dir();
    if let Some(existing) = mfg_installed_for(series) {
        write_active_marker(&bin, series);
        tracing::info!(series = series.display_name(), path = %existing.display(), "mfg_unlocker: already installed");
        set_mfg_state(MfgDownloadState::Ready { series: series.display_name(), package, already: true });
        return;
    }

    if MFG_IN_FLIGHT.swap(true, Ordering::AcqRel) {
        return;
    }

    set_mfg_state(MfgDownloadState::Downloading { series: series.display_name(), package });
    println!("settings       menu: mfg_unlocker downloading {} for {} ({card})...", package, series.display_name());

    let spawn_res = std::thread::Builder::new().name("larp-mfg-download".to_owned()).spawn(move || {
        let outcome = run_mfg_download(&bin, series);
        MFG_IN_FLIGHT.store(false, Ordering::Release);
        match outcome {
            Ok(()) => {
                tracing::info!(series = series.display_name(), package, "mfg_unlocker: download complete");
                println!("settings       menu: mfg_unlocker ready ({package} for {})", series.display_name());
                set_mfg_state(MfgDownloadState::Ready { series: series.display_name(), package, already: false });
            }
            Err(message) => {
                tracing::warn!(series = series.display_name(), package, error = %message, "mfg_unlocker: download failed");
                eprintln!("settings       menu: mfg_unlocker download failed: {message}");
                set_mfg_state(MfgDownloadState::Failed { message });
            }
        }
    });

    if let Err(e) = spawn_res {
        MFG_IN_FLIGHT.store(false, Ordering::Release);
        set_mfg_state(MfgDownloadState::Failed { message: format!("failed to start download thread: {e}") });
    }
}

#[cfg(windows)]
fn run_mfg_download(bin: &std::path::Path, series: NvidiaSeries) -> Result<(), String> {
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let script = bin.join("mfg_unlocker.ps1");
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass"]);

    if script.is_file() {
        cmd.arg("-File")
            .arg(&script)
            .args(["-Series", series.tag(), "-BinDir"])
            .arg(bin)
            .arg("-Quiet");
    } else {
        // Standalone fallback when larp.exe is launched without bin\mfg_unlocker.ps1.
        let inline = build_inline_download_ps(bin, series)?;
        cmd.args(["-Command", &inline]);
    }

    let output = cmd.output().map_err(|e| format!("failed to launch powershell.exe: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        let detail = if !stderr.is_empty() {
            stderr
        } else if !stdout.is_empty() {
            stdout
        } else {
            format!("exit code {:?}", output.status.code())
        };
        let short = detail.lines().next().unwrap_or(&detail).chars().take(140).collect();
        Err(short)
    }
}

#[cfg(not(windows))]
fn run_mfg_download(_bin: &std::path::Path, _series: NvidiaSeries) -> Result<(), String> {
    Err("automatic download is only supported on Windows".to_owned())
}

#[cfg(windows)]
fn build_inline_download_ps(bin: &std::path::Path, series: NvidiaSeries) -> Result<String, String> {
    let (url, sha256, dll, pkg, single_dll) = match series {
        NvidiaSeries::Rtx40 | NvidiaSeries::Rtx50 => (
            "https://github.com/dashdogy/MFG-Unlocker/releases/download/v1.7.3/MFGUnlocker-v1.7.3.zip",
            "004a22747fd00aa0ea906b5d9a6f2f7ef35578631b7f3849da73cba811cd1222",
            "winmm.dll",
            "MFG-Unlocker v1.7.3",
            true,
        ),
        NvidiaSeries::Rtx30 | NvidiaSeries::Rtx20 => (
            "https://github.com/sdli1995/dlssg_for_sm86/releases/download/0.4.3-bugfix2/dlssg-release-0.4.3-bugfix2-x64.zip",
            "032735c063d372d52961ca4583d449fa2f800be74d5d6373da3ee9b574bc0860",
            "version.dll",
            "dlssg_for_sm86 v0.4.3-bugfix2",
            false,
        ),
        NvidiaSeries::Other => return Err("unsupported GPU series".to_owned()),
    };
    let bin_escaped = bin.to_string_lossy().replace('\'', "''");
    let tag = series.tag();
    let extract_body = if single_dll {
        r#"
        $entry = $zip.Entries | Where-Object { $_.Name -ieq 'MFGUnlocker.dll' } | Select-Object -First 1
        if (-not $entry) { throw 'MFGUnlocker.dll missing in archive' }
        [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $targetDll, $true)
        "#
    } else {
        r#"
        $files = @($zip.Entries | Where-Object { -not [string]::IsNullOrEmpty($_.Name) })
        foreach ($e in $files) {
            $rel = ($e.FullName -replace '\\','/')
            $dst = Join-Path $targetDir ($rel -replace '/','\')
            $p = Split-Path -Parent $dst
            if ($p) { New-Item -ItemType Directory -Force $p | Out-Null }
            [IO.Compression.ZipFileExtensions]::ExtractToFile($e, $dst, $true)
        }
        "#
    };
    Ok(format!(
        r#"$ErrorActionPreference='Stop';
[Net.ServicePointManager]::SecurityProtocol=[Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12;
$ProgressPreference='SilentlyContinue';
Add-Type -AssemblyName System.IO.Compression.FileSystem;
$mfgRoot=Join-Path '{bin_escaped}' 'mfg';
$targetDir=Join-Path $mfgRoot '{tag}';
$targetDll=Join-Path $targetDir '{dll}';
New-Item -ItemType Directory -Force $targetDir | Out-Null;
$part=Join-Path $mfgRoot ('mfg-'+[guid]::NewGuid().ToString('N')+'.part');
$zip=$null;
try {{
  Invoke-WebRequest -Uri '{url}' -OutFile $part -UseBasicParsing;
  $sha=[Security.Cryptography.SHA256]::Create();
  try {{ $st=[IO.File]::OpenRead($part); try {{ $h=[BitConverter]::ToString($sha.ComputeHash($st)).Replace('-','').ToLowerInvariant() }} finally {{ $st.Dispose() }} }} finally {{ $sha.Dispose() }};
  if ($h -ne '{sha256}') {{ throw ('SHA-256 mismatch: '+$h) }};
  $zip=[IO.Compression.ZipFile]::OpenRead($part);
  {extract_body}
}} finally {{
  if ($zip) {{ $zip.Dispose() }};
  Remove-Item -LiteralPath $part -ErrorAction SilentlyContinue;
}};
Set-Content -LiteralPath (Join-Path $mfgRoot 'active.txt') -Value '{tag}|{dll}|{pkg}' -Encoding UTF8;"#
    ))
}

// ---------------------------------------------------------------- restart

/// Starts larp again with the same command line and ends this run. The
/// variables `larp run` set from the menu's file are left out, so the new
/// run reads that file again. False if the new run could not be started.
pub(super) fn restart() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let mut cmd = std::process::Command::new(exe);
    cmd.args(std::env::args_os().skip(1));
    for var in SET_BY_MENU.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        cmd.env_remove(var);
    }
    match cmd.spawn() {
        Ok(_) => {
            println!("settings       menu: restarting");
            std::process::exit(0);
        }
        Err(e) => {
            println!("settings       menu: restart not started ({e})");
            false
        }
    }
}

// ------------------------------------------------------------ shader heap

/// NVIDIA's shader heap for larp.exe as read at the start: none if it
/// could not be read (no NVIDIA driver), else the profile's size in MiB
/// (none: the driver's default, 512).
static HEAP: Mutex<Option<Option<u32>>> = Mutex::new(None);

/// The shader heap as `larp run` read it at the start.
pub fn shader_heap_is(read: Option<Option<u32>>) {
    *HEAP.lock().unwrap_or_else(|e| e.into_inner()) = read;
}

pub(super) fn heap() -> Option<Option<u32>> {
    *HEAP.lock().unwrap_or_else(|e| e.into_inner())
}

/// The sizes `larp nv-profile` sets.
pub(super) const HEAPS: [u32; 2] = [1024, 2048];

/// The heap's size asked of `larp nv-profile` in this run, if any.
static ASKED: Mutex<Option<u32>> = Mutex::new(None);

pub(super) fn asked() -> Option<u32> {
    *ASKED.lock().unwrap_or_else(|e| e.into_inner())
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn ShellExecuteW(
        hwnd: *mut std::ffi::c_void,
        verb: *const u16,
        file: *const u16,
        params: *const u16,
        dir: *const u16,
        show: i32,
    ) -> isize;
}

/// Runs `larp nv-profile --mb <mb>` as Administrator (Windows asks first)
/// for larp.exe and the title's executable. True if it was started.
pub(super) fn set_heap(mb: u32) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let mut params = format!("nv-profile --mb {mb}");
    // `larp run <title exe> ...`: the title's executable by its name.
    if let Some(title) = std::env::args().nth(2).as_deref().and_then(|a| std::path::Path::new(a).file_name().map(|n| n.to_string_lossy().into_owned()))
        && title.to_ascii_lowercase().ends_with(".exe")
    {
        params.push_str(&format!(" --exe \"{title}\""));
    }
    let wide = |t: &str| t.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (verb, file, params) = (wide("runas"), wide(&exe.to_string_lossy()), wide(&params));
    // SAFETY: zero-ended strings that live through the call; no window.
    let r = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), params.as_ptr(), std::ptr::null(), 0) };
    let started = r > 32;
    if started {
        *ASKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(mb);
    }
    println!("settings       menu: shader heap {mb} MiB {}", if started { "asked as Administrator" } else { "not asked (refused)" });
    started
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_start_option_has_a_default_first_and_distinct_values() {
        for o in STARTS {
            let mut seen: Vec<&str> = Vec::new();
            for (v, _) in o.values {
                assert!(!seen.contains(v), "{}: {v} twice", o.key);
                seen.push(v);
            }
        }
    }
}
