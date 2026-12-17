//! The Delusion package on disk: the game folder check, the prerequisites,
//! and the three files the launcher reads and writes:
//! - `options.ini` (the package's: game folder, output size, frame cap; the
//!   same file `series-x.cmd` reads, so both ways of starting agree),
//! - the game's `settings.ini` under `data\<title>\` (upscaler, its mode,
//!   texture detail; the file the in-game F10 menu edits, so those stay
//!   changeable in game),
//! - `launcher.ini` (the launcher's own: setup done, renderer, console,
//!   whether each setting follows the recommendation).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::recommend::{Choice, MODES, OUTPUTS, TEXTURES, Upscaler};

pub struct Package {
    pub root: PathBuf,
}

/// What a chosen folder turned out to be.
#[derive(Debug, Clone, PartialEq)]
pub enum Folder {
    Ok,
    /// Not chosen yet.
    Empty,
    Missing,
    /// The Delusion package (or its `bin`) instead of the game.
    IsPackage,
    /// The game's folder is one level down.
    GameInside(PathBuf),
    /// No `game_scarlett_master.exe`.
    NoGame,
    /// The program is there but parts of the game are not.
    Incomplete(Vec<&'static str>),
}

pub const GAME_EXE: &str = "game_scarlett_master.exe";
const GAME_PARTS: [&str; 4] = ["MicrosoftGame.Config", "common.rpf", "levels.rpf", "data.rpf"];

pub fn check_folder(dir: &Path) -> Folder {
    if dir.as_os_str().is_empty() {
        return Folder::Empty;
    }
    if !dir.is_dir() {
        return Folder::Missing;
    }
    if dir.join("bin").join("larp.exe").is_file() || dir.join("larp.exe").is_file() {
        return Folder::IsPackage;
    }
    if !dir.join(GAME_EXE).is_file() {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                if e.path().join(GAME_EXE).is_file() {
                    return Folder::GameInside(e.path());
                }
            }
        }
        return Folder::NoGame;
    }
    let missing: Vec<_> = GAME_PARTS.iter().copied().filter(|p| !dir.join(p).exists()).collect();
    if missing.is_empty() { Folder::Ok } else { Folder::Incomplete(missing) }
}

/// The plain-English line for a folder check, and how to fix it.
pub fn folder_message(f: &Folder) -> String {
    match f {
        Folder::Ok => "Game found. You're ready for the next step.".into(),
        Folder::Empty => "Choose the folder you copied the game into.".into(),
        Folder::Missing => "That folder no longer exists. Choose the folder where the game is now.".into(),
        Folder::IsPackage => {
            "That's the Delusion folder, not the game. Choose the game's own folder: the one with game_scarlett_master.exe.".into()
        }
        Folder::GameInside(p) => format!(
            "The game is one folder further in. Choose “{}” instead.",
            p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        ),
        Folder::NoGame => "This folder doesn't have game_scarlett_master.exe. Open the folder you copied the game into and choose that one.".into(),
        Folder::Incomplete(m) => format!(
            "The game is here but {} is missing, so the copy is incomplete. Copy the whole game again, then choose its folder.",
            m.join(", ")
        ),
    }
}

/// A prerequisite the setup screen checks.
pub struct Prereq {
    /// The set's name for `install-set.ps1` and its folder in `bin`.
    pub set: &'static str,
    pub label: &'static str,
    pub why: &'static str,
    pub size: &'static str,
    pub files: &'static [&'static str],
    pub required: bool,
}

/// Player-facing options that take effect on the next launch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LaunchSetting {
    HybridUm,
    Vram,
    CpuMode,
    MemoryMode,
    GpuReuse,
    PresentQueue,
    RayReconstruction,
    FrameWarp,
    FrameGeneration,
    AliasSharing,
    WarmIndex,
    Prepare,
    PipelineBanner,
    TextureCache,
    TextureHeaps,
    CardGuard,
    FrameLog,
    PhasePromotion,
    RtPhaseBoost,
    TimelineFrame,
}

pub struct LaunchSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub choices: &'static [(&'static str, &'static str)],
}

impl LaunchSetting {
    pub const ALL: [Self; 20] = [
        Self::CpuMode, Self::MemoryMode, Self::GpuReuse, Self::PresentQueue,
        Self::HybridUm, Self::Vram,
        Self::RayReconstruction,
        Self::FrameWarp,
        Self::FrameGeneration,
        Self::AliasSharing,
        Self::WarmIndex,
        Self::Prepare,
        Self::PipelineBanner,
        Self::TextureCache,
        Self::TextureHeaps,
        Self::CardGuard,
        Self::FrameLog,
        Self::PhasePromotion,
        Self::RtPhaseBoost,
        Self::TimelineFrame,
    ];

