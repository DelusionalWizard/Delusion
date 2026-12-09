//! `larp hardware`: the PC as the launcher's recommendation reads it, one `key = value`
//! line each (`launcher/src/recommend.rs` `Hardware::parse`). Nothing is started or
//! changed; a figure that can't be read is left out (or `none` for the GPU).
//!
//! The GPU is the one Windows ranks first for high performance, as larp itself will get
//! with the launcher's per-program GPU preference. `gpu.capable` is a D3D12 feature level
//! 12.0 device with enhanced barriers (what the layer needs); `gpu.integrated` is the
//! device's own unified-memory flag, not a guess from the name.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_FEATURE_ARCHITECTURE, D3D12_FEATURE_D3D12_OPTIONS12, D3D12_FEATURE_DATA_ARCHITECTURE,
    D3D12_FEATURE_DATA_D3D12_OPTIONS12, D3D12CreateDevice, ID3D12Device,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_CREATE_FACTORY_FLAGS, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
    IDXGIAdapter1, IDXGIFactory6, IDXGIOutput6,
};
use windows::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
use windows::Win32::Storage::FileSystem::{
    BusTypeNvme, CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery,
    STORAGE_DEVICE_DESCRIPTOR, STORAGE_PROPERTY_QUERY, StorageDeviceProperty, StorageDeviceSeekPenaltyProperty,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::core::{Interface, PCWSTR, w};

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn text(chars: &[u16]) -> String {
    let end = chars.iter().position(|&c| c == 0).unwrap_or(chars.len());
    String::from_utf16_lossy(&chars[..end]).trim().to_owned()
}

fn cpu_name() -> Option<String> {
    let mut buf = [0u16; 128];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: a sized buffer and its size in bytes.
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0"),
            w!("ProcessorNameString"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    r.is_ok().then(|| text(&buf)).filter(|s| !s.is_empty())
}

fn ram_mb() -> Option<u64> {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: a structure with its length set.
    unsafe { GlobalMemoryStatusEx(&mut m) }.ok()?;
    Some(m.ullTotalPhys >> 20)
}

struct Gpu {
    name: String,
    vendor: u32,
    vram_mb: u64,
    integrated: bool,
    capable: bool,
}

fn gpu(factory: &IDXGIFactory6) -> Option<Gpu> {
    for i in 0.. {
        // SAFETY: enumeration ends with an error.
        let adapter: IDXGIAdapter1 = unsafe { factory.EnumAdapterByGpuPreference(i, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE) }.ok()?;
        // SAFETY: a plain query.
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else { continue };
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        let mut g = Gpu {
            name: text(&desc.Description),
            vendor: desc.VendorId,
            vram_mb: (desc.DedicatedVideoMemory as u64) >> 20,
            integrated: false,
            capable: false,
        };
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: a device for this adapter, dropped at the end of the call.
        if unsafe { D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device) }.is_ok()
            && let Some(d) = device
        {
            let mut arch = D3D12_FEATURE_DATA_ARCHITECTURE::default();
            let mut o12 = D3D12_FEATURE_DATA_D3D12_OPTIONS12::default();
            // SAFETY: each structure with its size.
            unsafe {
                if d.CheckFeatureSupport(D3D12_FEATURE_ARCHITECTURE, (&raw mut arch).cast(), size_of_val(&arch) as u32).is_ok() {
                    g.integrated = arch.UMA.as_bool();
                }
                g.capable = d
                    .CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS12, (&raw mut o12).cast(), size_of_val(&o12) as u32)
                    .is_ok()
                    && o12.EnhancedBarriersSupported.as_bool();
            }
        }
        return Some(g);
    }
    None
}

/// Whether the main display (the one at the desktop's origin) is in HDR now.
fn primary_hdr(factory: &IDXGIFactory6) -> bool {
    for a in 0.. {
        // SAFETY: enumeration ends with an error.
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(a) }) else { break };
        for o in 0.. {
            // SAFETY: as above.
            let Ok(output) = (unsafe { adapter.EnumOutputs(o) }) else { break };
            let Ok(output) = output.cast::<IDXGIOutput6>() else { continue };
            // SAFETY: a plain query.
            let Ok(d) = (unsafe { output.GetDesc1() }) else { continue };
            if d.AttachedToDesktop.as_bool() && d.DesktopCoordinates.left == 0 && d.DesktopCoordinates.top == 0 {
                return d.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
            }
        }
    }
    false
}

