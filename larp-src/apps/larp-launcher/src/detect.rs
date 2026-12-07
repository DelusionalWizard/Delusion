//! Hardware detection, generic Xbox GDK title inspection, runtime health checks,
//! and active-session conflict detection.

use std::fs::File;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::config::{BudgetSelection, ConsoleSelection};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    Other,
}

impl GpuVendor {
    pub fn from_vendor_id(id: u32) -> Self {
        match id {
            0x10DE => Self::Nvidia,
            0x1002 | 0x1022 => Self::Amd,
            0x8086 => Self::Intel,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuInfo {
    pub name: String,
    pub vendor: GpuVendor,
    pub vram_mb: u64,
    pub has_multiple_gpus: bool,
    pub all_names: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HardwareRecommendation {
    pub console: ConsoleSelection,
    pub stream_budget: BudgetSelection,
    pub nv_heap_mb: u32,
}

pub fn recommend_profile(gpu: Option<&GpuInfo>) -> HardwareRecommendation {
    let Some(gpu) = gpu else {
        return HardwareRecommendation {
            console: ConsoleSelection::SeriesS,
            stream_budget: BudgetSelection::Mb(2500),
            nv_heap_mb: 1024,
        };
    };

    if gpu.vram_mb >= 15 * 1024 {
        HardwareRecommendation {
            console: ConsoleSelection::SeriesX,
            stream_budget: BudgetSelection::Default,
            nv_heap_mb: 2048,
        }
    } else if gpu.vram_mb >= 11 * 1024 {
        HardwareRecommendation {
            console: ConsoleSelection::SeriesX,
            stream_budget: BudgetSelection::Default,
            nv_heap_mb: 2048,
        }
    } else if gpu.vram_mb >= 7_680 {
        HardwareRecommendation {
            console: ConsoleSelection::SeriesS,
            stream_budget: BudgetSelection::Mb(2500),
            nv_heap_mb: 1024,
        }
    } else {
        HardwareRecommendation {
            console: ConsoleSelection::SeriesS,
            stream_budget: BudgetSelection::Mb(1500),
            nv_heap_mb: 1024,
        }
    }
}

/// Queries hardware adapters via DXGI (high-performance preference order).
pub fn detect_gpu() -> Option<GpuInfo> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
        IDXGIAdapter1, IDXGIFactory1, IDXGIFactory6,
    };

    let mut adapters = Vec::new();
    unsafe {
        if let Ok(factory6) = CreateDXGIFactory1::<IDXGIFactory6>() {
            let mut idx = 0u32;
            while let Ok(adapter) = factory6
                .EnumAdapterByGpuPreference::<IDXGIAdapter1>(idx, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
            {
                idx += 1;
                if let Ok(desc) = adapter.GetDesc1() {
                    if (desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) != 0 {
                        continue;
                    }
                    let end = desc
                        .Description
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(desc.Description.len());
                    adapters.push((
                        String::from_utf16_lossy(&desc.Description[..end])
                            .trim()
                            .to_owned(),
                        GpuVendor::from_vendor_id(desc.VendorId),
                        (desc.DedicatedVideoMemory as u64) >> 20,
                    ));
                }
            }
        } else if let Ok(factory1) = CreateDXGIFactory1::<IDXGIFactory1>() {
            let mut idx = 0u32;
            while let Ok(adapter) = factory1.EnumAdapters1(idx) {
                idx += 1;
                if let Ok(desc) = adapter.GetDesc1() {
                    if (desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) != 0 {
                        continue;
                    }
                    let end = desc
                        .Description
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(desc.Description.len());
                    adapters.push((
                        String::from_utf16_lossy(&desc.Description[..end])
                            .trim()
                            .to_owned(),
                        GpuVendor::from_vendor_id(desc.VendorId),
                        (desc.DedicatedVideoMemory as u64) >> 20,
                    ));
                }
            }
        }
    }

    let primary = adapters.first()?.clone();
    let all_names = adapters.iter().map(|a| a.0.clone()).collect();
    Some(GpuInfo {
        name: primary.0,
        vendor: primary.1,
        vram_mb: primary.2,
        has_multiple_gpus: adapters.len() > 1,
        all_names,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameDirStatus {
    Unset,
    NoExecutable,
    ReadyManifest {
        exe: PathBuf,
        title_name: String,
        title_id: String,
    },
    ReadyFallback {
        exe: PathBuf,
    },
}

impl GameDirStatus {
    pub fn executable(&self) -> Option<&Path> {
        match self {
            Self::ReadyManifest { exe, .. } | Self::ReadyFallback { exe } => Some(exe.as_path()),
            Self::Unset | Self::NoExecutable => None,
        }
    }
}

pub fn inspect_game_dir(dir: Option<&Path>) -> GameDirStatus {
    let Some(dir) = dir.filter(|d| !d.as_os_str().is_empty()) else {
        return GameDirStatus::Unset;
    };
    if !dir.is_dir() {
        return GameDirStatus::NoExecutable;
    }

    let manifest_path = dir.join("MicrosoftGame.config");
    if let Ok(text) = std::fs::read_to_string(&manifest_path)
        && let Some((exe_rel, title_name, title_id)) = parse_gdk_manifest(&text)
    {
        let exe = dir.join(&exe_rel);
        if has_pe_mz_header(&exe) {
            let display_name = if title_name.is_empty() {
                exe_rel
            } else {
                title_name
            };
            let id_str = if title_id.is_empty() {
                "00000000".to_owned()
            } else {
                title_id
            };
            return GameDirStatus::ReadyManifest {
                exe,
                title_name: display_name,
                title_id: id_str,
            };
        }
    }

    if let Some(exe) = find_fallback_exe(dir) {
        return GameDirStatus::ReadyFallback { exe };
    }

    GameDirStatus::NoExecutable
}

fn parse_gdk_manifest(xml: &str) -> Option<(String, String, String)> {
    let title_id = xml_tag_text(xml, "TitleId").unwrap_or_default();
    let default_display = xml_attr_in_tag(xml, "ShellVisuals", "DefaultDisplayName").unwrap_or_default();

    let mut chosen: Option<(bool, String, String)> = None;
    let mut rest = xml;
    while let Some(pos) = rest.find("<Executable") {
        let after = &rest[pos..];
        let Some(end) = after.find('>') else {
            break;
        };
        let tag = &after[..=end];
        rest = &after[end + 1..];

        let Some(name) = xml_attr(tag, "Name").filter(|n| !n.trim().is_empty()) else {
            continue;
        };
        let is_dev_only = xml_attr(tag, "IsDevOnly").is_some_and(|v| v.eq_ignore_ascii_case("true"));
        if is_dev_only {
            continue;
        }
        let is_scarlett = xml_attr(tag, "TargetDeviceFamily")
            .is_some_and(|v| v.eq_ignore_ascii_case("Scarlett"));
        let override_name = xml_attr(tag, "OverrideDisplayName").unwrap_or_default();
        let display = if !override_name.is_empty() {
            override_name
        } else {
            default_display.clone()
        };

        if is_scarlett {
            chosen = Some((true, name, display));
            break;
        }
        if chosen.is_none() {
            chosen = Some((false, name, display));
        }
    }

    chosen.map(|(_, exe, name)| (exe, name, title_id))
}

fn xml_tag_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)?;
    Some(xml[start..start + end].trim().to_owned())
}

fn xml_attr_in_tag(xml: &str, tag: &str, attr: &str) -> Option<String> {
    let needle = format!("<{tag}");
    let start = xml.find(&needle)?;
    let slice = &xml[start..];
    let end = slice.find('>')?;
    xml_attr(&slice[..=end], attr)
}

fn xml_attr(tag_slice: &str, attr: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let pattern = format!("{attr}={quote}");
        if let Some(pos) = tag_slice.find(&pattern) {
            let val_start = pos + pattern.len();
            if let Some(val_end) = tag_slice[val_start..].find(quote) {
                return Some(tag_slice[val_start..val_start + val_end].trim().to_owned());
            }
        }
    }
    None
}

fn find_fallback_exe(dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut candidates: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| !n.to_ascii_lowercase().starts_with("larp"))
                && has_pe_mz_header(p)
        })
        .collect();
    candidates.sort();
    candidates.into_iter().next()
}