    pub fn spec(self) -> LaunchSpec {
        match self {
            Self::CpuMode => LaunchSpec { key: "cpu_policy", label: "CPU experiment",
                help: "Default uses stock worker counts, pipeline order and the standard RT cache. Change only one feature per comparison. Restart to apply.",
                choices: &[("control","Default"),("workers","Worker limits"),("schedule","Pipeline priority"),("rtcache","RT cache sharding")] },
            Self::Vram => LaunchSpec { key: "adaptive_vram", label: "Adaptive VRAM",
                help: "Experimental on GPUs below 10 GiB. Reuse allocation gaps and release idle heaps after a quiet period. Does not lower texture detail.",
                choices: &[("off","Off"),("on","On")] },
            Self::MemoryMode => LaunchSpec { key: "low_memory", label: "System memory",
                help: "Low RAM limits upload pools and warms essential pipelines first. It preserves your resolution and texture detail.",
                choices: &[("off","Auto"),("on","Low RAM")] },
            Self::GpuReuse => LaunchSpec { key: "gpu_reuse", label: "GPU reuse",
                help: "Reuse matching pipeline state and collapse overlapping writes to private buffers. Turn off for a control run.",
                choices: &[("off","Off"),("on","On")] },
            Self::PresentQueue => LaunchSpec { key: "present_queue", label: "Presentation queue",
                help: "Auto uses the engine policy for your video memory and frame generator. Select Off to troubleshoot display issues.",
                choices: &[("auto","Auto"),("on","Dedicated"),("off","Off")] },
            Self::HybridUm => LaunchSpec { key: "hybrid_um", label: "Hybrid UM",
                help: "Experimental. Reuse GPU readback storage and upload changed ranges where verified. Independent of GPU reuse.",
                choices: &[("off", "Off"), ("on", "On")],
            },
            Self::FrameWarp => LaunchSpec { key: "frame_warp", label: "Reflex 2 Frame Warp",
                help: "Experimental RTX camera response. Requires the Frame Warp runtime and an SDR session with frame generation off.",
                choices: &[("off", "Off"), ("on", "On")],
            },
            Self::RayReconstruction => LaunchSpec { key: "ray_reconstruction", label: "Ray Reconstruction",
                help: "Uses DLSS Ray Reconstruction on supported RTX hardware. Needs DLSS and falls back to Super Resolution when guides or the runtime are unavailable.",
                choices: &[("off", "Off"), ("on", "On")],
            },
            Self::FrameGeneration => LaunchSpec { key: "frame_generation_backend", label: "Frame generation",
                help: "Game settings uses the saved F10 choices for DLSS or FSR. Intel XeSS 2× uses the native XeSS frame generator in SDR. Off disables generation for the session.",
                choices: &[("game", "Game settings"), ("off", "Off"), ("xess", "Intel XeSS FG 2×")],
            },
            Self::AliasSharing => LaunchSpec { key: "alias_sharing", label: "Render-target alias sharing",
                help: "Auto uses the card policy. Off fixed the blue shoreline outline at DLSS Quality in testing and can use more VRAM.",
                choices: &[("auto", "Auto"), ("off", "Off"), ("on", "On")],
            },
            Self::WarmIndex => LaunchSpec { key: "warm_pipeline_index", label: "Warm pipeline index",
                help: "Skips eager work for cached graphics pipelines. Verify checks the cached blobs before trusting them.",
                choices: &[("on", "On"), ("verify", "Verify"), ("off", "Off")],
            },
            Self::Prepare => LaunchSpec { key: "prepare", label: "Prepare shaders before launch",
                help: "Auto prepares missing cached pipelines before the game opens. Off leaves preparation to the game.",
                choices: &[("auto", "Auto"), ("off", "Off")],
            },
            Self::PipelineBanner => LaunchSpec { key: "hide_pipeline_banner", label: "Hide compiling banner",
                help: "Hides the pipeline progress banner while compilation continues.",
                choices: &[("off", "Off"), ("on", "On")],
            },
            Self::TextureCache => LaunchSpec { key: "kept_texture_cache_mb", label: "Texture retention cache",
                help: "Limits the kept mip texture cache when VRAM trimming is off. Raising the cache consumes extra VRAM.",
                choices: &[("default", "Auto"), ("0", "Off"), ("128", "128 MiB"), ("256", "256 MiB"), ("384", "384 MiB"), ("512", "512 MiB"), ("768", "768 MiB"), ("1024", "1024 MiB"), ("1536", "1536 MiB"), ("2048", "2048 MiB")],
            },
            Self::TextureHeaps => LaunchSpec { key: "small_texture_heaps", label: "Smaller texture heaps",
                help: "Uses experimental 16 MiB blocks for streamed textures on low-VRAM cards.",
                choices: &[("off", "Off"), ("on", "On")],
            },
            Self::CardGuard => LaunchSpec { key: "card_guard", label: "VRAM pressure guard",
                help: "Temporarily lowers streamed texture detail under sustained VRAM pressure and restores it after recovery.",
                choices: &[("on", "On"), ("off", "Off")],
            },
            Self::PhasePromotion => LaunchSpec { key: "lpt_dynamic_pop", label: "Ready-phase promotion",
                help: "Experimental. Lets ready render phases move forward in the worker queue.",
                choices: &[("off", "Off"), ("on", "On")],
            },
            Self::RtPhaseBoost => LaunchSpec { key: "rt_phase_boost", label: "RT worker priority boost",
                help: "Experimental. Temporarily raises worker priority for the ray tracing build phase.",
                choices: &[("off", "Off"), ("on", "On")],
            },
            Self::TimelineFrame => LaunchSpec { key: "gantt_frame", label: "Worker timeline capture",
                help: "Captures one numbered frame on the next launch and saves a CSV in the logs folder.",
                choices: &[("off", "Off")],
            },
            Self::FrameLog => LaunchSpec { key: "frame_log", label: "Frame-time logging",
                help: "Writes frame times and memory counters to frames.csv, and a hitch summary to play.log.",
                choices: &[("on", "On"), ("off", "Off")],
            },
        }
    }
}

