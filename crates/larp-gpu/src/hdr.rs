use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::Interface;

static ENABLED: AtomicBool = AtomicBool::new(false);

/// The title queries HDR before the host window exists. Use the Windows
/// primary output, where the host creates its window.
pub fn negotiate() -> Option<[f32; 3]> {
    let nits = if std::env::var_os("LARP_NATIVE_HDR").is_some_and(|v| v == "1") {
        primary_hdr()
    } else {
        None
    };
    ENABLED.store(nits.is_some(), Ordering::Release);
    tracing::info!(enabled = nits.is_some(), luminance = ?nits, "native HDR negotiation");
    nits
}

pub(crate) fn enabled() -> bool {
    ENABLED.load(Ordering::Acquire)
}

fn primary_hdr() -> Option<[f32; 3]> {
    // SAFETY: plain enumeration and display descriptor queries.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
        for adapter in (0..).map_while(|i| factory.EnumAdapters1(i).ok()) {
            for output in (0..).map_while(|i| adapter.EnumOutputs(i).ok()) {
                let Ok(output) = output.cast::<IDXGIOutput6>() else {
                    continue;
                };
                let Ok(desc) = output.GetDesc1() else {
                    continue;
                };
                let bounds = desc.DesktopCoordinates;
                if !desc.AttachedToDesktop.as_bool() || bounds.left != 0 || bounds.top != 0 {
                    continue;
                }
                if desc.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 {
                    let max = if desc.MaxLuminance.is_finite() && desc.MaxLuminance > 0.0 {
                        desc.MaxLuminance
                    } else {
                        1000.0
                    };
                    let min = if desc.MinLuminance.is_finite() && desc.MinLuminance >= 0.0 {
                        desc.MinLuminance
                    } else {
                        0.01
                    };
                    let full = if desc.MaxFullFrameLuminance.is_finite()
                        && desc.MaxFullFrameLuminance > 0.0
                    {
                        desc.MaxFullFrameLuminance
                    } else {
                        max
                    };
                    return Some([min.min(max), max, full.min(max)]);
                }
            }
        }
    }
    None
}
