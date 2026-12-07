//! The host card's maker, and what the layer does differently by it
//! (`docs/vendor-support.md`). Decided once, when the host device is made
//! ([`at_device`], before Streamline and before the first translation):
//!
//! - NVIDIA only: DLSS, DLSS Ray Reconstruction, DLSS frame generation,
//!   Streamline, Reflex and the driver profile ([`nvidia_only`]). On another
//!   card the upscaler and the frame generator fall back to AMD's FSR
//!   (`crate::dlss`, `crate::dlssfg`), whatever the settings say.
//! - Wave size: the console's wave64 compute programs run as they are on a
//!   card whose waves reach 64 lanes (AMD), in 32-lane forms elsewhere
//!   (NVIDIA, Intel). `LARP_HOST_MAX_WAVE=32` asks for the 32-lane forms on
//!   AMD too, for comparing ([`effective_max_wave`]).
//! - AMD only: the translator's switches for AMD's shader compiler
//!   (`larp_shader::emit::set_host_vendor`).
//!
//! Under Wine the card's maker is what vkd3d-proton says, which may hide an
//! NVIDIA card as AMD's: there [`nvidia_only`] lets everything be tried, as
//! before, and the translator's AMD switches stay off.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::Interface;

pub const NVIDIA: u32 = 0x10DE;
pub const AMD: u32 = 0x1002;
pub const INTEL: u32 = 0x8086;

/// Detected NVIDIA GeForce RTX generation, used to match the right
/// high-multiplier frame generation unlocker package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NvidiaSeries {
    Rtx20,
    Rtx30,
    Rtx40,
    Rtx50,
    Other,
}

impl NvidiaSeries {
    /// Machine-readable series identifier passed to `mfg_unlocker.ps1` and
    /// used as the subdirectory name under `bin\mfg\`.
    pub fn tag(self) -> &'static str {
        match self {
            NvidiaSeries::Rtx20 => "rtx20",
            NvidiaSeries::Rtx30 => "rtx30",
            NvidiaSeries::Rtx40 => "rtx40",
            NvidiaSeries::Rtx50 => "rtx50",
            NvidiaSeries::Other => "other",
        }
    }

    /// Short human-readable label for the UI.
    pub fn display_name(self) -> &'static str {
        match self {
            NvidiaSeries::Rtx20 => "RTX 20",
            NvidiaSeries::Rtx30 => "RTX 30",
            NvidiaSeries::Rtx40 => "RTX 40",
            NvidiaSeries::Rtx50 => "RTX 50",
            NvidiaSeries::Other => "NVIDIA",
        }
    }

    /// Whether this generation needs a third-party unlocker for high-multiplier
    /// DLSS Frame Generation / MFG (RTX 20, RTX 30, and RTX 40).
    pub fn supports_mfg_unlocker(self) -> bool {
        matches!(self, NvidiaSeries::Rtx20 | NvidiaSeries::Rtx30 | NvidiaSeries::Rtx40 | NvidiaSeries::Rtx50)
    }

    /// The DLL filename loaded for this generation's unlock package.
    pub fn unlocker_dll(self) -> Option<&'static str> {
        match self {
            NvidiaSeries::Rtx40 | NvidiaSeries::Rtx50 => Some("winmm.dll"),
            NvidiaSeries::Rtx30 | NvidiaSeries::Rtx20 => Some("version.dll"),
            NvidiaSeries::Other => None,
        }
    }

    /// The upstream unlocker package name matched to this generation.
    pub fn package_name(self) -> Option<&'static str> {
        match self {
            NvidiaSeries::Rtx40 | NvidiaSeries::Rtx50 => Some("MFG-Unlocker v1.7.3"),
            NvidiaSeries::Rtx30 | NvidiaSeries::Rtx20 => Some("dlssg_for_sm86 v0.4.3-bugfix2"),
            NvidiaSeries::Other => None,
        }
    }
}

/// The host card's PCI vendor id; 0 until the device is made or where it
/// cannot be asked.
static VENDOR: AtomicU32 = AtomicU32::new(0);
/// The host card's PCI device id; 0 until the device is made.
static DEVICE_ID: AtomicU32 = AtomicU32::new(0);
/// The host card's DXGI adapter description string.
static CARD_NAME: OnceLock<String> = OnceLock::new();
/// The line [`at_device`] wrote.
static LINE: OnceLock<String> = OnceLock::new();

/// The maker's name for vendor id `id`.
pub fn name(id: u32) -> &'static str {
    match id {
        NVIDIA => "NVIDIA",
        AMD => "AMD",
        INTEL => "Intel",
        0x1414 => "Microsoft (software)",
        0 => "unknown",
        _ => "other",
    }
}