#[derive(Default)]
pub struct LaunchSettings {
    values: BTreeMap<LaunchSetting, String>,
    changed: BTreeMap<LaunchSetting, String>,
}

impl LaunchSettings {
    pub fn load(pkg: &Package) -> Self {
        let path = pkg.options();
        let options = read_ini(&path);
        let values = LaunchSetting::ALL.into_iter().filter_map(|field| {
            let value = launch_option(&options, field.spec().key)?;
            if field == LaunchSetting::TimelineFrame {
                return timeline_frame(&value).map(|value| (field, value));
            }
            if !field.spec().choices.iter().any(|&(key,_)|key==value)
                && !(field==LaunchSetting::TextureCache && value.parse::<u16>().is_ok_and(|n| n<=8192)) {
                return None;
            }
            Some((field, value))
        }).collect();
        Self { values, changed: BTreeMap::new() }
    }

    pub fn value(&self, field: LaunchSetting) -> &str {
        self.changed.get(&field).or_else(|| self.values.get(&field))
            .map_or(field.spec().choices[0].0, String::as_str)
    }

    pub fn label(&self, field: LaunchSetting) -> String {
        let value = self.value(field);
        field.spec().choices.iter().find(|(key, _)| *key == value)
            .map_or_else(|| format!("{value} MiB"), |(_, label)| (*label).to_owned())
    }

    /// Home and Graphics share the same independent Hybrid UM choice.
    pub fn hybrid_um_detail(&self) -> String {
        format!("Hybrid UM   {}", self.label(LaunchSetting::HybridUm))
    }

    pub fn cycle(&mut self, field: LaunchSetting, step: i32) {
        let choices = field.spec().choices;
        let next = self.value(field);
        let next = match choices.iter().position(|(key, _)| *key == next) {
            Some(i) => (i as i32 + step).rem_euclid(choices.len() as i32) as usize,
            None if step < 0 => choices.len() - 1,
            None => 0,
        };
        self.select(field, choices[next].0);
    }

    pub fn select(&mut self, field: LaunchSetting, next: &str) {
        let choices = field.spec().choices;
        debug_assert!(choices.iter().any(|(key, _)| *key == next)
            || field == LaunchSetting::TimelineFrame && timeline_frame(next).as_deref() == Some(next));
        let previous = self.values.get(&field).map_or(choices[0].0, String::as_str);
        if next == previous {
            self.changed.remove(&field);
        } else {
            self.changed.insert(field, next.to_owned());
        }
    }

    pub fn has_changes(&self) -> bool {
        !self.changed.is_empty()
    }

    pub fn changed(&self, field: LaunchSetting) -> bool {
        self.changed.contains_key(&field)
    }

    pub fn save(&self, pkg: &Package) -> std::io::Result<()> {
        if self.changed.is_empty() {
            return Ok(());
        }
        let values: Vec<_> = self.changed.iter().map(|(field, value)| (field.spec().key, value.clone())).collect();
        set_ini(&pkg.options(), &values, None)
    }
}

pub(crate) fn timeline_frame(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("off") {
        return Some("off".into());
    }
    if !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<u64>().ok().map(|frame| frame.to_string())
}

fn launch_option(options: &BTreeMap<String, String>, key: &str) -> Option<String> {
    options.iter().find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, value)| value.split([';', '#']).next().unwrap_or_default().trim().to_ascii_lowercase())
}

pub fn hdr_enabled(pkg: &Package) -> bool {
    launch_option(&read_ini(&pkg.options()), "hdr").as_deref() == Some("on")
}

