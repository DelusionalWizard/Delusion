//! MFG Unlocker: a third-party `winmm.dll` that makes NVIDIA's DLSS frame generation offer
//! itself (and its 3x/4x multi frame generation) on RTX cards the driver leaves it off for.
//! Not shipped: the launcher copies the player's own into `bin\mfg\winmm.dll`, and turns it on
//! with `mfg_unlocker = on` in options.ini (`launch.ps1` sets `LARP_MFG_UNLOCKER=1`). Loaded by
//! its full path here, before the host device and Streamline are made, which is when NGX asks
//! what the card can do. After DelusionFix's `mods.rs`. Whether it loaded, and the frame
//! generation that then runs, are said in the log and in the menu's frame generation line
//! (`larp_gpu::dlssfg::set_unlocker`).

use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;

/// `bin\mfg\winmm.dll`, or `LARP_MFG_UNLOCKER_DLL`.
fn dll() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("LARP_MFG_UNLOCKER_DLL").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(p));
    }
    Some(std::env::current_exe().ok()?.parent()?.join("mfg").join("winmm.dll"))
}

/// Loads it when `LARP_MFG_UNLOCKER=1`; call before anything makes a D3D12 device.
pub fn load() {
    if !std::env::var("LARP_MFG_UNLOCKER").is_ok_and(|v| matches!(v.trim(), "1" | "on")) {
        return;
    }
    let Some(path) = dll() else { return };
    if !path.is_file() {
        let why = format!("asked for, but {} is not there (the launcher's MFG Unlocker setting copies it)", path.display());
        tracing::warn!("MFG Unlocker: {why}");
        println!("mfg unlocker   {why}");
        larp_hle::modules::d3d12x::dlssfg::set_unlocker(r"MFG Unlocker: not loaded, no winmm.dll in bin\mfg".into());
        return;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: a NUL-terminated path; the module stays loaded for the run.
    let loaded = unsafe { windows::Win32::System::LibraryLoader::LoadLibraryW(windows::core::PCWSTR(wide.as_ptr())) };
    match loaded {
        Ok(_) => {
            tracing::info!(path = %path.display(), "MFG Unlocker: loaded before the device (its own menu: Backspace)");
            println!("mfg unlocker   loaded from {}", path.display());
            larp_hle::modules::d3d12x::dlssfg::set_unlocker("MFG Unlocker: loaded".into());
        }
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "MFG Unlocker: did not load; running without it");
            println!("mfg unlocker   did not load ({e}); running without it");
            larp_hle::modules::d3d12x::dlssfg::set_unlocker(format!("MFG Unlocker: did not load ({e})"));
        }
    }
}