/// The host card's PCI vendor id (0: not known).
pub fn vendor() -> u32 {
    VENDOR.load(Relaxed)
}

/// The host card's PCI device id (0: not known).
pub fn device_id() -> u32 {
    DEVICE_ID.load(Relaxed)
}

/// The host card's DXGI description (e.g. `"NVIDIA GeForce RTX 4060 Laptop GPU"`).
pub fn card_name() -> Option<&'static str> {
    CARD_NAME.get().map(String::as_str)
}

/// Classifies an adapter into an [`NvidiaSeries`] using its PCI vendor id,
/// device id, and adapter description string.
pub fn detect_nvidia_series(vendor: u32, device_id: u32, card_name: &str) -> Option<NvidiaSeries> {
    let lower = card_name.to_ascii_lowercase();
    let looks_nvidia = vendor == NVIDIA || (vendor == 0 && (lower.contains("nvidia") || lower.contains("rtx") || lower.contains("geforce")));
    if !looks_nvidia {
        return None;
    }

    // Check explicit Ada workstation naming before RTX 20xx matching (e.g. "RTX 2000 Ada").
    if lower.contains("ada") {
        return Some(NvidiaSeries::Rtx40);
    }

    // Parse GeForce RTX 50xx / 40xx / 30xx / 20xx model numbers from the adapter name.
    if let Some(after) = lower.split("rtx").nth(1) {
        let token = after.trim_start_matches([' ', '-', '_']);
        if let Some(series) = match_rtx_token(token) {
            return Some(series);
        }
    }

    if lower.contains("titan rtx") || lower.contains("quadro rtx") {
        return Some(NvidiaSeries::Rtx20);
    }

    // Fallback to NVIDIA PCI device ID ranges by architecture.
    let by_id = match device_id {
        0x2B00..=0x2FFF => NvidiaSeries::Rtx50,
        0x2600..=0x28FF => NvidiaSeries::Rtx40,
        0x2200..=0x25FF => NvidiaSeries::Rtx30,
        0x1E00..=0x1FFF | 0x2100..=0x21FF => NvidiaSeries::Rtx20,
        _ => NvidiaSeries::Other,
    };
    Some(by_id)
}

fn match_rtx_token(token: &str) -> Option<NvidiaSeries> {
    // Workstation Ampere: "RTX A2000", "RTX A4000", "RTX A6000", etc.
    if let Some(rest) = token.strip_prefix('a')
        && rest.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        return Some(NvidiaSeries::Rtx30);
    }
    let digits: String = token.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.len() == 4 {
        if digits.starts_with("50") {
            return Some(NvidiaSeries::Rtx50);
        }
        if digits.starts_with("40") {
            return Some(NvidiaSeries::Rtx40);
        }
        if digits.starts_with("30") {
            return Some(NvidiaSeries::Rtx30);
        }
        if digits.starts_with("20") {
            return Some(NvidiaSeries::Rtx20);
        }
    }
    None
}

/// The detected NVIDIA RTX generation of the active host GPU, if NVIDIA.
pub fn nvidia_series() -> Option<NvidiaSeries> {
    detect_nvidia_series(vendor(), device_id(), card_name().unwrap_or(""))
}

/// Ok where NVIDIA's features may be tried: an NVIDIA card, a card not
/// known, or any card under Wine (module comment); else why not.
pub(crate) fn nvidia_only() -> Result<(), String> {
    nvidia_only_for(vendor(), crate::host::on_wine())
}

fn nvidia_only_for(vendor: u32, wine: bool) -> Result<(), String> {
    if wine || vendor == 0 || vendor == NVIDIA {
        Ok(())
    } else {
        Err(format!("the host card is {}'s, not NVIDIA's", name(vendor)))
    }
}

/// The widest wave the translations are made for: the card's own
/// `WaveLaneCountMax`, or what `LARP_HOST_MAX_WAVE` asks where the card can
/// run it (a power of two within its range; 32 on AMD gives the 32-lane
/// forms NVIDIA and Intel get).
fn effective_max_wave(min: u32, max: u32, asked: Option<&str>) -> u32 {
    asked
        .and_then(|v| v.trim().parse::<u32>().ok())
        .filter(|&w| w.is_power_of_two() && (min..=max).contains(&w))
        .unwrap_or(max)
}

/// The driver's version as its maker shows it: NVIDIA's as `572.42`,
/// others' as Windows' four numbers.
fn driver_text(vendor: u32, umd: u64) -> String {
    let [a, b, c, d] = [48, 32, 16, 0].map(|s| (umd >> s) as u16);
    if vendor == NVIDIA {
        let n = u32::from(c % 10) * 10_000 + u32::from(d);
        format!("{}.{:02}", n / 100, n % 100)
    } else {
        format!("{a}.{b}.{c}.{d}")
    }
}