pub(crate) const STREAMLINE_FILES: &[&str] = &[
    "sl.interposer.dll", "sl.common.dll", "sl.dlss_g.dll", "sl.reflex.dll", "sl.pcl.dll", "nvngx_dlssg.dll",
];

// Setup also checks the accompanying notices. Earlier installers copied
// only the DLLs, so older installations can request the complete set.
pub(crate) const STREAMLINE_SETUP_FILES: &[&str] = &[
    STREAMLINE_FILES[0], STREAMLINE_FILES[1], STREAMLINE_FILES[2],
    STREAMLINE_FILES[3], STREAMLINE_FILES[4], STREAMLINE_FILES[5],
    "license.txt", "3rd-party-licenses.md", "nvngx_dlss.license.txt", "reflex.license.txt",
];
pub(crate) const DIRECTSTORAGE_SETUP_FILES: &[&str] = &[
    "dstorage.dll", "dstoragecore.dll", "LICENSE.txt", "NOTICES.txt",
];

/// What the setup screen lists for a card of `vendor` (RTX for DLSS).
pub fn prereqs(nvidia_rtx: bool, dlss_fg: bool) -> Vec<Prereq> {
    let mut v = vec![
        Prereq {
            set: "D3D12",
            label: "DirectX 12 Agility SDK",
            why: "The graphics runtime Delusion is built against. The game can't start without it.",
            size: "33 MB from Microsoft",
            files: &["D3D12Core.dll"],
            required: true,
        },
        Prereq {
            set: ".",
            label: "Controller support (SDL 3)",
            why: "Lets Xbox, PlayStation and other controllers work in the game.",
            size: "1 MB from libsdl.org",
            files: &["SDL3.dll"],
            required: true,
        },
    ];
    if nvidia_rtx {
        v.push(Prereq {
            set: "dlss",
            label: "NVIDIA DLSS and Ray Reconstruction",
            why: "Installs DLSS Super Resolution and the optional Ray Reconstruction runtime for RTX cards.",
            size: "DLSS SDK from NVIDIA",
            files: &["nvngx_dlss.dll", "nvngx_dlssd.dll"],
            required: false,
        });
        if dlss_fg {
            v.push(Prereq {
                set: "streamline",
                label: "NVIDIA frame generation",
                why: "Optional: lets RTX 40 and 50 cards generate extra frames (set in game with F10).",
                size: "276 MB download, 10 MB kept",
                files: STREAMLINE_SETUP_FILES,
                required: false,
            });
        }
    }
    v.push(Prereq {
        set: "fsr",
        label: "AMD FidelityFX (FSR)",
        why: "Optional upscaling for supported AMD, NVIDIA and Intel cards.",
        size: "84 MB from AMD",
        files: &["amd_fidelityfx_loader_dx12.dll", "amd_fidelityfx_upscaler_dx12.dll", "amd_fidelityfx_framegeneration_dx12.dll"],
        required: false,
    });
    v.push(Prereq {
        set: "xess",
        label: "Intel XeSS Frame Generation",
        why: "Installs XeSS 2× frame generation and XeLL for SDR sessions.",
        size: "77 MB download, 24 MB kept",
        files: &["libxess_fg.dll", "libxell.dll", "LICENSE.txt", "third-party-programs.txt"],
        required: false,
    });
    v.push(Prereq {
        set: "directstorage",
        label: "Microsoft DirectStorage",
        why: "Optional for Hybrid UM. Enables native file reads and GPU decompression on supported PCs.",
        size: "3 MB",
        files: DIRECTSTORAGE_SETUP_FILES,
        required: false,
    });
    v
}

impl Package {
    /// The package around the launcher: the folder holding `bin\larp.exe`.
    pub fn find() -> Package {
        let exe = std::env::current_exe().unwrap_or_default();
        let mut dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
        for _ in 0..3 {
            if dir.join("bin").join("larp.exe").is_file() {
                break;
            }
            match dir.parent() {
                Some(p) => dir = p.to_path_buf(),
                None => break,
            }
        }
        Package { root: dir }
    }

    pub fn bin(&self) -> PathBuf {
        self.root.join("bin")
    }
    pub fn larp(&self) -> PathBuf {
        self.bin().join("larp.exe")
    }
    /// Where MFG Unlocker's `winmm.dll` goes (`apps/larp` `mfg.rs` loads it from there).
    pub fn mfg_dll(&self) -> PathBuf {
        self.bin().join("mfg").join("winmm.dll")
    }

    /// Use the renderer's folder override without loading any DLLs in the launcher.
    pub fn streamline_installed(&self) -> bool {
        let directory = std::env::var_os("LARP_STREAMLINE_DIR").filter(|p| !p.is_empty())
            .map(PathBuf::from).unwrap_or_else(|| self.bin().join("streamline"));
        STREAMLINE_FILES.iter().all(|file| directory.join(file).is_file())
    }

