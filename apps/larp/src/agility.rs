//! Microsoft's Agility SDK runtime for the host device.
//!
//! The D3D12 loader reads two data exports of the program,
//! `D3D12SDKVersion` and `D3D12SDKPath`, and loads that version's
//! `D3D12Core.dll` (and `d3d12SDKLayers.dll`, the debug layer of the same
//! version) from the path, relative to the program, in place of the
//! system's. `build.rs` exports them. The layer needs it for buffer views
//! by byte offset (`larp_gpu` `byteviews`): the system's runtime of
//! Windows 11 24H2 has no `ID3D12Device15`.
//!
//! With the exports and no such folder the loader makes no device, so the
//! two files (the package `Microsoft.Direct3D.D3D12` on nuget.org, its
//! `build/native/bin/x64`; both redistributable) go into `D3D12\` beside
//! `larp.exe`. vkd3d-proton reads neither export.

/// The version of the runtime in `D3D12\` (`D3D12_SDK_VERSION` of package
/// 1.620.2).
#[unsafe(no_mangle)]
#[used]
pub static D3D12SDKVersion: u32 = 620;

/// A pointer to a constant string, as the export is declared in C
/// (`const char*`).
#[repr(transparent)]
pub struct Path(*const u8);
// SAFETY: it points to a constant.
unsafe impl Sync for Path {}

#[unsafe(no_mangle)]
#[used]
pub static D3D12SDKPath: Path = Path(c".\\D3D12\\".as_ptr().cast());

/// Hybrid-graphics laptops (an integrated and a discrete GPU): NVIDIA's
/// Optimus and AMD's switchable graphics read these exports of the program
/// and give it the discrete GPU. Every host device the layer makes is made
/// on the default adapter (`D3D12CreateDevice` with none), which on such a
/// laptop is otherwise the integrated GPU unless the user set Windows'
/// graphics preference for the program by hand. `build.rs` exports them; a
/// desktop with one card is unchanged.
#[unsafe(no_mangle)]
#[used]
pub static NvOptimusEnablement: u32 = 1;

#[unsafe(no_mangle)]
#[used]
pub static AmdPowerXpressRequestHighPerformance: u32 = 1;