fn has_pe_mz_header(path: &Path) -> bool {
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 2];
    f.read_exact(&mut magic).is_ok() && magic == *b"MZ"
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeStatus {
    pub larp_exe: Option<PathBuf>,
    pub shader_replace_dir: Option<PathBuf>,
    pub shader_replace_count: usize,
    pub d3d12_core_dll: Option<PathBuf>,
    pub sdl3_dll: Option<PathBuf>,
    pub bindings_ini: Option<PathBuf>,
}

impl RuntimeStatus {
    pub fn runtime_root(&self) -> Option<&Path> {
        self.larp_exe.as_deref().and_then(Path::parent)
    }
}

pub fn inspect_runtime(launcher_dir: &Path) -> RuntimeStatus {
    let larp_exe = [
        launcher_dir.join("larp.exe"),
        launcher_dir.join("bin").join("larp.exe"),
    ]
    .into_iter()
    .find(|p| p.is_file());

    let rt_dir = larp_exe
        .as_deref()
        .and_then(Path::parent)
        .unwrap_or(launcher_dir);

    let env_shader = std::env::var_os("LARP_SHADER_REPLACE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let mut shader_candidates = Vec::new();
    if let Some(p) = env_shader {
        shader_candidates.push(p);
    }
    shader_candidates.push(rt_dir.join("shader-replace"));
    if let Some(two_up) = rt_dir.parent().and_then(Path::parent) {
        shader_candidates.push(two_up.join("shader-replace"));
    }

    let mut shader_replace_dir = None;
    let mut shader_replace_count = 0usize;
    for candidate in shader_candidates {
        if candidate.is_dir() {
            let count = std::fs::read_dir(&candidate)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| {
                    let p = e.path();
                    p.is_file() && p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("dxil"))
                })
                .count();
            if count > 0 {
                shader_replace_dir = Some(candidate);
                shader_replace_count = count;
                break;
            }
        }
    }

    let d3d12_core = rt_dir.join("D3D12").join("D3D12Core.dll");
    let d3d12_core_dll = d3d12_core.is_file().then_some(d3d12_core);

    let sdl3 = rt_dir.join("SDL3.dll");
    let sdl3_dll = sdl3.is_file().then_some(sdl3);

    let bindings_ini = [
        rt_dir.join("bindings.ini"),
        launcher_dir.join("bindings.ini"),
        launcher_dir.join("config").join("bindings.ini"),
    ]
    .into_iter()
    .find(|p| p.is_file());

    RuntimeStatus {
        larp_exe,
        shader_replace_dir,
        shader_replace_count,
        d3d12_core_dll,
        sdl3_dll,
        bindings_ini,
    }
}

