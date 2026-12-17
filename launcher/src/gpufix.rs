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
    /// Offer an optional increase only after reading a smaller effective heap.
    pub offer_nvidia_heap: bool,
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

/// LMB 0.6.3 prints the effective heap for each executable. Exit zero
/// means that the query ran, not that the heap was written or is large.
const TARGET_MB: u32 = 2048;
pub const NVIDIA_LINE: &str = "NVIDIA shader heap";
pub const HEAP_HELPER: &str = "--set-nvidia-heap";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Heap {
    DriverDefault,
    Configured(u32),
}

impl Heap {
    fn offer(self) -> bool {
        !matches!(self, Self::Configured(n) if n >= TARGET_MB)
    }

    fn label(self) -> String {
        match self {
            Self::DriverDefault => format!("{NVIDIA_LINE} uses the driver default. Increasing it is optional."),
            Self::Configured(n) if n < TARGET_MB =>
                format!("{NVIDIA_LINE} is {n} MiB. Increasing it is optional."),
            Self::Configured(n) => format!("{NVIDIA_LINE} is {n} MiB. No change needed."),
        }
    }
}

fn parse_heap(output: &str) -> Option<Heap> {
    let mut rows = output.lines().filter_map(|line| {
        let (exe, rest) = line.trim().split_once(": ")?;
        exe.eq_ignore_ascii_case("larp.exe").then_some(rest)
    });
    let row = rows.next()?;
    if rows.next().is_some() {
        return None;
    }
    let heap = row.strip_prefix("shader heap ").or_else(|| {
        let (_, value) = row.strip_prefix("profile \"")?.rsplit_once("\", shader heap ")?;
        Some(value)
    })?;
    if heap == "not set (the driver's 512 MiB)" {
        return Some(Heap::DriverDefault);
    }
    let (size, hex) = heap.split_once(" MiB (0x")?;
    let mb = size.parse::<u32>().ok()?;
    let bytes = u32::from_str_radix(hex.strip_suffix(')')?, 16).ok()?;
    (mb == bytes >> 20).then_some(Heap::Configured(mb))
}

fn profile_command(larp: &Path, write: bool) -> std::process::Command {
    let mut cmd = std::process::Command::new(larp);
    cmd.creation_flags(CREATE_NO_WINDOW).arg("nv-profile");
    if let Some(bin) = larp.parent() {
        cmd.current_dir(bin);
    }
    if write {
        // Setting LARP_CACHE_DIR suppresses both optional DXCache writes
        // in the existing RC1 engine. Do not mutate the launcher's environment.
        let cache = larp.parent().and_then(Path::parent).unwrap_or(Path::new(".")).join("cache-v06");
        cmd.arg("--mb").arg(TARGET_MB.to_string()).env("LARP_CACHE_DIR", cache);
    }
    cmd
}

fn checked_heap(code: Option<i32>, stdout: &[u8]) -> Result<Heap, String> {
    match code {
        Some(0) => parse_heap(&String::from_utf8_lossy(stdout))
            .ok_or_else(|| "The engine returned an unknown profile format.".to_owned()),
        Some(2) => Err("This engine rejected the NVIDIA command. Check the RC1 installation.".into()),
        Some(n) => Err(format!("Driver profile query failed (code {n}).")),
        None => Err("Driver profile query did not finish.".into()),
    }
}

fn query_heap(larp: &Path) -> Result<Heap, String> {
    let result = profile_command(larp, false).output()
        .map_err(|e| format!("Could not start the profile check ({e})."))?;
    checked_heap(result.status.code(), &result.stdout)
}

fn heap_check(status: Result<Heap, String>) -> (Mark, String, bool) {
    match status {
        Ok(h) => (Mark::Ok, h.label(), h.offer()),
        Err(e) => (Mark::Warn, format!("{NVIDIA_LINE} could not be checked. {e}"), false),
    }
}

/// The whole check, with every fix that needs no choice made on the way.
pub fn check(root: &Path, bin: &Path, game_dir: &Path) -> Report {
    let mut lines = Vec::new();
    let mut offer_nvidia_heap = false;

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
        let (mark, message, offer) = heap_check(query_heap(&larp));
        offer_nvidia_heap = offer;
        lines.push((mark, message));
    }
    Report { lines, offer_nvidia_heap }
}

/// A short-lived launcher instance handles just this request. The engine
/// path and size are fixed and no command line from the caller is forwarded.
pub fn run_heap_helper() -> i32 {
    let Ok(exe) = std::env::current_exe() else { return 10 };
    let Some(root) = exe.parent() else { return 10 };
    let engine = root.join("bin").join("larp.exe");
    match query_heap(&engine) {
        Ok(h) if !h.offer() => return 0,
        Err(_) => return 11,
        Ok(_) => {}
    }
    match profile_command(&engine, true).output() {
        Ok(out) => out.status.code().unwrap_or(12),
        Err(_) => 10,
    }
}

fn verify_write(code: u32, read: impl FnOnce() -> Result<Heap, String>) -> Result<String, String> {
    match code {
        0 => {}
        2 => return Err("The engine rejected the NVIDIA command. Check the RC1 installation.".into()),
        10 => return Err("Could not start the NVIDIA profile tool.".into()),
        11 => return Err("Could not verify the current NVIDIA profile. No change requested.".into()),
        c => return Err(format!("NVIDIA shader heap update failed (code {c}). Check the driver profile.")),
    }
    let effective = read().map_err(|_| "Could not confirm the NVIDIA shader heap. Select Check again.".to_owned())?;
    if effective.offer() {
        return Err("The NVIDIA profile still reports a smaller heap. Select Check again.".into());
    }
    Ok(format!("{} Restart the game to use it.", effective.label()))
}