/// What the layer does differently on a card of `vendor`, for the line.
fn plan(vendor: u32, native_wave64: bool) -> String {
    let nvidia = vendor == NVIDIA || vendor == 0;
    let mut said = vec![if nvidia {
        "upscaler DLSS where the driver has it, else FSR; DLSS-RR, DLSS-FG, Reflex, driver profile where present"
    } else {
        "upscaler and frame generation FSR (DLSS, DLSS-RR, DLSS-FG, Streamline, Reflex, driver profile: NVIDIA only)"
    }];
    said.push(if native_wave64 { "console wave64 compute at wave64" } else { "console wave64 compute in 32-lane forms" });
    if vendor == AMD {
        said.push("AMD shader switches on unless 0 (LARP_LOOP_EXIT, LARP_JOIN_EDGES, LARP_MAD64_CARRY_DWORDS, LARP_BVH_FENCES)");
    }
    said.join("; ")
}

/// The host device is made: finds its card's maker and features, tells the
/// translator its vendor and wave size, and says it all in one line (the
/// log, and [`line`] for the start's output).
pub(crate) fn at_device(device: &ID3D12Device) {
    // SAFETY: plain factory and adapter queries.
    let adapter = unsafe {
        CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0))
            .and_then(|f| f.EnumAdapterByLuid::<IDXGIAdapter1>(device.GetAdapterLuid()))
            .ok()
    };
    // SAFETY: as above.
    let desc = adapter.as_ref().and_then(|a| unsafe { a.GetDesc1() }.ok()).unwrap_or_default();
    // SAFETY: the driver package version (as `host::windows_pipeline_identity` asks it).
    let umd = adapter.as_ref().and_then(|a| unsafe { a.CheckInterfaceSupport(&IDXGIDevice::IID) }.ok()).unwrap_or(0) as u64;
    VENDOR.store(desc.VendorId, Relaxed);
    DEVICE_ID.store(desc.DeviceId, Relaxed);
    larp_shader::emit::set_host_vendor(desc.VendorId);

    // The features, from the one query of `crate::hostcaps` (less what LARP_PRETEND_GPU hides).
    let caps = crate::hostcaps::of(device);
    let asked = std::env::var("LARP_HOST_MAX_WAVE").ok();
    let wave = effective_max_wave(caps.waves.0, caps.waves.1, asked.as_deref());
    larp_shader::emit::set_host_max_wave(wave);
    // The narrowest wave: where every wave has one size, the retry after a refusal leaves the
    // wave-size pin out (`crate::pipeline::host`).
    larp_shader::emit::set_host_min_wave(caps.waves.0);
    let card = String::from_utf16_lossy(&desc.Description).trim_end_matches('\0').to_owned();
    let _ = CARD_NAME.set(card.clone());
    let sm = caps.shader_model;
    let line = format!(
        "{} {card} (vendor {:#06x}, device {:#06x}), driver {}; SM {}.{}, waves {}-{} lanes{}, mesh shaders {}, ray \
         tracing tier {}.{}, int64 ops {}, GPU upload heaps (ReBAR) {}, {} MiB own memory; {}",
        name(desc.VendorId),
        desc.VendorId,
        desc.DeviceId,
        driver_text(desc.VendorId, umd),
        sm >> 4,
        sm & 0xf,
        caps.waves.0,
        caps.waves.1,
        if wave == caps.waves.1 { String::new() } else { format!(" (made for {wave}: LARP_HOST_MAX_WAVE)") },
        if caps.mesh { "yes" } else { "no" },
        caps.rt_tier / 10,
        caps.rt_tier % 10,
        if caps.int64 { "yes" } else { "no" },
        if caps.upload_heaps { "yes" } else { "no" },
        desc.DedicatedVideoMemory >> 20,
        plan(desc.VendorId, wave >= 64),
    );
    let missing = caps.missing();
    let line = if missing.is_empty() {
        format!("{line}; has every device feature the translations use")
    } else {
        format!("{line}; lacks {}", missing.join(", "))
    };
    tracing::info!("host GPU: {line}");
    caps.warn_missing();
    let _ = LINE.set(line);
}