    pub fn xess_fg_installed(&self) -> bool {
        let directory = std::env::var_os("LARP_XESS_PATH").map(PathBuf::from)
            .unwrap_or_else(|| self.bin().join("xess"));
        ["libxess_fg.dll", "libxell.dll"].iter().all(|name| directory.join(name).is_file())
    }

    pub fn options(&self) -> PathBuf {
        self.root.join("options.ini")
    }
    pub fn state_file(&self) -> PathBuf {
        self.root.join("launcher.ini")
    }
    pub fn log(&self) -> PathBuf {
        self.root.join("logs").join("play.log")
    }

    pub fn installed(&self, p: &Prereq) -> bool {
        let dir = if p.set == "." { self.bin() } else { self.bin().join(p.set) };
        p.files.iter().all(|f| dir.join(f).is_file())
    }

    /// The game's settings file: the existing title folder under `data`,
    /// else the 1.0.2.1 title's.
    pub fn settings_ini(&self) -> PathBuf {
        let data = self.root.join("data");
        if let Ok(rd) = std::fs::read_dir(&data) {
            for e in rd.flatten() {
                if e.path().join("settings.ini").is_file() {
                    return e.path().join("settings.ini");
                }
            }
        }
        data.join("7952987A").join("settings.ini")
    }
}

/// Reads `key = value` lines (`;` and `#` comments, `[sections]` ignored).
pub fn read_ini(path: &Path) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Ok(text) = std::fs::read_to_string(path) else { return map };
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with([';', '#', '[']) {
            continue;
        }
        if let Some((k, v)) = l.split_once('=') {
            map.insert(k.trim().to_owned(), v.trim().to_owned());
        }
    }
    map
}

/// Sets `key = value` in `path`, keeping every other line and comment;
/// a key not there yet goes at the end of `section` (or the file).
pub fn set_ini(path: &Path, values: &[(&str, String)], section: Option<&str>) -> std::io::Result<()> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let out = set_ini_text(&text, values, section);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("ini.tmp");
    std::fs::write(&tmp, out)?;
    std::fs::rename(&tmp, path)
}

pub fn set_ini_text(text: &str, values: &[(&str, String)], section: Option<&str>) -> String {
    let crlf = text.contains("\r\n");
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    for (key, value) in values {
        let at = lines.iter().position(|l| {
            let t = l.trim_start();
            !t.starts_with([';', '#']) && t.split_once('=').is_some_and(|(k, _)| k.trim() == *key)
        });
        let line = format!("{key} = {value}");
        match at {
            Some(i) => lines[i] = line,
            None => {
                let header = section.map(|s| format!("[{s}]"));
                match header.as_ref().and_then(|h| lines.iter().position(|l| l.trim() == h)) {
                    Some(h) => {
                        let end = lines[h + 1..].iter().position(|l| l.trim_start().starts_with('[')).map_or(lines.len(), |e| h + 1 + e);
                        lines.insert(end, line);
                    }
                    None => {
                        if let Some(h) = header {
                            lines.push(h);
                        }
                        lines.push(line);
                    }
                }
            }
        }
    }
    let nl = if crlf { "\r\n" } else { "\n" };
    let mut out = lines.join(nl);
    out.push_str(nl);
    out
}

/// The launcher's own state (`launcher.ini`).
#[derive(Debug, Clone, Default)]
pub struct State {
    pub setup_done: bool,
    pub vulkan: bool,
    /// Software ray tracing (`soft_rt` in options.ini, `LARP_SOFT_RT`): the title's ray traces run
    /// in shader code instead of the card's ray-tracing units. On unless turned off.
    pub soft_rt: bool,
    /// Ray tracing off (`ray_tracing = off` in options.ini, `LARP_RT=off`): the ray-traced passes
    /// are not run. Overrides `soft_rt`.
    pub rt_off: bool,
    /// MFG Unlocker on (`mfg_unlocker` in options.ini, `bin\mfg\winmm.dll`). Off unless the
    /// player turns it on.
    pub mfg: bool,
    /// Weather fix on (`weather_fix` in options.ini, `LARP_WEATHER_FIX`): on unless turned off.
    pub weather: bool,
    /// The player's own choice, where it differs from the recommendation.
    pub custom: Option<Choice>,
    /// "Check for updates" (on unless turned off).
    pub check_updates: bool,
    /// When the release was last checked (Unix seconds) and what it was.
    pub update_checked: u64,
    pub update_latest: String,
    /// "Update later": no update line until then (Unix seconds).
    pub update_later: u64,
}