fn request_heap_update(
    mut read: impl FnMut() -> Result<Heap, String>,
    apply: impl FnOnce() -> Result<u32, String>,
) -> Result<String, String> {
    // The profile may have changed since the check screen opened.
    let current = read()?;
    if !current.offer() {
        return Ok(current.label());
    }
    verify_write(apply()?, read)
}

pub fn nvidia_elevated(larp: &Path) -> Result<String, String> {
    request_heap_update(|| query_heap(larp), elevate_helper)
}

fn elevate_helper() -> Result<u32, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let file = HSTRING::from(exe.as_os_str());
    let params = HSTRING::from(HEAP_HELPER);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: file and params remain live for the shell call.
    unsafe { ShellExecuteExW(&mut info) }.map_err(|e| {
        if e.code() == windows::core::HRESULT::from_win32(windows::Win32::Foundation::ERROR_CANCELLED.0) {
            "NVIDIA shader heap change cancelled.".to_owned()
        } else {
            format!("Windows could not start the NVIDIA heap update ({e}).")
        }
    })?;
    if info.hProcess.is_invalid() {
        return Err("Windows returned no update process. Select Check again.".into());
    }
    let mut code = 0;
    // SAFETY: ShellExecuteExW transferred the process handle to this caller.
    let finished = unsafe {
        let ok = WaitForSingleObject(info.hProcess, INFINITE) == WAIT_OBJECT_0
            && GetExitCodeProcess(info.hProcess, &mut code).is_ok();
        let _ = CloseHandle(info.hProcess);
        ok
    };
    finished.then_some(code).ok_or_else(|| "Could not confirm the profile update. Select Check again.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heap_status_distinguishes_default_and_profile_values() {
        for (line, value, offer) in [
            ("larp.exe: shader heap not set (the driver's 512 MiB)", Heap::DriverDefault, true),
            ("larp.exe: profile \"Base Profile\", shader heap 1024 MiB (0x40000000)", Heap::Configured(1024), true),
            ("larp.exe: profile \"larp\", shader heap 2048 MiB (0x80000000)", Heap::Configured(2048), false),
            ("larp.exe: shader heap 3072 MiB (0xC0000000)", Heap::Configured(3072), false),
        ] {
            let state = checked_heap(Some(0), line.as_bytes()).unwrap();
            assert_eq!(state, value);
            let (mark, msg, show) = heap_check(Ok(state));
            assert_eq!(mark, Mark::Ok);
            assert_eq!(show, offer);
            assert!(!msg.contains("administrator"));
        }
    }

    #[test]
    fn invalid_output_and_failures_never_offer_elevation() {
        let good = b"larp.exe: shader heap 1024 MiB (0x40000000)";
        for status in [
            checked_heap(Some(2), good), checked_heap(Some(1), good), checked_heap(None, good),
            checked_heap(Some(0), b"other.exe: shader heap 2048 MiB (0x80000000)"),
            checked_heap(Some(0), b"larp.exe: shader heap 2048 MiB (0x40000000)"),
            checked_heap(Some(0), b"larp.exe: shader heap 512 MiB (0x20000000)\nlarp.exe: shader heap 2048 MiB (0x80000000)"),
            checked_heap(Some(0), b""),
        ] {
            let (mark, message, offer) = heap_check(status);
            assert_eq!(mark, Mark::Warn);
            assert!(!offer && !message.contains("admin"));
        }
    }

    #[test]
    fn elevated_write_is_explicit_and_preserves_disk_cache() {
        let file = Path::new(r"C:\Games\Delusion RC1\bin\larp.exe");
        let read = profile_command(file, false);
        assert_eq!(read.get_args().collect::<Vec<_>>(), ["nv-profile"]);
        let write = profile_command(file, true);
        assert_eq!(write.get_program(), file);
        assert_eq!(write.get_args().collect::<Vec<_>>(), ["nv-profile", "--mb", "2048"]);
        assert!(write.get_envs().any(|(k,v)| k=="LARP_CACHE_DIR" && v==Some(OsStr::new(r"C:\Games\Delusion RC1\cache-v06"))));
    }

    #[test]
    fn skip_unnecessary_elevation_and_check_the_effective_size_after_writing() {
        let large = Heap::Configured(2048);
        let small = Heap::DriverDefault;
        assert!(request_heap_update(|| Ok(large), || panic!("already sufficient")).is_ok());
        assert!(request_heap_update(|| Err("unknown".into()), || panic!("unknown heap")).is_err());
        let mut reads = [small, large].into_iter();
        let msg = request_heap_update(|| Ok(reads.next().unwrap()), || Ok(0)).unwrap();
        assert!(msg.contains("2048") && reads.next().is_none());
        assert!(request_heap_update(|| Ok(small), || Ok(0)).is_err());
        assert!(request_heap_update(|| Ok(small), || Err("cancelled".into())).is_err());
        for n in [1, 2, 3, 10, 11, 12] {
            assert!(verify_write(n, || panic!("write failed")).is_err());
        }
        assert!(verify_write(0, || Err("read error".into())).is_err());
    }

    #[test]
    #[ignore = "requires an RC1 engine and NVIDIA profile store, read only"]
    fn rc1_real_nvidia_profile_read_only() {
        let exe = std::env::var_os("DELUSION_TEST_ENGINE").unwrap();
        let h = query_heap(Path::new(&exe)).unwrap();
        println!("{} Offer update: {}", h.label(), h.offer());
    }

    #[test]
    fn the_worst_mark_wins() {
        let r = |m: &[Mark]| Report { lines: m.iter().map(|&m| (m, String::new())).collect(), offer_nvidia_heap: false };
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