/// The host card's line (module comment), making the host device first;
/// `None` without one.
pub fn line() -> Option<&'static str> {
    crate::host::host()?;
    LINE.get().map(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nvidia_features_only_on_nvidia_or_unknown_or_wine() {
        assert!(nvidia_only_for(NVIDIA, false).is_ok());
        assert!(nvidia_only_for(0, false).is_ok());
        assert!(nvidia_only_for(AMD, true).is_ok());
        assert_eq!(nvidia_only_for(AMD, false).unwrap_err(), "the host card is AMD's, not NVIDIA's");
        assert!(nvidia_only_for(INTEL, false).is_err());
    }

    #[test]
    fn the_wave_override_takes_what_the_card_runs() {
        // AMD RDNA: 32..64; NVIDIA 32..32; Intel Arc 8..32 (or 16..32).
        assert_eq!(effective_max_wave(32, 64, None), 64);
        assert_eq!(effective_max_wave(32, 64, Some(" 32 ")), 32);
        assert_eq!(effective_max_wave(32, 32, Some("64")), 32);
        assert_eq!(effective_max_wave(8, 32, Some("16")), 16);
        assert_eq!(effective_max_wave(32, 64, Some("48")), 64);
        assert_eq!(effective_max_wave(32, 64, Some("x")), 64);
    }

    #[test]
    fn driver_versions_read_as_their_maker_shows_them() {
        let umd = |a: u64, b: u64, c: u64, d: u64| a << 48 | b << 32 | c << 16 | d;
        assert_eq!(driver_text(NVIDIA, umd(32, 0, 15, 7242)), "572.42");
        assert_eq!(driver_text(NVIDIA, umd(32, 0, 16, 1742)), "617.42");
        assert_eq!(driver_text(AMD, umd(32, 0, 21025, 1)), "32.0.21025.1");
    }

    #[test]
    fn the_plan_names_the_vendors_paths() {
        assert!(plan(NVIDIA, false).starts_with("upscaler DLSS"));
        assert!(plan(NVIDIA, false).contains("32-lane forms"));
        let amd = plan(AMD, true);
        assert!(amd.contains("FSR") && amd.contains("at wave64") && amd.contains("LARP_LOOP_EXIT"));
        let intel = plan(INTEL, false);
        assert!(intel.contains("NVIDIA only") && !intel.contains("LARP_LOOP_EXIT"));
    }

    #[test]
    fn detects_nvidia_rtx_series_by_name_and_device_id() {
        assert_eq!(detect_nvidia_series(NVIDIA, 0x28E0, "NVIDIA GeForce RTX 4060 Laptop GPU"), Some(NvidiaSeries::Rtx40));
        assert_eq!(detect_nvidia_series(NVIDIA, 0x2684, "NVIDIA GeForce RTX 4090"), Some(NvidiaSeries::Rtx40));
        assert_eq!(detect_nvidia_series(NVIDIA, 0x28B8, "NVIDIA RTX 2000 Ada Generation"), Some(NvidiaSeries::Rtx40));
        assert_eq!(detect_nvidia_series(NVIDIA, 0x2489, "NVIDIA GeForce RTX 3060 Ti"), Some(NvidiaSeries::Rtx30));
        assert_eq!(detect_nvidia_series(NVIDIA, 0x2507, "NVIDIA GeForce RTX 3050"), Some(NvidiaSeries::Rtx30));
        assert_eq!(detect_nvidia_series(NVIDIA, 0x2531, "NVIDIA RTX A2000"), Some(NvidiaSeries::Rtx30));
        assert_eq!(detect_nvidia_series(NVIDIA, 0x1E07, "NVIDIA GeForce RTX 2080 Ti"), Some(NvidiaSeries::Rtx20));
        assert_eq!(detect_nvidia_series(NVIDIA, 0x1F08, "NVIDIA GeForce RTX 2060"), Some(NvidiaSeries::Rtx20));
        assert_eq!(detect_nvidia_series(NVIDIA, 0x1E02, "NVIDIA TITAN RTX"), Some(NvidiaSeries::Rtx20));
        assert_eq!(detect_nvidia_series(NVIDIA, 0x2B85, "NVIDIA GeForce RTX 5090"), Some(NvidiaSeries::Rtx50));
        // PCI device ID fallback when name is generic
        assert_eq!(detect_nvidia_series(NVIDIA, 0x2704, "NVIDIA Graphics Device"), Some(NvidiaSeries::Rtx40));
        assert_eq!(detect_nvidia_series(NVIDIA, 0x2206, "NVIDIA Graphics Device"), Some(NvidiaSeries::Rtx30));
        assert_eq!(detect_nvidia_series(NVIDIA, 0x1E84, "NVIDIA Graphics Device"), Some(NvidiaSeries::Rtx20));
        // Non-NVIDIA GPUs
        assert_eq!(detect_nvidia_series(AMD, 0x744C, "AMD Radeon RX 7900 XTX"), None);
        assert_eq!(detect_nvidia_series(INTEL, 0x56A0, "Intel(R) Arc(TM) A770 Graphics"), None);
    }
}
