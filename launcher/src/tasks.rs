//! Work the launcher hands to other processes, off the window's thread:
//! `larp hardware`, `larp vulkan-check`, `install-set.ps1` and the game
//! itself (`launch.ps1`, the same script `series-x.cmd` runs). Results come
//! back as [`Event`]s.

use std::io::{Read, Seek, SeekFrom};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::recommend::Hardware;
use crate::launch_control::LaunchControl;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const LAUNCH_CANCELLED: i32 = 1223;
pub const LAUNCH_BUSY: i32 = 1618;

pub enum Event {
    Hardware(Result<Hardware, String>),
    Installed(&'static str, Result<(), String>),
    ModImported(Result<String, String>),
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
    LaunchProgress(LaunchStage),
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
    // A module path inherited from PowerShell 7 makes Windows PowerShell load 7's modules (its
    // Security module then fails to load); without the variable it uses its own.
    c.env_remove("PSModulePath");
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PipelineProgress {
    pub completed: u64,
    pub total: u64,
    pub seconds_left: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchStage {
    Preparing(Option<PipelineProgress>),
    Starting,
    Cancelling,
    Playing,
}

fn pipeline_progress(text: &str) -> Option<PipelineProgress> {
    text.rsplit(['\r', '\n']).find_map(|line| {
        if let Some(rest) = line.trim_start().strip_prefix("precompile: ") {
            let (numbers, tail) = rest.split_once(" compiled,")?;
            let (done,total) = numbers.split_once('/')?;
            let (completed,total) = (done.parse::<u64>().ok()?,total.parse::<u64>().ok()?);
            if total == 0 || completed > total {return None;}
            let rate=tail.rsplit(',').next()?.trim().strip_suffix("/s")?.parse::<f64>().ok()?;
            let seconds_left = (completed>0 && completed<total && rate.is_finite() && rate>0.0)
                .then(|| ((total-completed) as f64/rate).ceil() as u64);
            return Some(PipelineProgress{completed,total,seconds_left});
        }
        let (_, counters) = line.trim_start().strip_prefix("pipelines [")?.split_once(']')?;
        let (numbers, rest) = counters.trim_start().split_once(char::is_whitespace)?;
        let (completed, total) = numbers.split_once('/')?;
        let (completed, total) = (completed.parse::<u64>().ok()?, total.parse::<u64>().ok()?);
        if total == 0 || completed > total {
            return None;
        }
        // The compiler prints a zero estimate before the first pipeline
        // finishes. Later estimates are rounded down to whole seconds.
        let seconds_left = (completed > 0 && completed < total)
            .then(|| reported_time_left(rest))
            .flatten();
        Some(PipelineProgress { completed, total, seconds_left })
    })
}

fn reported_time_left(rest: &str) -> Option<u64> {
    let mut fields = rest.split_whitespace();
    fields.next()?.strip_suffix("/s")?.parse::<u64>().ok()?;
    let mut time = fields.next()?.split(':');
    let hours: u64 = time.next()?.parse().ok()?;
    let minutes: u64 = time.next()?.parse().ok()?;
    let seconds: u64 = time.next()?.parse().ok()?;
    if time.next().is_some() || minutes >= 60 || seconds >= 60 || fields.next()? != "left" {
        return None;
    }
    hours.checked_mul(3600)?.checked_add(minutes * 60 + seconds).map(|total| total.max(1))
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct LogStamp {
    modified: std::time::SystemTime,
    bytes: u64,
}

fn log_stamp(path: &Path) -> Option<LogStamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some(LogStamp { modified: meta.modified().ok()?, bytes: meta.len() })
}

pub struct LaunchLogs {
    stdout: PathBuf,
    progress: PathBuf,
    game: PathBuf,
    stdout_before: Option<LogStamp>,
    progress_before: Option<LogStamp>,
    game_before: Option<LogStamp>,
}

impl LaunchLogs {
    /// Take the snapshot before the worker that launches PowerShell starts.
    /// Even on an immediate restart, previous progress must not count.
    pub fn new(preparation: &Path, logs: &Path) -> Self {
        let stdout = preparation.join("prepare.log");
        let progress = preparation.join("prepare.log.err");
        let game = logs.join("play.log");
        let stdout_before = log_stamp(&stdout);
        let progress_before = log_stamp(&progress);
        let game_before = log_stamp(&game);
        Self { stdout, progress, game, stdout_before, progress_before, game_before }
    }

    fn poll(&self) -> Option<LaunchStage> {
        let new = |file: &Path, before| log_stamp(file).filter(|stamp| Some(*stamp) != before);
        if new(&self.game, self.game_before).is_some_and(|stamp| stamp.bytes > 0) {
            return Some(LaunchStage::Playing);
        }
        // 0.6 writes counters to stdout, the legacy runtime to stderr.
        // Never prefer stale text from a prior launch over current progress.
        let stderr = new(&self.progress,self.progress_before);
        let stdout = new(&self.stdout,self.stdout_before);
        for (path,stamp) in [(&self.stdout,stdout),(&self.progress,stderr)] {
            let Some(stamp)=stamp else {continue};
            let read=(||{
                let mut file=std::fs::File::open(path).ok()?;
                file.seek(SeekFrom::Start(stamp.bytes.saturating_sub(8192))).ok()?;
                let mut bytes=Vec::new();
                file.take(8192).read_to_end(&mut bytes).ok()?;
                pipeline_progress(&String::from_utf8_lossy(&bytes))
            })();
            if read.is_some(){return Some(LaunchStage::Preparing(read));}
        }
        if stderr.is_some(){return Some(LaunchStage::Preparing(None));}
        if stdout.is_some_and(|s|s.bytes>0){return Some(LaunchStage::Starting);}
        None
    }
}

pub fn watch_launch(logs: LaunchLogs, control: &LaunchControl, done: &std::sync::atomic::AtomicBool, post: &dyn Fn(Event)) {
    use std::sync::atomic::Ordering;
    let mut last = None;
    while !done.load(Ordering::Relaxed) {
        if let Some(stage) = logs.poll() {
            if stage == LaunchStage::Playing {
                if control.started() {
                    post(Event::GameStarted);
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(300));
                continue;
            }
            // A burst of diagnostic logging can briefly push the latest
            // progress line outside the tail. Keep the last usable count.
            if matches!((last, stage), (Some(LaunchStage::Preparing(Some(_))), LaunchStage::Preparing(None))) {
                std::thread::sleep(std::time::Duration::from_millis(300));
                continue;
            }
            if Some(stage) != last {
                post(Event::LaunchProgress(stage));
                last = Some(stage);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}

/// Runs the game to its end; the exit code and what `launch.ps1` said on stderr.
pub fn play(bin: &Path, series_s: bool, control: &LaunchControl) -> (i32, String) {
    if control.cancelled() {
        return (LAUNCH_CANCELLED, String::new());
    }
    let mut c = powershell(&bin.join("launch.ps1"));
    c.env("LARP_LAUNCH_CONTROL", control.path());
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
    fn reads_the_latest_complete_progress_record() {
        let text = "pipelines [..] 12/70  5/s  0:00:10 left\rINFO translating\rpipelines [##.] 33/70  5/s  0:00:07 left\rpipelines [#] 4";
        assert_eq!(pipeline_progress(text), Some(PipelineProgress { completed: 33, total: 70, seconds_left: Some(7) }));
        assert_eq!(pipeline_progress("pipelines [#] 45/40  bad"), None);
        assert_eq!(pipeline_progress("pipelines [#] 0/0  no work"), None);
        assert_eq!(pipeline_progress("pipelines [#] 40/40  done"), Some(PipelineProgress { completed: 40, total: 40, seconds_left: None }));
    }

    #[test]
    fn time_left_uses_the_live_report_and_ignores_a_placeholder_or_malformed_estimate() {
        let parse = |line| pipeline_progress(line).unwrap().seconds_left;
        assert_eq!(parse("pipelines [.] 0/40  0/s  0:00:00 left"), None);
        assert_eq!(parse("pipelines [.] 1/40  0/s  1:23:45 left"), Some(5025));
        assert_eq!(parse("pipelines [.] 39/40  15/s  0:00:00 left"), Some(1));
        assert_eq!(parse("pipelines [.] 40/40  15/s  0:00:00 left"), None);
        assert_eq!(parse("pipelines [.] 1/40  1/s  0:99:00 left"), None);
    }

    #[test]
    fn launch_watch_uses_live_stderr_and_ignores_previous_runs() {
        let log = std::env::temp_dir().join(format!("delusion-launch-progress-{}", std::process::id()));
        std::fs::create_dir_all(&log).unwrap();
        let play = log.join("play.log");
        let stdout = log.join("prepare.log");
        let stderr = log.join("prepare.log.err");
        std::fs::write(&play, b"an earlier game log").unwrap();
        std::fs::write(&stdout, b"earlier preparation").unwrap();
        std::fs::write(&stderr, b"pipelines [#] 40/40  done").unwrap();
        let watch = LaunchLogs::new(&log, &log);
        assert_eq!(watch.poll(), None);
        std::fs::write(&stderr, b"pipelines [#.] 20/70  5/s  0:00:10 left").unwrap();
        assert_eq!(watch.poll(), Some(LaunchStage::Preparing(Some(PipelineProgress { completed: 20, total: 70, seconds_left: Some(10) }))));
        std::fs::write(&stdout, b"precompile: 25/70 compiled, 23 made, 0 faulty, 4.0/s").unwrap();
        assert_eq!(watch.poll(), Some(LaunchStage::Preparing(Some(PipelineProgress {completed:25,total:70,seconds_left:Some(12)}))));
        std::fs::write(&stdout, b"precompile: 70 pipelines prepared").unwrap();
        std::fs::remove_file(&stderr).unwrap();
        assert_eq!(watch.poll(), Some(LaunchStage::Starting));
        std::fs::write(&play, b"new game").unwrap();
        assert_eq!(watch.poll(), Some(LaunchStage::Playing));
        std::fs::remove_dir_all(log).unwrap();
    }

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
