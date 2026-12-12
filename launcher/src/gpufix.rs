//! What `LarpGpuFixer.exe` did (DelusionFix 1.0), inside the launcher: no console and
//! no questions. The fixes for "the game didn't start" that need no choice are made
//! quietly before every Play ([`quick`]); the full check is a screen of its own
//! ([`check`]); the one fix that needs administrator rights, NVIDIA's shader heap in
//! the driver profile, runs only when the player presses its button ([`nvidia_elevated`]).
//!
//! - Files a browser downloaded carry a "came from the internet" mark
//!   (`Zone.Identifier`), and Windows may refuse to load such a DLL: the mark is
//!   taken off the package's programs and libraries.
//! - On a laptop Windows may start the game on the integrated GPU, which can't make a
//!   D3D12 device the layer needs (0x887A0004): larp, the game and the launcher are
//!   set to "High performance" in Windows' graphics settings (the per-app
//!   `UserGpuPreferences` value), only where they are not already.
//! - A package unpacked in part, or with a file taken by an antivirus, is missing a
//!   runtime file.
//! - Each GPU is asked for a D3D12 device and enhanced barriers, which the layer needs.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_FEATURE_ARCHITECTURE, D3D12_FEATURE_D3D12_OPTIONS12, D3D12_FEATURE_DATA_ARCHITECTURE, D3D12_FEATURE_DATA_D3D12_OPTIONS12, D3D12CreateDevice, ID3D12Device,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_CREATE_FACTORY_FLAGS, IDXGIFactory4};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW};
use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{HSTRING, PCWSTR, w};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const GPU_PREFERENCES: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";
const HIGH_PERFORMANCE: &str = "GpuPreference=2;";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Ok,
    Fixed,
    Warn,
    Bad,
}

#[derive(Clone, Debug)]
pub struct Report {
    pub lines: Vec<(Mark, String)>,
    /// NVIDIA's shader heap wants administrator rights to be set (`larp nvprofile` exit 2).
    pub nvidia_needs_admin: bool,
}

impl Report {
    pub fn worst(&self) -> Mark {
        self.lines.iter().map(|l| l.0).fold(Mark::Ok, |a, b| match (a, b) {
            (Mark::Bad, _) | (_, Mark::Bad) => Mark::Bad,
            (Mark::Warn, _) | (_, Mark::Warn) => Mark::Warn,
            (Mark::Fixed, _) | (_, Mark::Fixed) => Mark::Fixed,
            _ => Mark::Ok,
        })
    }
}

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// Takes the download mark off the programs, libraries and scripts under `dir`; how many.
pub fn unblock(dir: &Path) -> usize {
    let mut unblocked = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&cur) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
            if path.is_dir() {
                if !matches!(name.as_str(), "cache" | "data" | "logs" | ".update") {
                    stack.push(path);
                }
            } else if [".exe", ".dll", ".cmd", ".ps1"].iter().any(|e| name.ends_with(e)) {
                let mut mark = path.as_os_str().to_os_string();
                mark.push(":Zone.Identifier");
                if std::fs::remove_file(PathBuf::from(mark)).is_ok() {
                    unblocked += 1;
                }
            }
        }
    }
    unblocked
}

/// The programs that should run on the high-performance GPU.
pub fn programs(bin: &Path, game_dir: &Path) -> Vec<PathBuf> {
    let mut exes: Vec<PathBuf> = ["larp.exe", "larp-switch.exe"].iter().map(|n| bin.join(n)).filter(|p| p.is_file()).collect();
    let game = game_dir.join(crate::model::GAME_EXE);
    if game.is_file() {
        exes.push(game);
    }
    exes
}

fn gpu_preference(exe: &Path) -> Option<String> {
    let (key, value) = (wide(OsStr::new(GPU_PREFERENCES)), wide(exe.as_os_str()));
    let mut buf = [0u16; 128];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: a sized buffer and its size in bytes.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if r != ERROR_SUCCESS {
        return None;
    }
    let n = (len as usize / 2).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..n]).trim_end_matches('\0').to_owned())
}

/// Sets "High performance" for `exe` unless it is set already: whether it was changed now.
pub fn prefer_high_performance(exe: &Path) -> Result<bool, String> {
    if gpu_preference(exe).is_some_and(|v| v.contains("GpuPreference=2")) {
        return Ok(false);
    }
    let (key, value, data) = (wide(OsStr::new(GPU_PREFERENCES)), wide(exe.as_os_str()), wide(OsStr::new(HIGH_PERFORMANCE)));
    // SAFETY: NUL-ended strings and the data's size in bytes; the key is made if missing.
    let r = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            REG_SZ.0,
            Some(data.as_ptr().cast()),
            (data.len() * 2) as u32,
        )
    };
    if r == ERROR_SUCCESS { Ok(true) } else { Err(format!("Windows refused the setting (error {})", r.0)) }
}