impl State {
    pub fn load(pkg: &Package) -> State {
        let m = read_ini(&pkg.state_file());
        let get = |k: &str| m.get(k).map(String::as_str).unwrap_or("");
        let custom = (get("custom") == "1").then(|| Choice {
            preset: "Custom",
            output: parse_size(get("output")).unwrap_or((1920, 1080)),
            upscaler: Upscaler::from_key(get("upscaler")).unwrap_or(Upscaler::Dlss),
            mode: MODES.iter().position(|m| m.0 == get("upscaler_mode")).unwrap_or(2),
            frame_rate: get("frame_rate").parse().unwrap_or(60),
            textures: TEXTURES.iter().position(|t| t.0 == get("texture_detail")).unwrap_or(0),
            series_s: get("console") == "series-s",
            hdr: get("hdr") == "on",
        });
        State {
            setup_done: get("setup_done") == "1",
            // No Vulkan backend in this larp: a saved Vulkan choice is not acted on.
            vulkan: false,
            soft_rt: get("soft_rt") != "0",
            rt_off: get("ray_tracing") == "off",
            mfg: get("mfg_unlocker") == "on",
            weather: get("weather_fix") != "off",
            custom,
            check_updates: false,
            update_checked: get("update_checked").parse().unwrap_or(0),
            update_latest: get("update_latest").to_owned(),
            update_later: get("update_later").parse().unwrap_or(0),
        }
    }

    pub fn save(&self, pkg: &Package) -> std::io::Result<()> {
        let mut v: Vec<(&str, String)> = vec![
            ("setup_done", u8::from(self.setup_done).to_string()),
            ("renderer", if self.vulkan { "vulkan" } else { "default" }.into()),
            ("custom", u8::from(self.custom.is_some()).to_string()),
            ("check_updates", u8::from(self.check_updates).to_string()),
            ("soft_rt", u8::from(self.soft_rt).to_string()),
            ("ray_tracing", if self.rt_off { "off" } else { "on" }.into()),
            ("mfg_unlocker", if self.mfg { "on" } else { "off" }.into()),
            ("weather_fix", if self.weather { "on" } else { "off" }.into()),
        ];
        if let Some(c) = &self.custom {
            v.push(("output", format!("{}x{}", c.output.0, c.output.1)));
            v.push(("upscaler", c.upscaler.key().into()));
            v.push(("upscaler_mode", MODES[c.mode].0.into()));
            v.push(("frame_rate", c.frame_rate.to_string()));
            v.push(("texture_detail", TEXTURES[c.textures].0.into()));
            v.push(("console", if c.series_s { "series-s" } else { "series-x" }.into()));
            v.push(("hdr", if c.hdr { "on" } else { "off" }.into()));
        }
        if !pkg.state_file().exists() {
            std::fs::write(pkg.state_file(), "; The Delusion launcher's own choices. Delete this file to start its setup again.\n")?;
        }
        set_ini(&pkg.state_file(), &v, None)
    }

    /// Writes the update check's own keys, leaving the rest of the file alone.
    pub fn save_update(&self, pkg: &Package) -> std::io::Result<()> {
        let v = [
            ("update_checked", self.update_checked.to_string()),
            ("update_latest", self.update_latest.clone()),
            ("update_later", self.update_later.to_string()),
        ];
        set_ini(&pkg.state_file(), &v, None)
    }
}

pub fn parse_size(v: &str) -> Option<(u32, u32)> {
    let (w, h) = v.split_once('x')?;
    Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
}

/// Writes `c` where the game reads it: output and frame cap into
/// `options.ini`, upscaler, mode and texture detail into `settings.ini`.
/// `ray_tracing` and `soft_rt` into options.ini (`launch.ps1` sets `LARP_RT` and `LARP_SOFT_RT`
/// from them).
pub fn apply_ray_tracing(pkg: &Package, off: bool, soft: bool) -> std::io::Result<()> {
    let v = [
        ("ray_tracing", if off { "off" } else { "on" }.into()),
        ("soft_rt", if soft && !off { "on" } else { "off" }.into()),
    ];
    set_ini(&pkg.options(), &v, None)
}

/// `mfg_unlocker` into options.ini (`launch.ps1` sets `LARP_MFG_UNLOCKER` from it).
pub fn apply_mfg(pkg: &Package, on: bool) -> std::io::Result<()> {
    set_ini(&pkg.options(), &[("mfg_unlocker", if on { "on" } else { "off" }.into())], None)
}

/// `weather_fix` into options.ini (`launch.ps1` sets `LARP_WEATHER_FIX=0` when it's off).
pub fn apply_weather(pkg: &Package, on: bool) -> std::io::Result<()> {
    set_ini(&pkg.options(), &[("weather_fix", if on { "on" } else { "off" }.into())], None)
}

/// Copies the player's MFG Unlocker `winmm.dll` to [`Package::mfg_dll`].
pub fn install_mfg(pkg: &Package, from: &Path) -> std::io::Result<()> {
    let to = pkg.mfg_dll();
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::copy(from, &to).map(|_| ())
}

