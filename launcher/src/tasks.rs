//! Work the launcher hands to other processes, off the window's thread:
//! `larp hardware`, `larp vulkan-check`, `install-set.ps1` and the game
//! itself (`launch.ps1`, the same script `series-x.cmd` runs). Results come
//! back as [`Event`]s.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::recommend::Hardware;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub enum Event {
    Hardware(Result<Hardware, String>),
    Installed(&'static str, Result<(), String>),
    /// The Vulkan check: `for_launch` when Play asked for it.
    Vulkan { for_launch: bool, result: Result<String, String> },
    /// `seconds`: how long the game ran.
    GameEnded { code: i32, log: PathBuf, errors: String, seconds: u64 },
    /// The daily check: the latest release, or why it couldn't be read.
    UpdateCheck(Result<crate::update::Release, String>),
    /// A step of a running update, in plain English.
    UpdateProgress(String),
    /// The update finished: the new version, or why nothing changed.
    UpdateDone(Result<String, String>),
    /// The launch-problem check ([`crate::gpufix::check`]).
    Checked(crate::gpufix::Report),
    /// NVIDIA's shader heap set as administrator.
    NvidiaDone(Result<String, String>),
    /// What an install holds: this one (`here`) or the one picked to copy from, at `root`.
    TransferScanned { here: bool, root: PathBuf, scan: crate::transfer::Scan },
    /// A step of a running copy, in plain English.
    TransferProgress(String),
    /// The copy finished: what it did, or why it stopped.
    TransferDone(Result<String, String>),
    /// Before the game's window: what the launch is doing (the shader step's progress).
    LaunchProgress(String),
    /// The game itself started (its log began).
    GameStarted,
}

fn quiet(program: &Path) -> Command {
    let mut c = Command::new(program);
    c.creation_flags(CREATE_NO_WINDOW);
    c
}

fn powershell(script: &Path) -> Command {
    let mut c = Command::new("powershell.exe");
    c.creation_flags(CREATE_NO_WINDOW).args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]).arg(script);
    c
}

pub fn hardware(larp: &Path, game_dir: &Path) -> Result<Hardware, String> {
    if !larp.is_file() {
        return Err(format!("{} is missing. Extract the whole Delusion download again.", larp.display()));
    }
    let mut c = quiet(larp);
    c.arg("hardware");
    if game_dir.is_dir() {
        c.arg("--path").arg(game_dir);
    }
    let out = c.output().map_err(|e| format!("couldn't run larp.exe: {e}"))?;
    let h = Hardware::parse(&String::from_utf8_lossy(&out.stdout));
    if h.gpu.is_empty() && String::from_utf8_lossy(&out.stderr).contains("unrecognized subcommand") {
        // A larp.exe from before `larp hardware`: not the graphics card's fault.
        return Err("This larp.exe is older than the launcher (it has no hardware check). Extract the whole Delusion download again.".into());
    }
    if h.gpu.is_empty() || h.gpu == "none" {
        return Err("No DirectX 12 graphics card was found. Update your graphics driver.".into());
    }
    Ok(h)
}