/// Checks if another compatibility layer or title session is currently running
/// to prevent concurrent writes to a shared save/cache folder.
pub fn find_active_session_process() -> Option<(String, u32)> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };

    const WATCHED: &[&str] = &[
        "larp.exe",
        "darner.exe",
        "victory.exe",
        "victory-diag.exe",
        "game_scarlett_master.exe",
    ];

    let self_pid = std::process::id();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return None;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = None;
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                if entry.th32ProcessID != self_pid {
                    let end = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
                    if WATCHED.iter().any(|w| name.eq_ignore_ascii_case(w)) {
                        found = Some((name, entry.th32ProcessID));
                        break;
                    }
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
        found
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NvHeapStatus {
    Checking,
    NotNvidia,
    Default512,
    Configured(u32),
    Unknown(String),
}

pub fn query_nv_heap(larp_exe: &Path) -> NvHeapStatus {
    let out = Command::new(larp_exe)
        .arg("nv-profile")
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    let Ok(output) = out else {
        return NvHeapStatus::Unknown("failed to launch larp.exe nv-profile".to_owned());
    };

    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    parse_nv_profile_output(&combined, output.status.success())
}

pub fn parse_nv_profile_output(text: &str, success: bool) -> NvHeapStatus {
    let lower = text.to_ascii_lowercase();
    if lower.contains("nvapi64.dll")
        || lower.contains("no nvidia driver")
        || lower.contains("no nvidia card")
    {
        return NvHeapStatus::NotNvidia;
    }

    if !success {
        let first_line = text
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("nv-profile failed")
            .to_owned();
        return NvHeapStatus::Unknown(first_line);
    }

    if lower.contains("not set") || lower.contains("driver's 512 mib") {
        return NvHeapStatus::Default512;
    }

    for line in text.lines() {
        let l = line.to_ascii_lowercase();
        if let Some(at) = l.find("shader heap ") {
            let tail = &l[at + "shader heap ".len()..];
            if let Some(num_str) = tail.split_whitespace().next()
                && let Ok(mb) = num_str.parse::<u32>()
            {
                return if mb < 1024 {
                    NvHeapStatus::Default512
                } else {
                    NvHeapStatus::Configured(mb)
                };
            }
        }
    }

    NvHeapStatus::Unknown("unrecognized nv-profile output".to_owned())
}

#[cfg(windows)]
#[repr(C)]
struct DevModeW {
    dm_device_name: [u16; 32],
    dm_spec_version: u16,
    dm_driver_version: u16,
    dm_size: u16,
    dm_driver_extra: u16,
    dm_fields: u32,
    dm_position_x: i32,
    dm_position_y: i32,
    dm_display_orientation: u32,
    dm_display_fixed_output: u32,
    dm_color: i16,
    dm_duplex: i16,
    dm_y_resolution: i16,
    dm_tt_option: i16,
    dm_collate: i16,
    dm_form_name: [u16; 32],
    dm_log_pixels: u16,
    dm_bits_per_pel: u32,
    dm_pels_width: u32,
    dm_pels_height: u32,
    dm_display_flags: u32,
    dm_display_frequency: u32,
    dm_icm_method: u32,
    dm_icm_intent: u32,
    dm_media_type: u32,
    dm_dither_type: u32,
    dm_reserved1: u32,
    dm_reserved2: u32,
    dm_panning_width: u32,
    dm_panning_height: u32,
}

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn EnumDisplaySettingsW(
        lpsz_device_name: *const u16,
        i_mode_num: u32,
        lp_dev_mode: *mut DevModeW,
    ) -> i32;
}

