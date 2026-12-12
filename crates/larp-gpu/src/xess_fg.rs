//! Optional Intel XeSS-FG 3.0.2 presentation backend. This session owns
//! its proxy for the life of the host window.
use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::sync::{Mutex, OnceLock};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::{Direct3D12::*, Dxgi::*};
use windows::core::{GUID, Interface};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW,
};

type Ptr = *mut c_void;
type Create = unsafe extern "C" fn(Ptr, *mut Ptr) -> i32;
type Set = unsafe extern "C" fn(Ptr, u32) -> i32;
type Destroy = unsafe extern "C" fn(Ptr) -> i32;

#[repr(C)]
struct Init {
    original: Ptr,
    flags: u32,
    max_generated: u32,
    creation_node: u32,
    visible_node: u32,
    buffer_heap: Ptr,
    buffer_offset: u64,
    texture_heap: Ptr,
    texture_offset: u64,
    pipeline_library: Ptr,
    ui_mode: u32,
}

#[repr(C)]
pub(crate) struct Constants {
    pub view: [[f32; 4]; 4],
    pub projection: [[f32; 4]; 4],
    pub jitter: [f32; 2],
    pub motion_scale: [f32; 2],
    pub reset: u32,
    pub frame_ms: f32,
}

#[repr(C)]
struct Resource {
    kind: u32,
    validity: u32,
    origin: [u32; 2],
    size: [u32; 2],
    texture: Ptr,
    state: i32,
}

#[repr(C)]
#[derive(Default)]
struct Status {
    presented: u32,
    result: i32,
    enabled: u32,
}

const _: () = assert!(
    size_of::<Init>() == 72 && size_of::<Constants>() == 152 && size_of::<Resource>() == 40
);

struct Api {
    create: Create,
    destroy: Destroy,
    init: unsafe extern "C" fn(
        Ptr,
        HWND,
        *const DXGI_SWAP_CHAIN_DESC1,
        Ptr,
        Ptr,
        Ptr,
        *const Init,
    ) -> i32,
    proxy: unsafe extern "C" fn(Ptr, *const GUID, *mut Ptr) -> i32,
    constants: unsafe extern "C" fn(Ptr, u32, *const Constants) -> i32,
    tag: unsafe extern "C" fn(Ptr, Ptr, u32, *const Resource) -> i32,
    enable: Set,
    set_id: Set,
    status: unsafe extern "C" fn(Ptr, *mut Status) -> i32,
    link_latency: unsafe extern "C" fn(Ptr, Ptr) -> i32,
    latency_create: Create,
    latency_destroy: Destroy,
    latency_mode: unsafe extern "C" fn(Ptr, *const [u32; 2]) -> i32,
    sleep: Set,
    marker: unsafe extern "C" fn(Ptr, u32, u32) -> i32,
}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| {
        let dir = std::env::var_os("LARP_XESS_PATH")
            .map(std::path::PathBuf::from)
            .or_else(|| Some(std::env::current_exe().ok()?.parent()?.join("xess")))?;
        let dir = dir.canonicalize().ok()?;
        let load = |name: &str| {
            let wide: Vec<_> = dir
                .join(name)
                .as_os_str()
                .encode_wide()
                .chain([0])
                .collect();
            unsafe {
                LoadLibraryExW(
                    wide.as_ptr(),
                    std::ptr::null_mut(),
                    LOAD_WITH_ALTERED_SEARCH_PATH,
                )
            }
        };
        let latency = load("libxell.dll");
        let fg = load("libxess_fg.dll");
        if latency.is_null() || fg.is_null() {
            return None;
        }
        // SAFETY: ABI signatures from the pinned Intel runtime. The DLLs
        // stay loaded until process exit.
        macro_rules! bind {
            ($module:expr, $name:literal) => {
                unsafe {
                    std::mem::transmute(GetProcAddress($module, concat!($name, "\0").as_ptr())?)
                }
            };
        }
        Some(Api {
            create: bind!(fg, "xefgSwapChainD3D12CreateContext"),
            destroy: bind!(fg, "xefgSwapChainDestroy"),
            init: bind!(fg, "xefgSwapChainD3D12InitFromSwapChainDesc"),
            proxy: bind!(fg, "xefgSwapChainD3D12GetSwapChainPtr"),
            constants: bind!(fg, "xefgSwapChainTagFrameConstants"),
            tag: bind!(fg, "xefgSwapChainD3D12TagFrameResource"),
            enable: bind!(fg, "xefgSwapChainSetEnabled"),
            set_id: bind!(fg, "xefgSwapChainSetPresentId"),
            status: bind!(fg, "xefgSwapChainGetLastPresentStatus"),
            link_latency: bind!(fg, "xefgSwapChainSetLatencyReduction"),
            latency_create: bind!(latency, "xellD3D12CreateContext"),
            latency_destroy: bind!(latency, "xellDestroyContext"),
            latency_mode: bind!(latency, "xellSetSleepMode"),
            sleep: bind!(latency, "xellSleep"),
            marker: bind!(latency, "xellAddMarkerData"),
        })
    })
    .as_ref()
}