/// Writes `c`'s launch options into options.ini. With `settings_too` false the game settings
/// (upscaler, its mode, texture detail, the frame-rate cap) are the caller's, written through
/// `larp settings` so a newer in-game value stays; options.ini's frame rate then goes back to
/// `default` (the game settings' cap). With it true (a larp without `larp settings`) the old
/// way: every value straight into both files.
pub fn apply(pkg: &Package, game_dir: &Path, c: &Choice, settings_too: bool) -> std::io::Result<()> {
    if !pkg.options().exists() {
        std::fs::write(pkg.options(), "; Written by the Delusion launcher; series-x.cmd reads it too.\n")?;
    }
    set_ini(
        &pkg.options(),
        &[
            ("game_dir", game_dir.display().to_string()),
            ("resolution", format!("{}x{}", c.output.0, c.output.1)),
            ("frame_rate", if settings_too { c.frame_rate.to_string() } else { "menu".into() }),
            ("hdr", if c.hdr { "on" } else { "off" }.into()),
        ],
        None,
    )?;
    if !settings_too {
        return Ok(());
    }
    let mode = if c.upscaler == Upscaler::Off { "default" } else { MODES[c.mode].0 };
    set_ini(
        &pkg.settings_ini(),
        &[
            ("upscaler", c.upscaler.key().into()),
            ("upscaler_mode", mode.into()),
            ("texture_detail", TEXTURES[c.textures].0.into()),
        ],
        Some("picture"),
    )
}