/// Before every Play: the fixes that need no choice. Errors are left for [`check`] to say.
pub fn quick(root: &Path, bin: &Path, game_dir: &Path) {
    unblock(root);
    for exe in programs(bin, game_dir) {
        let _ = prefer_high_performance(&exe);
    }
}

struct Adapter {
    name: String,
    vendor: u32,
    vram_mb: u64,
    software: bool,
    /// Built-in graphics sharing the system's memory (the device's UMA flag): never what
    /// the game is meant to run on beside a graphics card.
    integrated: bool,
    device: Result<bool, String>,
}

fn adapters() -> Result<Vec<Adapter>, String> {
    // SAFETY: plain factory creation.
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }.map_err(|e| e.message())?;
    let mut out = Vec::new();
    // DXGI may list one GPU twice (on hybrid laptops, also through the display it drives):
    // each physical card once, by its LUID and by its PCI identity.
    let mut seen = Vec::new();
    for i in 0.. {
        // SAFETY: enumeration ends with an error.
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(i) }) else { break };
        // SAFETY: a plain query.
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else { continue };
        let luid = (desc.AdapterLuid.HighPart, desc.AdapterLuid.LowPart);
        let pci = (desc.VendorId, desc.DeviceId, desc.SubSysId, desc.Revision, desc.DedicatedVideoMemory);
        if seen.iter().any(|&(l, p)| l == luid || p == pci) {
            continue;
        }
        seen.push((luid, pci));
        let end = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: a device for this adapter, dropped at once.
        let made = unsafe { D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device) };
        let mut integrated = false;
        let device = match (made, device) {
            (Ok(()), Some(d)) => {
                let mut arch = D3D12_FEATURE_DATA_ARCHITECTURE::default();
                // SAFETY: the structure and its size.
                if unsafe { d.CheckFeatureSupport(D3D12_FEATURE_ARCHITECTURE, (&raw mut arch).cast(), size_of_val(&arch) as u32) }.is_ok() {
                    integrated = arch.UMA.as_bool();
                }
                let mut o = D3D12_FEATURE_DATA_D3D12_OPTIONS12::default();
                // SAFETY: the structure and its size.
                let ok = unsafe { d.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS12, (&raw mut o).cast(), size_of_val(&o) as u32) }.is_ok();
                Ok(ok && o.EnhancedBarriersSupported.as_bool())
            }
            (Err(e), _) => Err(e.message()),
            _ => Err("no device".into()),
        };
        out.push(Adapter {
            name: String::from_utf16_lossy(&desc.Description[..end]),
            vendor: desc.VendorId,
            vram_mb: (desc.DedicatedVideoMemory as u64) >> 20,
            software: desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0,
            integrated,
            device,
        });
    }
    Ok(out)
}

/// `larp nvprofile`: 0 set, 1 failed, 2 needs administrator rights, 3 nothing to do.
fn nvprofile(larp: &Path) -> Option<i32> {
    std::process::Command::new(larp).arg("nvprofile").creation_flags(CREATE_NO_WINDOW).output().ok()?.status.code()
}