struct State {
    context: usize,
    latency: usize,
    enabled: bool,
    discontinuity: bool,
}
static STATE: OnceLock<Mutex<State>> = OnceLock::new();

pub(crate) fn requested() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    *ASKED.get_or_init(|| std::env::var_os("LARP_XESS_FG").is_some_and(|v| v == "1"))
}

pub(crate) fn active() -> bool {
    STATE.get().is_some()
}

pub(crate) fn create_swap_chain(
    device: &ID3D12Device,
    queue: &ID3D12CommandQueue,
    factory: &IDXGIFactory2,
    hwnd: HWND,
    desc: &DXGI_SWAP_CHAIN_DESC1,
) -> Option<IDXGISwapChain3> {
    if !requested() || crate::hdr::enabled() || STATE.get().is_some() {
        return None;
    }
    let Some(api) = api() else {
        tracing::warn!(
            "XeSS FG: required Intel 3.0.2 runtime exports unavailable; using ordinary presentation"
        );
        return None;
    };
    let mut context = std::ptr::null_mut();
    let mut latency = std::ptr::null_mut();
    let created = unsafe { (api.create)(device.as_raw(), &mut context) };
    if created != 0 || context.is_null() {
        tracing::warn!(created, "XeSS FG: device rejected context");
        return None;
    }
    let result = (|| -> Result<IDXGISwapChain3, (&'static str, i32)> {
        let check = |stage, code| {
            if code == 0 {
                Ok(())
            } else {
                Err((stage, code))
            }
        };
        unsafe {
            check(
                "create XeLL",
                (api.latency_create)(device.as_raw(), &mut latency),
            )?;
            check("enable XeLL", (api.latency_mode)(latency, &[0, 1]))?;
            let params = Init {
                original: std::ptr::null_mut(),
                flags: 1,
                max_generated: 1,
                creation_node: 0,
                visible_node: 0,
                buffer_heap: std::ptr::null_mut(),
                buffer_offset: 0,
                texture_heap: std::ptr::null_mut(),
                texture_offset: 0,
                pipeline_library: std::ptr::null_mut(),
                ui_mode: 4,
            };
            check(
                "initialize swap chain",
                (api.init)(
                    context,
                    hwnd,
                    desc,
                    std::ptr::null_mut(),
                    queue.as_raw(),
                    factory.as_raw(),
                    &params,
                ),
            )?;
            check("attach XeLL", (api.link_latency)(context, latency))?;
            let mut raw = std::ptr::null_mut();
            check(
                "get swap chain",
                (api.proxy)(context, &IDXGISwapChain3::IID, &mut raw),
            )?;
            if raw.is_null() {
                return Err(("get swap chain", -1));
            }
            Ok(IDXGISwapChain3::from_raw(raw))
        }
    })();
    match result {
        Ok(chain) => {
            let _ = STATE.set(Mutex::new(State {
                context: context as usize,
                latency: latency as usize,
                enabled: false,
                discontinuity: true,
            }));
            tracing::info!("XeSS FG: native 2x SDR swap chain initialized");
            Some(chain)
        }
        Err((stage, code)) => {
            tracing::warn!(
                stage,
                code,
                "XeSS FG: initialization failed; using ordinary presentation"
            );
            unsafe {
                (api.destroy)(context);
                if !latency.is_null() {
                    (api.latency_destroy)(latency);
                }
            }
            None
        }
    }
}

