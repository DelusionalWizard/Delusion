//! `larp precompile`: the pipelines earlier runs listed (`super::created`), made outside the
//! game and before play, on every processor, into the blobs the game loads (`super::blobs`).
//! After larp-dilih 1.2.4's `precompile` (DILIH's `translate --cache --pipelines`), on our
//! tree's own list and warm: the same pipelines the game's menu hold makes
//! (`super::make::listed`, quad mask variants by target set included), so that hold then finds
//! every blob on disk and passes over them, and the title's world starts sooner.
//!
//! What is cached already is passed over (as at the menu: a graphics pipeline with its blob on
//! disk is not made), so a precompile cut short goes on where it stopped. [`STAMP`], beside the
//! list, keeps what the last whole one was made for: the translator (its key covers every
//! `LARP_` translation switch, `LARP_SOFT_RT` among them), this larp.exe, the host's adapter and
//! driver, and the list's length. With `--if-needed` a precompile returns at once when they are
//! all the same.
//!
//! A first install has no list (the first session writes it), so there is nothing to make then.

use std::collections::HashSet;
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use super::Shader;
use super::make::Pending;

/// Beside the list: what the last whole precompile was made for.
const STAMP: &str = "precompiled.txt";

/// How a precompile ended.
pub struct Done {
    /// Pipelines gone through; of them compiled, and found cached (passed over or loaded).
    pub pipelines: usize,
    pub compiled: u64,
    pub cached: u64,
    pub seconds: f64,
    /// Nothing to do (`--if-needed` and the stamp matched).
    pub up_to_date: bool,
    /// No list yet: the first session writes it.
    pub no_list: bool,
}

/// This larp.exe: its size and a hash of its contents (a larp update changes how pipelines are
/// made even where the translator's key stays). Not its file time: copying or repackaging the
/// same build changes that, and a full run before the game opened after each one.
fn larp_build() -> String {
    std::env::current_exe().and_then(std::fs::read).map_or_else(
        |_| "unknown".to_owned(),
        |bytes| {
            // FNV-1a, 64 bits: a 15 MB file in a few milliseconds.
            let h = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3));
            format!("{} {h:016x}", bytes.len())
        },
    )
}

/// The host's adapter and its driver's version: a driver update refuses the old blobs.
fn adapter() -> String {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter, IDXGIDevice, IDXGIFactory4};
    use windows::core::Interface;
    let Some(host) = crate::host::host() else { return "none".into() };
    // SAFETY: plain queries of the host's device and its adapter.
    unsafe {
        let luid = host.device.GetAdapterLuid();
        let Ok(factory) = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)) else { return "unknown".into() };
        let Ok(a) = factory.EnumAdapterByLuid::<IDXGIAdapter>(luid) else { return "unknown".into() };
        let desc = a.GetDesc().map(|d| (d.VendorId, d.DeviceId)).unwrap_or_default();
        let driver = a.CheckInterfaceSupport(&IDXGIDevice::IID).unwrap_or(0);
        format!("{:04x}:{:04x} driver {driver:#x}", desc.0, desc.1)
    }
}

fn stamp(key: &str, larp: &str, adapter: &str, listed: usize, variants: usize) -> String {
    format!("translation {key}\nlarp {larp}\nadapter {adapter}\nlisted {listed}\nvariants {variants}\n")
}