/// The whole check, with every fix that needs no choice made on the way.
pub fn check(root: &Path, bin: &Path, game_dir: &Path) -> Report {
    let mut lines = Vec::new();
    let mut nvidia_needs_admin = false;

    match unblock(root) {
        0 => lines.push((Mark::Ok, "No file is blocked by Windows as downloaded.".into())),
        n => lines.push((Mark::Fixed, format!("Unblocked {n} downloaded file(s) Windows would have refused to load."))),
    }

    let required = [
        ("larp.exe", bin.join("larp.exe")),
        ("SDL3.dll", bin.join("SDL3.dll")),
        ("D3D12\\D3D12Core.dll", bin.join("D3D12").join("D3D12Core.dll")),
    ];
    let missing: Vec<&str> = required.iter().filter(|(_, p)| !p.is_file()).map(|(n, _)| *n).collect();
    if missing.is_empty() {
        lines.push((Mark::Ok, "Every runtime file is there.".into()));
    } else {
        lines.push((
            Mark::Bad,
            format!(
                "Missing from bin: {}. Run Setup, or extract the whole download again (an antivirus may have taken a file).",
                missing.join(", ")
            ),
        ));
    }

    let exes = programs(bin, game_dir);
    let mut changed = 0;
    let mut failed = Vec::new();
    for exe in &exes {
        match prefer_high_performance(exe) {
            Ok(true) => changed += 1,
            Ok(false) => {}
            Err(e) => failed.push(format!("{}: {e}", exe.file_name().unwrap_or_default().to_string_lossy())),
        }
    }
    if !failed.is_empty() {
        lines.push((Mark::Warn, format!("Couldn't set the high-performance GPU for {}.", failed.join("; "))));
    } else if changed > 0 {
        lines.push((Mark::Fixed, format!("Set {changed} program(s) to run on the high-performance GPU, not the integrated one.")));
    } else {
        lines.push((Mark::Ok, "The game runs on the high-performance GPU.".into()));
    }

    let mut nvidia = false;
    match adapters() {
        Ok(list) => {
            let list: Vec<&Adapter> = list.iter().filter(|a| !a.software).collect();
            // Beside a graphics card, built-in graphics are not the game's to run on (the
            // high-performance setting above sends it to the card): say nothing about them.
            let has_card = list.iter().any(|a| !a.integrated);
            let mut usable = false;
            for a in list.iter().filter(|a| !(has_card && a.integrated)) {
                nvidia |= a.vendor == 0x10DE;
                let name = if a.integrated { a.name.trim().to_owned() } else { format!("{} ({} MB)", a.name.trim(), a.vram_mb) };
                match &a.device {
                    Ok(true) => {
                        usable = true;
                        lines.push((Mark::Ok, format!("{name}: DirectX 12 and enhanced barriers work.")));
                    }
                    Ok(false) if a.integrated => lines.push((
                        Mark::Warn,
                        format!("{name}: built-in graphics can't run the game (no enhanced barriers); it needs a graphics card."),
                    )),
                    Ok(false) => lines.push((Mark::Warn, format!("{name}: no enhanced barriers. Update the graphics driver."))),
                    Err(e) => lines.push((Mark::Warn, format!("{name}: no DirectX 12 device ({e})."))),
                }
            }
            if !usable {
                lines.push((
                    Mark::Bad,
                    "No graphics card here can run the game yet: install the latest graphics driver and Windows updates.".into(),
                ));
            }
        }
        Err(e) => lines.push((Mark::Warn, format!("The graphics cards couldn't be listed ({e})."))),
    }

    let larp = bin.join("larp.exe");
    if nvidia && larp.is_file() {
        match nvprofile(&larp) {
            Some(0) => lines.push((Mark::Fixed, "NVIDIA's shader cache size is set in the driver profile.".into())),
            Some(3) => lines.push((Mark::Ok, "NVIDIA's shader cache size needs nothing.".into())),
            Some(2) => {
                nvidia_needs_admin = true;
                lines.push((Mark::Warn, "NVIDIA's shader cache size isn't set: it needs administrator rights (button below).".into()));
            }
            _ => lines.push((Mark::Warn, "NVIDIA's shader cache size couldn't be checked.".into())),
        }
    }
    Report { lines, nvidia_needs_admin }
}

/// `larp nvprofile` as administrator (Windows asks the player): what came of it.
pub fn nvidia_elevated(larp: &Path) -> Result<String, String> {
    let file = HSTRING::from(larp.as_os_str());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: w!("nvprofile"),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: a filled-in structure; the process handle is closed below.
    unsafe { ShellExecuteExW(&mut info) }.map_err(|_| "Administrator rights weren't given.".to_owned())?;
    let mut code = 1u32;
    // SAFETY: the process this call started.
    unsafe {
        if WaitForSingleObject(info.hProcess, INFINITE) == WAIT_OBJECT_0 {
            let _ = GetExitCodeProcess(info.hProcess, &mut code);
        }
        let _ = CloseHandle(info.hProcess);
    }
    match code {
        0 => Ok("NVIDIA's shader cache size is set. It takes effect the next time the game starts.".into()),
        3 => Ok("NVIDIA's shader cache size needs nothing.".into()),
        c => Err(format!("Setting NVIDIA's shader cache size failed (code {c}).")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_worst_mark_wins() {
        let r = |m: &[Mark]| Report { lines: m.iter().map(|&m| (m, String::new())).collect(), nvidia_needs_admin: false };
        assert_eq!(r(&[Mark::Ok, Mark::Fixed]).worst(), Mark::Fixed);
        assert_eq!(r(&[Mark::Fixed, Mark::Warn, Mark::Ok]).worst(), Mark::Warn);
        assert_eq!(r(&[Mark::Warn, Mark::Bad]).worst(), Mark::Bad);
        assert_eq!(r(&[]).worst(), Mark::Ok);
    }

    #[test]
    fn the_download_mark_comes_off_programs_only() {
        let dir = std::env::temp_dir().join(format!("delusion-unblock-{}", std::process::id()));
        let _ = std::fs::create_dir_all(dir.join("bin"));
        for f in ["bin/larp.exe", "bin/readme.txt"] {
            std::fs::write(dir.join(f), b"x").unwrap();
            std::fs::write(dir.join(format!("{f}:Zone.Identifier")), b"[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
        }
        assert_eq!(unblock(&dir), 1);
        assert!(std::fs::read(dir.join("bin/readme.txt:Zone.Identifier")).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