/// The output size as the launcher shows it; unsupported sizes come down
/// to the nearest supported one.
#[allow(dead_code)]
pub fn nearest_output(size: (u32, u32)) -> (u32, u32) {
    OUTPUTS.iter().copied().find(|&(_, h)| h <= size.1).unwrap_or((1280, 720))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_runtime_detection_requires_complete_setup_sets() {
        let pkg = Package { root: std::env::temp_dir().join(format!("delusion-setup-sets-{}", std::process::id())) };
        let all = prereqs(true, true);
        assert_eq!(all.iter().filter(|p| p.required).count(), 2);
        assert!(prereqs(false, false).iter().any(|p| p.set == "directstorage" && !p.required));
        for (name, expected) in [("directstorage", 4), ("streamline", 10)] {
            let entry = all.iter().find(|p| p.set == name).unwrap();
            assert_eq!(entry.files.len(), expected);
            assert!(!entry.required);
            let dir = pkg.bin().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            for file in entry.files {
                assert!(!pkg.installed(entry));
                std::fs::write(dir.join(file), b"fixture").unwrap();
            }
            assert!(pkg.installed(entry));
        }
        std::fs::remove_dir_all(pkg.root).unwrap();
    }

    #[test]
    fn dashboard_follows_hybrid_um_without_requiring_gpu_reuse() {
        let root = std::env::temp_dir().join(format!("delusion-dashboard-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let pkg = Package { root };
        std::fs::write(pkg.options(), "hybrid_um = off\ngpu_reuse = off\n").unwrap();
        for gpu in ["off", "on"] {
            for (um, label) in [("on", "On"), ("off", "Off")] {
                let mut settings = LaunchSettings::load(&pkg);
                settings.select(LaunchSetting::GpuReuse, gpu);
                settings.select(LaunchSetting::HybridUm, um);
                let expected = format!("Hybrid UM   {label}");
                assert_eq!(settings.hybrid_um_detail(), expected);
                settings.save(&pkg).unwrap();
                let reopened = LaunchSettings::load(&pkg);
                assert_eq!(reopened.hybrid_um_detail(), expected);
                assert_eq!(reopened.label(LaunchSetting::HybridUm), label);
                assert_eq!(reopened.value(LaunchSetting::GpuReuse), gpu);
            }
        }
        std::fs::remove_file(pkg.options()).unwrap();
        std::fs::remove_dir(pkg.root).unwrap();
    }

    #[test]
    fn hybrid_um_is_opt_in_for_existing_and_new_installs() {
        let root = std::env::temp_dir().join(format!("delusion-hybrid-options-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let pkg = Package { root };
        let field = LaunchSetting::HybridUm;
        assert_eq!(LaunchSettings::load(&pkg).value(field), "off");
        let legacy = "; Player profile\nresolution = 2560x1440\nalias_sharing = off\nframe_generation_backend = game\n";
        std::fs::write(pkg.options(), legacy).unwrap();
        let mut options = LaunchSettings::load(&pkg);
        assert_eq!(options.value(field), "off");
        options.save(&pkg).unwrap();
        assert_eq!(std::fs::read_to_string(pkg.options()).unwrap(), legacy);
        for value in ["on", "off"] {
            options.cycle(field, 1);
            assert!(options.has_changes());
            options.save(&pkg).unwrap();
            options = LaunchSettings::load(&pkg);
            assert_eq!(options.value(field), value);
            assert_eq!(std::fs::read_to_string(pkg.options()).unwrap(), format!("{legacy}hybrid_um = {value}\n"));
            assert!(!pkg.settings_ini().exists());
        }
        std::fs::remove_dir_all(pkg.root).unwrap();
    }

    #[test]
    fn memory_modes_round_trip_and_invalid_values_do_not_become_labels() {
        let root=std::env::temp_dir().join(format!("delusion-memory-mode-{}",std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let pkg=Package{root};
        std::fs::write(pkg.options(), "low_memory = bogus\nwork_balance = 0xff\n").unwrap();
        let mut menu=LaunchSettings::load(&pkg);
        assert_eq!(menu.label(LaunchSetting::MemoryMode),"Auto");
        assert_eq!(menu.label(LaunchSetting::CpuMode),"Default");
        menu.select(LaunchSetting::MemoryMode,"on");
        menu.select(LaunchSetting::CpuMode,"workers");
        menu.save(&pkg).unwrap();
        let again=LaunchSettings::load(&pkg);
        assert_eq!(again.label(LaunchSetting::MemoryMode),"Low RAM");
        assert_eq!(again.label(LaunchSetting::CpuMode),"Worker limits");
        std::fs::remove_dir_all(pkg.root).unwrap();
    }

    #[test]
    fn scheduler_options_and_frame_number_survive_saving() {
        let root = std::env::temp_dir().join(format!("delusion-phase-options-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let pkg = Package { root };
        let mut settings = LaunchSettings::load(&pkg);
        assert_eq!(settings.value(LaunchSetting::TimelineFrame), "off");
        settings.cycle(LaunchSetting::PhasePromotion, 1);
        settings.cycle(LaunchSetting::RtPhaseBoost, 1);
        settings.select(LaunchSetting::TimelineFrame, &timeline_frame("000127").unwrap());
        settings.save(&pkg).unwrap();
        let loaded = LaunchSettings::load(&pkg);
        assert_eq!(loaded.value(LaunchSetting::PhasePromotion), "on");
        assert_eq!(loaded.value(LaunchSetting::RtPhaseBoost), "on");
        assert_eq!(loaded.value(LaunchSetting::TimelineFrame), "127");
        assert!(timeline_frame("18446744073709551616").is_none());
        assert!(timeline_frame("-1").is_none());
        assert_eq!(timeline_frame("0").as_deref(), Some("0"));
        assert_eq!(timeline_frame("").as_deref(), Some("off"));
        std::fs::remove_dir_all(pkg.root).unwrap();
    }

    #[test]
    fn set_ini_keeps_comments_and_replaces_in_place() {
        let text = "; a comment\r\ngame_dir = \r\n\r\n; size\r\nresolution = default\r\n";
        let out = set_ini_text(text, &[("resolution", "1920x1080".into()), ("frame_rate", "60".into())], None);
        assert_eq!(out, "; a comment\r\ngame_dir = \r\n\r\n; size\r\nresolution = 1920x1080\r\nframe_rate = 60\r\n");
    }

    #[test]
    fn set_ini_adds_to_its_section() {
        let text = "[picture]\nupscaler = default\n[untested]\nlod_scale = default\n";
        let out = set_ini_text(text, &[("upscaler", "dlss".into()), ("texture_detail", "full".into())], Some("picture"));
        assert_eq!(out, "[picture]\nupscaler = dlss\ntexture_detail = full\n[untested]\nlod_scale = default\n");
        let fresh = set_ini_text("", &[("upscaler", "dlss".into())], Some("picture"));
        assert_eq!(fresh, "[picture]\nupscaler = dlss\n");
    }

    #[test]
    fn a_commented_key_is_not_replaced() {
        let out = set_ini_text("; resolution = 1\nresolution = default\n", &[("resolution", "1280x720".into())], None);
        assert_eq!(out, "; resolution = 1\nresolution = 1280x720\n");
    }

    #[test]
    fn folder_checks_name_the_fix() {
        let base = std::env::temp_dir().join(format!("delusion-launcher-test-{}", std::process::id()));
        let game = base.join("Game");
        std::fs::create_dir_all(&game).unwrap();
        assert_eq!(check_folder(&base), Folder::NoGame);
        std::fs::write(game.join(GAME_EXE), b"").unwrap();
        assert_eq!(check_folder(&base), Folder::GameInside(game.clone()));
        assert!(matches!(check_folder(&game), Folder::Incomplete(_)));
        for p in GAME_PARTS {
            std::fs::write(game.join(p), b"").unwrap();
        }
        assert_eq!(check_folder(&game), Folder::Ok);
        std::fs::create_dir_all(base.join("pkg").join("bin")).unwrap();
        std::fs::write(base.join("pkg").join("bin").join("larp.exe"), b"").unwrap();
        assert_eq!(check_folder(&base.join("pkg")), Folder::IsPackage);
        std::fs::remove_dir_all(&base).unwrap();
    }
}