fn display_mode() -> Option<(u32, u32, u32)> {
    let mut m = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    // SAFETY: the main display's current mode into a sized structure.
    unsafe { EnumDisplaySettingsW(PCWSTR::null(), ENUM_CURRENT_SETTINGS, &mut m) }.as_bool().then_some((
        m.dmPelsWidth,
        m.dmPelsHeight,
        m.dmDisplayFrequency.max(1),
    ))
}

/// A laptop (a battery is fitted) and whether it runs on it now.
fn power() -> Option<(bool, bool)> {
    let mut s = SYSTEM_POWER_STATUS::default();
    // SAFETY: a plain query.
    unsafe { GetSystemPowerStatus(&mut s) }.ok()?;
    let battery = s.BatteryFlag != 128 && s.BatteryFlag != 255;
    Some((battery, battery && s.ACLineStatus == 0))
}

fn query<T: Default>(volume: HANDLE, property: windows::Win32::System::Ioctl::STORAGE_PROPERTY_ID) -> Option<T> {
    let q = STORAGE_PROPERTY_QUERY { PropertyId: property, QueryType: PropertyStandardQuery, ..Default::default() };
    let mut out = T::default();
    let mut got = 0u32;
    // SAFETY: the query and the answer's structure, each with its size.
    unsafe {
        DeviceIoControl(
            volume,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&raw const q).cast()),
            size_of_val(&q) as u32,
            Some((&raw mut out).cast()),
            size_of::<T>() as u32,
            Some(&mut got),
            None,
        )
    }
    .ok()?;
    Some(out)
}

/// `nvme`, `ssd` or `hdd` for the drive `path` is on.
fn storage(path: &Path) -> Option<&'static str> {
    let s = path.to_str()?;
    let letter = s.chars().next().filter(|c| c.is_ascii_alphabetic() && s[1..].starts_with(':'))?;
    let device = wide(OsStr::new(&format!(r"\\.\{letter}:")));
    // SAFETY: no access asked for (no administrator rights needed), closed below.
    let volume = unsafe {
        CreateFileW(
            PCWSTR(device.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    }
    .ok()?;
    let seek = query::<DEVICE_SEEK_PENALTY_DESCRIPTOR>(volume, StorageDeviceSeekPenaltyProperty);
    let bus = query::<STORAGE_DEVICE_DESCRIPTOR>(volume, StorageDeviceProperty).map(|d| d.BusType);
    // SAFETY: the handle opened above.
    let _ = unsafe { CloseHandle(volume) };
    Some(if bus == Some(BusTypeNvme) {
        "nvme"
    } else if seek?.IncursSeekPenalty.into() {
        "hdd"
    } else {
        "ssd"
    })
}

pub fn run(path: Option<&Path>) -> anyhow::Result<()> {
    if let Some(n) = cpu_name() {
        println!("cpu.name = {n}");
    }
    println!("cpu.threads = {}", std::thread::available_parallelism().map_or(0, |n| n.get()));
    if let Some(m) = ram_mb() {
        println!("ram.mb = {m}");
    }
    // SAFETY: plain factory creation.
    let factory: Option<IDXGIFactory6> = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }.ok();
    match factory.as_ref().and_then(gpu) {
        Some(g) => {
            println!("gpu.name = {}", g.name);
            println!("gpu.vendor = {:#06x}", g.vendor);
            println!("gpu.vram_mb = {}", g.vram_mb);
            println!("gpu.integrated = {}", g.integrated);
            println!("gpu.capable = {}", g.capable);
        }
        None => println!("gpu.name = none"),
    }
    if let Some((w, h, hz)) = display_mode() {
        println!("display.current = {w}x{h}@{hz}");
    }
    println!("display.hdr = {}", factory.as_ref().is_some_and(primary_hdr));
    if let Some((laptop, on_battery)) = power() {
        println!("power.laptop = {laptop}");
        println!("power.on_battery = {on_battery}");
    }
    let here = std::env::current_exe().unwrap_or_default();
    if let Some(s) = storage(path.unwrap_or(&here)) {
        println!("storage.game = {s}");
    }
    Ok(())
}
