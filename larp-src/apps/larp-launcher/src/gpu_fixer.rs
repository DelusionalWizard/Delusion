//! Built-in GPU diagnostics and launch fixer (absorbs `larp-gpu-fixer`).
//!
//! Performs:
//! 1. Removal of Windows `Zone.Identifier` download blocks on binaries/scripts.
//! 2. Required runtime file checks (`larp.exe`, `SDL3.dll`, `D3D12\D3D12Core.dll`, `shader-replace`).
//! 3. DXGI + D3D12 adapter probing (VRAM, Enhanced Barriers, `ID3D12Device10`)
//!    and HKCU `UserGpuPreferences` High Performance assignment.
//! 4. NVIDIA shader heap check / 2048 MiB profile configuration.

use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_FEATURE_D3D12_OPTIONS12, D3D12_FEATURE_DATA_D3D12_OPTIONS12, D3D12CreateDevice,
    ID3D12Device, ID3D12Device10,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter1,
    IDXGIFactory4,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, REG_SZ, RegCloseKey, RegCreateKeyW, RegSetValueExW,
};
use windows::core::{IUnknown, Interface, PCWSTR};

use crate::actions::{self, ElevationOutcome, NvProfileAction};
use crate::detect::{self, GpuVendor, NvHeapStatus, RuntimeStatus};

#[derive(Debug, Clone)]
pub struct AdapterProbe {
    pub index: u32,
    pub name: String,
    pub vendor_id: u32,
    pub vram_mb: u64,
    pub software: bool,
    pub device_ok: bool,
    pub enhanced_barriers: bool,
    pub device10: bool,
}

#[derive(Debug, Clone)]
pub struct FixReport {
    pub unblocked_files: usize,
    pub missing_files: Vec<String>,
    pub adapters: Vec<AdapterProbe>,
    pub has_hardware_d3d12: bool,
    pub gpu_pref_applied: Vec<PathBuf>,
    pub gpu_pref_errors: Vec<String>,
    pub nv_heap: NvHeapStatus,
    pub nv_action_note: Option<String>,
}

fn to_wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

pub fn unblock_downloaded_files(dir: &Path) -> usize {
    let mut unblocked = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(entries) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !name.eq_ignore_ascii_case("cache")
                    && !name.eq_ignore_ascii_case("data")
                    && !name.eq_ignore_ascii_case("logs")
                {
                    stack.push(path);
                }
            } else if path.is_file() {
                let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
                if matches!(ext.to_ascii_lowercase().as_str(), "exe" | "dll" | "cmd" | "ps1") {
                    let mut ads = path.as_os_str().to_os_string();
                    ads.push(":Zone.Identifier");
                    let ads_path = PathBuf::from(ads);
                    if ads_path.exists() && fs::remove_file(&ads_path).is_ok() {
                        unblocked += 1;
                    }
                }
            }
        }
    }
    unblocked
}

pub fn probe_adapters() -> Result<Vec<AdapterProbe>, String> {
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
        .map_err(|e| format!("CreateDXGIFactory2 failed: {e}"))?;
    let mut out = Vec::new();
    let mut idx = 0u32;
    loop {
        let adapter: IDXGIAdapter1 = match unsafe { factory.EnumAdapters1(idx) } {
            Ok(a) => a,
            Err(_) => break,
        };
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            idx += 1;
            continue;
        };
        let end = desc
            .Description
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(desc.Description.len());
        let name = String::from_utf16_lossy(&desc.Description[..end])
            .trim()
            .to_owned();
        let software = (desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) != 0;

        let unk: IUnknown = adapter
            .cast()
            .map_err(|e| format!("cast IUnknown: {e}"))?;
        let mut device: Option<ID3D12Device> = None;
        let create_res = unsafe { D3D12CreateDevice(&unk, D3D_FEATURE_LEVEL_12_0, &mut device) };
        let (device_ok, enhanced_barriers, device10) = match (create_res, device) {
            (Ok(()), Some(dev)) => {
                let mut opts = D3D12_FEATURE_DATA_D3D12_OPTIONS12::default();
                let opts_ok = unsafe {
                    dev.CheckFeatureSupport(
                        D3D12_FEATURE_D3D12_OPTIONS12,
                        (&raw mut opts).cast(),
                        size_of_val(&opts) as u32,
                    )
                    .is_ok()
                };
                let eb = opts_ok && opts.EnhancedBarriersSupported.as_bool();
                let d10 = dev.cast::<ID3D12Device10>().is_ok();
                (true, eb, d10)
            }
            _ => (false, false, false),
        };

        out.push(AdapterProbe {
            index: idx,
            name,
            vendor_id: desc.VendorId,
            vram_mb: (desc.DedicatedVideoMemory as u64) >> 20,
            software,
            device_ok,
            enhanced_barriers,
            device10,
        });
        idx += 1;
    }
    Ok(out)
}