/// Returns the active primary monitor refresh rate in Hz (when within `24..=1000`).
pub fn detect_primary_refresh_hz() -> Option<u32> {
    #[cfg(windows)]
    {
        const ENUM_CURRENT_SETTINGS: u32 = u32::MAX;
        // SAFETY: `DevModeW` is zero-initialized plain-old-data with `dm_size == 220` matching Win32 `DEVMODEW`.
        let mut dm: DevModeW = unsafe { std::mem::zeroed() };
        dm.dm_size = std::mem::size_of::<DevModeW>() as u16;
        // SAFETY: passing null selects the current display device; `dm` points to writable `DEVMODEW`.
        let ok = unsafe { EnumDisplaySettingsW(std::ptr::null(), ENUM_CURRENT_SETTINGS, &mut dm) };
        if ok != 0 && (24..=1000).contains(&dm.dm_display_frequency) {
            return Some(dm.dm_display_frequency);
        }
        None
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[cfg(windows)]
    #[test]
    fn devmodew_layout_matches_win32_abi() {
        assert_eq!(std::mem::size_of::<DevModeW>(), 220);
        assert_eq!(std::mem::offset_of!(DevModeW, dm_display_frequency), 184);
        assert!(detect_primary_refresh_hz().is_some_and(|hz| (24..=1000).contains(&hz)));
    }

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("larp_detect_test_{name}_{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn inspect_runtime_finds_bin_subfolder_layout() {
        let root = temp_dir("bin_layout");
        let bin = root.join("bin");
        let sr = bin.join("shader-replace");
        let d3d = bin.join("D3D12");
        std::fs::create_dir_all(&sr).unwrap();
        std::fs::create_dir_all(&d3d).unwrap();
        std::fs::write(bin.join("larp.exe"), b"MZ").unwrap();
        std::fs::write(bin.join("SDL3.dll"), b"MZ").unwrap();
        std::fs::write(sr.join("sample.dxil"), b"DXBC").unwrap();
        std::fs::write(d3d.join("D3D12Core.dll"), b"MZ").unwrap();

        let rt = inspect_runtime(&root);
        assert_eq!(rt.larp_exe.as_deref(), Some(bin.join("larp.exe").as_path()));
        assert_eq!(rt.sdl3_dll.as_deref(), Some(bin.join("SDL3.dll").as_path()));
        assert_eq!(rt.d3d12_core_dll.as_deref(), Some(d3d.join("D3D12Core.dll").as_path()));
        let _ = std::fs::remove_dir_all(&root);
    }
}
