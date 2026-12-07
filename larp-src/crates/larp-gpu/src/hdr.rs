//! Live HDR presentation and monitor luminance / 实时 HDR 呈现与显示器亮度。
//! Native title HDR is selected at boot; live controls operate on the host's output.
//! 游戏原生 HDR 在启动时选择；运行中调节由宿主呈现处理，不改写游戏资源。

use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_OUTPUT_DESC1, IDXGIFactory1, IDXGIOutput6, IDXGISwapChain3};
use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTOPRIMARY};
use windows::core::Interface;

static HDR_ACTIVE: AtomicBool = AtomicBool::new(false);
// Encoding comes from the present-plane ABI, never from its 10-bit storage format.
// 编码由提交平面的 ABI 指定，不能通过十位存储格式猜测；启动画面可能仍是 SDR。
static SOURCE_PQ: AtomicBool = AtomicBool::new(false);
pub(crate) fn set_source_pq(pq: bool) { SOURCE_PQ.store(pq, Ordering::Relaxed); }
pub(crate) fn source_pq() -> bool { SOURCE_PQ.load(Ordering::Relaxed) }
static CONFIG_ENABLED: AtomicBool = AtomicBool::new(false);
static CONFIG_PEAK: AtomicU32 = AtomicU32::new(0);
static CONFIG_WHITE: AtomicU32 = AtomicU32::new(150);

// Atomic values are read at each composite, never frozen in OnceLock.
// 每次合成都读取原子值，不用 OnceLock 冻结可变设置；0 峰值表示自动。
pub fn configure_enabled(on: bool) { CONFIG_ENABLED.store(on, Ordering::Relaxed); }
pub fn configure_peak(nits: f32) { CONFIG_PEAK.store(if nits.is_finite() { nits.max(0.0) as u32 } else { 0 }, Ordering::Relaxed); }
pub fn configure_paper_white(nits: f32) { CONFIG_WHITE.store(if nits.is_finite() { nits.clamp(80.0,500.0) as u32 } else {150}, Ordering::Relaxed); }

pub fn hdr_enabled() -> bool { CONFIG_ENABLED.load(Ordering::Relaxed) }
pub fn hdr_active() -> bool { HDR_ACTIVE.load(Ordering::Relaxed) }
pub fn paper_white() -> f32 { CONFIG_WHITE.load(Ordering::Relaxed) as f32 }

/// Match the actual title window's monitor, not the first HDR display on another GPU.
/// 按游戏窗口所在显示器匹配，不再误选其他显卡上第一个 HDR 屏幕。
fn query_output() -> Option<DXGI_OUTPUT_DESC1> {
    // SAFETY: read-only Win32/DXGI queries; all COM objects live through each call.
    // 安全：只读查询 Win32/DXGI；COM 对象在调用期间保持有效。
    unsafe {
        let hwnd = crate::host::hdr_window().unwrap_or_default();
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY);
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut a = 0;
        while let Ok(adapter) = factory.EnumAdapters1(a) {
            a += 1;
            let mut o = 0;
            while let Ok(output) = adapter.EnumOutputs(o) {
                o += 1;
                let Ok(output6) = output.cast::<IDXGIOutput6>() else { continue };
                let Ok(d) = output6.GetDesc1() else { continue };
                if d.AttachedToDesktop.as_bool() && d.Monitor == monitor { return Some(d); }
            }
        }
        None
    }
}

/// Cache only expensive hardware queries, briefly; misses are retried too.
/// 仅短暂缓存昂贵的硬件查询；失败也会重试，切屏/Windows HDR 变化无需重启。
#[derive(Clone, Copy)]
struct Display { color_space: DXGI_COLOR_SPACE_TYPE, min: f32, peak: f32, full: f32 }
fn output_desc() -> Option<Display> {
    static CACHE: Mutex<Option<(Instant, Option<Display>)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at,d)) = &*cache && at.elapsed() < Duration::from_millis(500) { return *d; }
    let d = query_output().map(|d| Display { color_space:d.ColorSpace, min:d.MinLuminance, peak:d.MaxLuminance, full:d.MaxFullFrameLuminance });
    *cache = Some((Instant::now(),d));
    d
}

fn luminance(min: f32, max: f32, full: f32, override_peak: u32) -> [f32;3] {
    // Zero black is valid on OLED; do not replace valid display data by arbitrary defaults.
    // OLED 最低亮度为零是有效数据；仅无效值回退，并约束 min <= full <= peak。
    let peak = if override_peak > 0 { (override_peak as f32).clamp(200.0,10000.0) }
        else if max.is_finite() && max > 0.0 { max } else {1000.0};
    let min = if min.is_finite() && min >= 0.0 { min.min(peak) } else {0.0};
    let full = if full.is_finite() && full > 0.0 { full.clamp(min,peak) } else {peak};
    [min,peak,full]
}

pub fn display_info() -> Option<[f32;3]> {
    if !hdr_enabled() { return None; }
    let d = output_desc()?;
    if d.color_space != DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 { return None; }
    Some(luminance(d.min,d.peak,d.full,CONFIG_PEAK.load(Ordering::Relaxed)))
}

/// Peak is sent to the compositor every frame, not just the game's one-time HDR query.
/// 峰值每帧传入合成着色器，而非仅在游戏启动查询时回传。
pub fn peak_nits() -> f32 { display_info().map_or(1000.0, |d| d[1]) }
pub fn reference_peak() -> f32 {
    static PEAK: OnceLock<f32> = OnceLock::new();
    *PEAK.get_or_init(peak_nits)
}
pub fn status() -> String {
    match output_desc() {
        Some(d) => format!("Windows HDR {} | min {:.3}, peak {:.0}, full {:.0} nits | applied {:.0}",
            if d.color_space == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 {"ON"} else {"OFF"},
            d.min,d.peak,d.full,peak_nits()),
        None => "HDR display query unavailable / 无法查询当前屏幕".to_owned(),
    }
}

/// Present thread alone applies output colour space; retry failed requests next frame.
/// 仅呈现线程修改色彩空间；失败下一帧重试，不把请求成功误当作实际生效。
pub(crate) fn apply_swap_chain(chain: &IDXGISwapChain3, format: DXGI_FORMAT) {
    let want = display_info().is_some() && format == DXGI_FORMAT_R10G10B10A2_UNORM;
    let cs = if want {DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020} else {DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709};
    // SAFETY: live swap chain owned by the presenter.
    // 安全：呈现线程持有的有效交换链。
    let ok = unsafe { chain.SetColorSpace1(cs) }.is_ok();
    HDR_ACTIVE.store(want && ok, Ordering::Relaxed);
}