pub fn gpu_pref_value(high_perf: bool) -> &'static str {
    if high_perf {
        "GpuPreference=2;"
    } else {
        "GpuPreference=0;"
    }
}

/// Writes Windows per-app High Performance GPU preference (`GpuPreference=2;`) to HKCU.
pub fn set_high_performance_gpu(exe_path: &Path) -> Result<(), String> {
    let subkey = to_wide(OsStr::new(r"Software\Microsoft\DirectX\UserGpuPreferences"));
    let mut hkey = HKEY::default();
    let status = unsafe { RegCreateKeyW(HKEY_CURRENT_USER, PCWSTR(subkey.as_ptr()), &mut hkey) };
    if status != ERROR_SUCCESS {
        return Err(format!("RegCreateKeyW failed ({status:?})"));
    }

    let val_name = to_wide(exe_path.as_os_str());
    let val_data = to_wide(OsStr::new(gpu_pref_value(true)));
    let byte_slice: &[u8] = unsafe {
        std::slice::from_raw_parts(val_data.as_ptr().cast(), val_data.len() * size_of::<u16>())
    };
    let set_status =
        unsafe { RegSetValueExW(hkey, PCWSTR(val_name.as_ptr()), Some(0), REG_SZ, Some(byte_slice)) };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    if set_status != ERROR_SUCCESS {
        return Err(format!("RegSetValueExW failed ({set_status:?})"));
    }
    Ok(())
}

pub fn run_full_fix(
    launcher_dir: &Path,
    runtime: &RuntimeStatus,
    game_exe: Option<&Path>,
    apply_nv_if_needed: bool,
) -> FixReport {
    let unblocked_files = unblock_downloaded_files(launcher_dir);

    let mut missing_files = Vec::new();
    if runtime.larp_exe.is_none() {
        missing_files.push("bin\\larp.exe".to_owned());
    }
    if runtime.sdl3_dll.is_none() {
        missing_files.push("bin\\SDL3.dll".to_owned());
    }
    if runtime.d3d12_core_dll.is_none() {
        missing_files.push("bin\\D3D12\\D3D12Core.dll".to_owned());
    }
    if runtime.shader_replace_dir.is_none() {
        missing_files.push("bin\\shader-replace".to_owned());
    }

    let adapters = probe_adapters().unwrap_or_default();
    let hw_adapters: Vec<&AdapterProbe> = adapters.iter().filter(|a| !a.software).collect();
    let has_hardware_d3d12 = hw_adapters.iter().any(|a| a.device_ok);
    let has_nvidia = hw_adapters
        .iter()
        .any(|a| GpuVendor::from_vendor_id(a.vendor_id) == GpuVendor::Nvidia);

    let mut gpu_pref_applied = Vec::new();
    let mut gpu_pref_errors = Vec::new();
    for target in runtime.larp_exe.iter().map(PathBuf::as_path).chain(game_exe) {
        match set_high_performance_gpu(target) {
            Ok(()) => gpu_pref_applied.push(target.to_path_buf()),
            Err(e) => gpu_pref_errors.push(format!("{}: {e}", target.display())),
        }
    }

    let mut nv_heap = match runtime.larp_exe.as_deref() {
        Some(exe) if has_nvidia => detect::query_nv_heap(exe),
        Some(exe) if hw_adapters.is_empty() => detect::query_nv_heap(exe),
        Some(_) => NvHeapStatus::NotNvidia,
        None => NvHeapStatus::Unknown("larp.exe not found".to_owned()),
    };

    let mut nv_action_note = None;
    if apply_nv_if_needed
        && matches!(nv_heap, NvHeapStatus::Default512)
        && let Some(exe) = runtime.larp_exe.as_deref()
    {
        match actions::run_nv_profile_elevated(exe, NvProfileAction::SetMb(2048)) {
            Ok(ElevationOutcome::Success) => {
                nv_heap = detect::query_nv_heap(exe);
                nv_action_note = Some("Applied 2048 MiB NVIDIA shader heap.".to_owned());
            }
            Ok(ElevationOutcome::Cancelled) => {
                nv_action_note = Some("UAC prompt cancelled by user.".to_owned());
            }
            Err(e) => {
                nv_action_note = Some(format!("Failed to apply NVIDIA shader heap: {e:#}"));
            }
        }
    }

    FixReport {
        unblocked_files,
        missing_files,
        adapters,
        has_hardware_d3d12,
        gpu_pref_applied,
        gpu_pref_errors,
        nv_heap,
        nv_action_note,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_pref_strings_match_windows_dx_schema() {
        assert_eq!(gpu_pref_value(true), "GpuPreference=2;");
        assert_eq!(gpu_pref_value(false), "GpuPreference=0;");
    }
}