/// Makes every listed pipeline (and the quad mask variants the menu hold would make) on `jobs`
/// threads, compute first (the slowest: up to 14 s each). With `if_needed`, nothing when the
/// stamp says this was done already.
pub fn pipelines(if_needed: bool, jobs: usize) -> Result<Done, String> {
    let began = Instant::now();
    crate::host::host().ok_or("no D3D12 device")?;
    let dir = super::blobs::dir().ok_or("no cache folder")?;
    let list = super::created::list();
    if list.is_empty() {
        return Ok(Done { pipelines: 0, compiled: 0, cached: 0, seconds: 0.0, up_to_date: true, no_list: true });
    }
    let containers = super::created::containers();
    let with_variant = super::created::quads();
    // As `make::listed`: a variant for each listed graphics pipeline drawing to a target set a
    // variant was drawn with.
    let target_sets: HashSet<String> = list
        .iter()
        .filter(|listed| with_variant.contains(&listed.key()))
        .filter_map(|listed| Some(listed.graphics()?.target_set()))
        .collect();
    let mut todo: Vec<Arc<Pending>> = Vec::new();
    let mut variants = 0;
    for listed in &list {
        let shaders: Option<Vec<Arc<Shader>>> = listed
            .shaders
            .iter()
            .map(|(stage, hash)| containers.get(hash).map(|container| super::shader(stage, container)))
            .collect();
        let Some(shaders) = shaders else { continue };
        if super::skipped_shader(&shaders).is_some() {
            continue;
        }
        let graphics = listed.graphics();
        let variant = graphics.as_ref().is_some_and(|g| target_sets.contains(&g.target_set()));
        let p = Arc::new(Pending::new(shaders, graphics));
        if variant {
            todo.push(Arc::new(Pending::quad_of(&p)));
            variants += 1;
        }
        todo.push(p);
    }
    drop(containers);
    // Compute first: the slowest to compile.
    todo.sort_by_key(|p| !p.computes());

    let stamp = stamp(&crate::shader_cache::key_hex(), &larp_build(), &adapter(), list.len(), variants);
    let old = std::fs::read_to_string(dir.join(STAMP)).ok();
    if if_needed && old.as_deref() == Some(stamp.as_str()) {
        return Ok(Done { pipelines: 0, compiled: 0, cached: 0, seconds: 0.0, up_to_date: true, no_list: false });
    }
    eprintln!("precompile: {} pipelines listed ({variants} quad mask variants), blobs in {}", todo.len(), dir.display());

    let counts = || {
        use super::blobs::{LOADED, MADE, PASSED_OVER};
        [MADE.load(Relaxed), LOADED.load(Relaxed) + PASSED_OVER.load(Relaxed)]
    };
    let [made0, cached0] = counts();
    let next = AtomicUsize::new(0);
    let finished = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            bar(todo.len(), || next.load(Relaxed).min(todo.len()), &finished, || {
                let [m, c] = counts();
                format!("compiled {}, from cache {}", m - made0, c - cached0)
            })
        });
        let workers: Vec<_> = (0..jobs.max(1))
            .map(|_| {
                s.spawn(|| {
                    while let Some(p) = todo.get(next.fetch_add(1, Relaxed)) {
                        p.make();
                    }
                })
            })
            .collect();
        workers.into_iter().for_each(|w| drop(w.join()));
        finished.store(true, Relaxed);
    });
    super::blobs::flush();
    if let Err(e) = std::fs::write(dir.join(STAMP), stamp) {
        eprintln!("precompile: {STAMP} not written: {e}");
    }
    let [made, cached] = counts();
    Ok(Done {
        pipelines: todo.len(),
        compiled: made - made0,
        cached: cached - cached0,
        seconds: began.elapsed().as_secs_f64(),
        up_to_date: false,
        no_list: false,
    })
}

/// A bar on stderr every half second until `finished`: done of `total`, the rate, the time
/// left at that rate, and `extra`.
fn bar(total: usize, done: impl Fn() -> usize, finished: &AtomicBool, extra: impl Fn() -> String) {
    let began = Instant::now();
    loop {
        let end = finished.load(Relaxed);
        let n = if end { total } else { done() };
        let secs = began.elapsed().as_secs_f64().max(0.001);
        let rate = n as f64 / secs;
        let left = if rate > 0.0 { (total - n) as f64 / rate } else { 0.0 };
        eprint!("\r{}", line(n, total, rate, left, &extra()));
        let _ = std::io::stderr().flush();
        if end {
            eprintln!();
            return;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn line(n: usize, total: usize, rate: f64, left: f64, extra: &str) -> String {
    const WIDTH: usize = 30;
    let filled = (n * WIDTH).checked_div(total).unwrap_or(WIDTH);
    let left = left as u64;
    format!(
        "pipelines [{}{}] {n}/{total}  {rate:.0}/s  {}:{:02}:{:02} left  {extra}   ",
        "#".repeat(filled),
        ".".repeat(WIDTH - filled),
        left / 3600,
        left / 60 % 60,
        left % 60
    )
}

#[cfg(test)]
mod tests {
    use super::{line, stamp};

    #[test]
    fn the_stamp_changes_with_what_it_was_made_for() {
        let now = stamp("k1", "9 1", "10de:2d58 driver 0x1", 100, 5);
        assert_eq!(now, stamp("k1", "9 1", "10de:2d58 driver 0x1", 100, 5));
        for other in [
            stamp("k2", "9 1", "10de:2d58 driver 0x1", 100, 5),
            stamp("k1", "9 2", "10de:2d58 driver 0x1", 100, 5),
            stamp("k1", "9 1", "10de:2d58 driver 0x2", 100, 5),
            stamp("k1", "9 1", "10de:2d58 driver 0x1", 120, 5),
        ] {
            assert_ne!(now, other);
        }
    }

    #[test]
    fn the_bar_reads() {
        assert_eq!(
            line(50, 200, 12.4, 3725.0, "x"),
            "pipelines [#######.......................] 50/200  12/s  1:02:05 left  x   "
        );
    }
}