pub fn install(bin: &Path, set: &str) -> Result<(), String> {
    let out = powershell(&bin.join("install-set.ps1"))
        .args(["-Name", set])
        .output()
        .map_err(|e| format!("couldn't start PowerShell: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    let last = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_owned();
    Err(if last.contains("Unable to connect") || last.contains("remote name could not be resolved") || last.contains("No such host") {
        "The download failed: check your internet connection, then try again.".into()
    } else if last.is_empty() {
        "The download didn't finish. Try again.".into()
    } else {
        format!("The download didn't finish ({last}). Try again.")
    })
}

/// `larp vulkan-check`: the plain summary line on success, the reason otherwise.
pub fn vulkan(larp: &Path, seconds: f32) -> Result<String, String> {
    let out = quiet(larp)
        .args(["vulkan-check", "--seconds", &seconds.to_string()])
        .output()
        .map_err(|e| format!("couldn't run larp.exe: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(&format!("vulkan.{k} = "))).unwrap_or("").trim().to_owned();
    if out.status.success() && get("ok") == "true" {
        Ok(format!(
            "Vulkan works on your {} (driver {}): its test frames reached the screen.",
            get("device").replace("NVIDIA GeForce ", ""),
            get("driver")
        ))
    } else {
        let why = get("failure");
        Err(if why.is_empty() { "Vulkan couldn't start on this GPU.".into() } else { why })
    }
}

/// Runs the game to its end; the exit code and what `launch.ps1` said on stderr.
/// While a launch runs (until `done`): the shader step's progress from `logs\prepare.log`,
/// then [`Event::GameStarted`] once the game's own log (`play.log`) begins. Both files are
/// truncated when their step starts, so only text written after `since` counts.
pub fn watch_launch(logs: &Path, since: std::time::SystemTime, done: &std::sync::atomic::AtomicBool, post: &dyn Fn(Event)) {
    use std::sync::atomic::Ordering;
    let fresh = |p: &Path| std::fs::metadata(p).ok().filter(|m| m.modified().is_ok_and(|t| t >= since)).map(|m| m.len());
    let mut last = String::new();
    while !done.load(Ordering::Relaxed) {
        if fresh(&logs.join("play.log")).is_some_and(|n| n > 0) {
            post(Event::GameStarted);
            return;
        }
        if fresh(&logs.join("prepare.log")).is_some_and(|n| n > 0)
            && let Ok(text) = std::fs::read(logs.join("prepare.log"))
        {
            let text = String::from_utf8_lossy(&text[text.len().saturating_sub(4096)..]).into_owned();
            if let Some(line) = text.split(['\r', '\n']).map(str::trim).filter(|l| l.starts_with("pipelines [")).last() {
                let now = format!("Preparing shaders: {line}");
                if now != last {
                    post(Event::LaunchProgress(now.clone()));
                    last = now;
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
}

pub fn play(bin: &Path, series_s: bool) -> (i32, String) {
    let mut c = powershell(&bin.join("launch.ps1"));
    if series_s {
        c.arg("-SeriesS");
    }
    match c.output() {
        Ok(out) => (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stderr).into_owned()),
        Err(e) => (-1, format!("couldn't start PowerShell: {e}")),
    }
}

/// What to do next after a failed start: a headline and one concrete step,
/// read from the log's end and the launch script's errors.
#[derive(Debug, PartialEq)]
pub struct Diagnosis {
    pub headline: String,
    pub step: String,
    pub fix: Fix,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Fix {
    ChooseFolder,
    Setup,
    Settings8Gb,
    OpenLog,
    /// The launch-problem check (`crate::gpufix`).
    CheckGpu,
}

pub fn diagnose(code: i32, log_tail: &str, errors: &str, seconds: u64) -> Diagnosis {
    let all = format!("{errors}\n{log_tail}").to_ascii_lowercase();
    let d = |h: &str, s: &str, fix| Diagnosis { headline: h.into(), step: s.into(), fix };
    if all.contains("no game folder") || all.contains("no game at") {
        d("The game folder couldn't be found.", "Choose the game folder again. It may have moved or been renamed.", Fix::ChooseFolder)
    } else if all.contains("runtime files missing") || all.contains("d3d12core.dll") && all.contains("not found") || all.contains("sdl3.dll") {
        d("A required file is missing.", "Run Setup again to install it, then press Play.", Fix::Setup)
    } else if code == 0x887A_0004_u32 as i32
        || code == 0xC000_0409_u32 as i32
        || all.contains("887a0004")
        || all.contains("dxgi_error_unsupported")
        || all.contains("enhanced barriers")
        || all.contains("no d3d12 device")
    {
        // The fixes of `LarpGpuFixer` (DelusionFix 1.0): "0x887A0004 / exit -1073740791".
        d(
            "The game couldn't start on your graphics card.",
            "Check for launch problems: it sets the game to the high-performance GPU, unblocks downloaded files and checks your drivers.",
            Fix::CheckGpu,
        )
    } else if all.contains("device_removed") || all.contains("device removed") || all.contains("device_hung") || all.contains("tdr") {
        d(
            "Your graphics driver stopped responding.",
            "Update your graphics driver. If it happens again, choose a lower preset in Settings.",
            Fix::Settings8Gb,
        )
    } else if all.contains("out of memory") || all.contains("e_outofmemory") || all.contains("commit limit") || all.contains("paging file") {
        d(
            "Windows ran out of memory.",
            "Close other apps and let Windows manage the page file size, then press Play again.",
            Fix::OpenLog,
        )
    } else {
        d(
            &if seconds < 90 {
                format!("The game stopped while starting (code {}).", code_text(code))
            } else {
                format!("The game closed unexpectedly (code {}).", code_text(code))
            },
            "Open the log to see the last thing it did, and attach it to a Delusion issue on GitHub if it keeps happening.",
            Fix::OpenLog,
        )
    }
}

/// An exit code as players can search for it: Windows' crash codes in hex.
pub fn code_text(code: i32) -> String {
    if code < 0 { format!("0x{:08X}", code as u32) } else { code.to_string() }
}

/// The last `max` bytes of the log.
pub fn log_tail(log: &Path, max: usize) -> String {
    let Ok(bytes) = std::fs::read(log) else { return String::new() };
    let from = bytes.len().saturating_sub(max);
    String::from_utf8_lossy(&bytes[from..]).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnoses_give_one_step() {
        assert_eq!(diagnose(1, "", "no game folder in C:\\x\\options.ini: run configure.cmd first", 5).fix, Fix::ChooseFolder);
        assert_eq!(diagnose(1, "WARNING: Runtime files missing: D3D12Core.dll", "", 5).fix, Fix::Setup);
        assert_eq!(diagnose(-1, "host: DXGI_ERROR_DEVICE_REMOVED", "", 5).fix, Fix::Settings8Gb);
        let other = diagnose(-1073741819, "something else", "", 5);
        assert!(diagnose(1, "", "", 600).headline.contains("closed unexpectedly"));
        assert_eq!(other.fix, Fix::OpenLog);
        assert_eq!(diagnose(0x887A_0004_u32 as i32, "", "", 5).fix, Fix::CheckGpu);
        assert_eq!(diagnose(-1073740791, "", "", 5).fix, Fix::CheckGpu);
        assert!(other.headline.contains("0xC0000005"), "{}", other.headline);
    }
}