pub(crate) fn markers(frame: u64, kind: u32) -> bool {
    let (Some(state), Some(api)) = (STATE.get(), api()) else {
        return false;
    };
    let latency = state.lock().unwrap_or_else(|e| e.into_inner()).latency;
    unsafe { (api.marker)(latency as Ptr, frame as u32, kind) == 0 }
}

pub(crate) fn sleep(frame: u64) -> bool {
    let (Some(state), Some(api)) = (STATE.get(), api()) else {
        return false;
    };
    let latency = state.lock().unwrap_or_else(|e| e.into_inner()).latency;
    unsafe { (api.sleep)(latency as Ptr, frame as u32) == 0 }
}

pub(crate) fn disable() {
    let (Some(state), Some(api)) = (STATE.get(), api()) else {
        return;
    };
    let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
    if state.enabled && unsafe { (api.enable)(state.context as Ptr, 0) } == 0 {
        state.enabled = false;
    }
    state.discontinuity = true;
}

pub(crate) fn tag(
    list: &ID3D12GraphicsCommandList,
    id: u32,
    mut constants: Constants,
    scene: (&ID3D12Resource, [u32; 2]),
    depth: (&ID3D12Resource, [u32; 2]),
    motion: (&ID3D12Resource, [u32; 2]),
) -> bool {
    let (Some(state), Some(api)) = (STATE.get(), api()) else {
        return false;
    };
    let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
    let context = state.context as Ptr;
    let data = |kind,
                (texture, size): (&ID3D12Resource, [u32; 2]),
                access: D3D12_RESOURCE_STATES| Resource {
        kind,
        validity: 1,
        origin: [0; 2],
        size,
        texture: texture.as_raw(),
        state: access.0,
    };
    constants.reset |= u32::from(state.discontinuity);
    let resources = [
        data(0, scene, D3D12_RESOURCE_STATE_COPY_SOURCE),
        data(1, depth, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE),
        data(2, motion, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE),
    ];
    let success = unsafe {
        (api.constants)(context, id, &constants) == 0
            && resources
                .iter()
                .all(|resource| (api.tag)(context, list.as_raw(), id, resource) == 0)
            && (api.set_id)(context, id) == 0
            && (state.enabled || (api.enable)(context, 1) == 0)
    };
    if success {
        state.enabled = true;
        state.discontinuity = false;
    }
    success
}

pub(crate) fn presented() {
    let (Some(state), Some(api)) = (STATE.get(), api()) else {
        return;
    };
    let context = state.lock().unwrap_or_else(|e| e.into_inner()).context;
    let mut status = Status::default();
    if unsafe { (api.status)(context as Ptr, &mut status) } == 0 {
        crate::overlay::perf::presented_more(u64::from(status.presented.saturating_sub(1)));
        static SAMPLES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        use std::sync::atomic::Ordering::Relaxed;
        if SAMPLES.fetch_add(1, Relaxed).is_multiple_of(120) {
            tracing::info!(
                presented = status.presented,
                result = status.result,
                enabled = status.enabled,
                "XeSS FG present status"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires Intel runtime DLLs and a D3D12 GPU"]
    fn native_runtime_creates_both_contexts() {
        use super::*;
        let api = api().expect("Intel XeSS FG and XeLL");
        let host = crate::host::host().expect("D3D12 device");
        let mut fg = std::ptr::null_mut();
        let mut latency = std::ptr::null_mut();
        // SAFETY: a live D3D12 device, correct SDK ABIs and valid outputs.
        unsafe {
            assert_eq!((api.create)(host.device.as_raw(), &mut fg), 0);
            assert_eq!((api.latency_create)(host.device.as_raw(), &mut latency), 0);
            assert_eq!((api.latency_mode)(latency, &[0, 1]), 0);
            assert_eq!((api.destroy)(fg), 0);
            assert_eq!((api.latency_destroy)(latency), 0);
        }
    }
}
