//! `larp precompile`: the pipelines earlier runs listed (`super::created`), made outside the
//! game and before play, on every processor, into the blobs the game loads (`super::blobs`).
//! After larp-dilih 1.2.4's `precompile` (DILIH's `translate --cache --pipelines`), on our
//! tree's own list and warm: the same pipelines the game's menu hold makes
//! (`super::make::listed`, quad mask variants by target set included), so that hold then finds
//! every blob on disk and passes over them, and the title's world starts sooner.
//!
//! What is cached already is passed over (as at the menu: a graphics pipeline with its blob on
//! disk is not made), so a precompile cut short goes on where it stopped. [`STAMP`], beside the
//! list, keeps the compiler and host ABI, driver, recorded inputs and shader policy.
//! A policy change revalidates each pipeline's own shader dependencies. On an identical
//! launch, `--if-needed` checks the index and returns without replaying the recipes.
//!
//! A first install has no list (the first session writes it), so there is nothing to make then.

use std::collections::{HashMap, HashSet};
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

/// Host PSO construction and title recipe interpretation. Changes to the
/// launcher, input or localization do not invalidate prepared pipelines.
pub(super) fn pipeline_abi() -> &'static str {
    static ABI: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ABI.get_or_init(|| {
        let mut hash = blake3::Hasher::new();
        for part in [
            include_str!("host.rs"),
            include_str!("created.rs"),
            "title-psos-v3/host-blob-key-v1",
            include_str!("../shader_replace.rs"),
            include_str!("../pipeline.rs"),
            include_str!("../root.rs"),
            include_str!("../descriptor.rs"),
            include_str!("../descriptor/host.rs"),
            include_str!("../descriptor/stage.rs"),
        ] {
            hash.update(&(part.len() as u64).to_le_bytes());
            hash.update(part.as_bytes());
        }
        hash.finalize().to_hex().to_string()
    })
}

/// The host's adapter and its driver's version: a driver update refuses the old blobs.
pub(super) fn adapter() -> String {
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

fn stamp(key: &str, abi: &str, adapter: &str, inputs: blake3::Hash, policy: blake3::Hash) -> String {
    format!("translation {key}\npipeline-abi {abi}\nadapter {adapter}\ninputs {inputs}\nshader-policy {policy}\n")
}

fn shader_proof(stage: &str, hash: &str, bytes: &[u8]) -> blake3::Hash {
    let mut key = blake3::Hasher::new();
    key.update(stage.as_bytes());
    key.update(&[0]);
    key.update(blake3::hash(bytes).as_bytes());
    key.update(&larp_shader::emit::rules_for(bytes));
    key.update(&[u8::from(larp_shader::emit::differs_by_diagnostics(bytes))]);
    key.update(&crate::shader_replace::fingerprint(hash, stage));
    key.finalize()
}

/// Makes every listed pipeline (and the quad mask variants the menu hold would make) on `jobs`
/// threads, compute first (the slowest: up to 14 s each). With `if_needed`, nothing when the
/// stamp says this was done already.
pub fn pipelines(if_needed: bool, jobs: usize) -> Result<Done, String> {
    let began = Instant::now();
    crate::host::host().ok_or("no D3D12 device")?;
    let dir = super::blobs::dir().ok_or("no cache folder")?;
    // Multiple launcher instances must not compile the same working set
    // or overwrite each other's preparation checkpoint. Read it after locking.
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).read(true).write(true)
        .open(dir.join("precompile.lock")).map_err(|error| error.to_string())?;
    lock.lock().map_err(|error| error.to_string())?;
    let inputs = super::created::precompile_inputs(dir).ok();
    // Recognize an eligible legacy blob directory before replacing its old stamp.
    let has_blobs = super::blobs::has_on_disk_entries();
    let new_stamp = inputs
        .filter(|_| !std::env::var_os("LARP_SKIP_PIPELINES").is_some_and(|s| !s.is_empty()))
        .filter(|_| !crate::pix::capturing())
        .map(|inputs| stamp(&crate::shader_cache::key_hex(), pipeline_abi(), &adapter(), inputs, *super::warm_index::policy()));
    if if_needed
        && !super::warm_index::needs_population()
        && let Some(expected) = &new_stamp
        && std::fs::read_to_string(dir.join(STAMP)).is_ok_and(|old| old == *expected)
        && has_blobs
    {
        return Ok(Done { pipelines: 0, compiled: 0, cached: 0, seconds: began.elapsed().as_secs_f64(), up_to_date: true, no_list: false });
    }
    let list = super::created::list();
    if list.is_empty() {
        return Ok(Done { pipelines: 0, compiled: 0, cached: 0, seconds: 0.0, up_to_date: true, no_list: true });
    }
    let with_variant = super::created::quads();
    // As `make::listed`: a variant for each listed graphics pipeline drawing to a target set a
    // variant was drawn with.
    let target_sets: HashSet<String> = list
        .iter()
        .filter(|listed| with_variant.contains(&listed.key()))
        .filter_map(|listed| Some(listed.graphics()?.target_set()))
        .collect();
    let mut remaining = Vec::new();
    let mut indexed = 0;
    let mut needed = HashSet::new();
    for listed in &list {
        let graphics = listed.graphics();
        let key = listed.key_for(graphics.as_deref());
        let variant = graphics.as_ref().is_some_and(|g| target_sets.contains(&g.target_set()));
        let base = !super::warm_index::cached(&key);
        let quad = variant && !super::warm_index::cached(&super::make::quad_key(&key));
        indexed += usize::from(!base) + usize::from(variant && !quad);
        if base || quad {
            needed.extend(listed.shaders.iter().map(|(_, hash)| hash.as_str()));
            remaining.push((listed, graphics, base, quad));
        }
    }
    let containers = super::created::containers(&needed);
    let mut todo = Vec::<(Arc<Pending>, blake3::Hash)>::new();
    let mut variants = 0;
    let mut rechecked = HashSet::new();
    let mut proofs = HashMap::new();
    let needs_proofs = super::warm_index::needs_proofs();
    for (listed, graphics, mut base, mut quad) in remaining {
        let mut dependencies = blake3::Hasher::new();
        let Some(()) = listed.shaders.iter().try_for_each(|&(stage, ref hash)| {
            let bytes = containers.get(hash)?;
            let proof = proofs.entry((stage, hash.as_str())).or_insert_with(|| shader_proof(stage, hash, bytes));
            dependencies.update(proof.as_bytes());
            Some(())
        }) else { continue };
        let dependencies = dependencies.finalize();
        if needs_proofs {
            let key = listed.key_for(graphics.as_deref());
            if base && super::warm_index::cached_with(&key, Some(dependencies)) {
                base = false;
                rechecked.insert(key.clone());
                indexed += 1;
            }
            if quad {
                let variant = super::make::quad_key(&key);
                if super::warm_index::cached_with(&variant, Some(dependencies)) {
                    quad = false;
                    rechecked.insert(variant);
                    indexed += 1;
                }
            }
            if !base && !quad {
                continue;
            }
        }
        let shaders: Option<Vec<Arc<Shader>>> = listed
            .shaders
            .iter()
            .map(|(stage, hash)| containers.get(hash).map(|container| super::shader(stage, container)))
            .collect();
        let Some(shaders) = shaders else { continue };
        if super::skipped_shader(&shaders).is_some() {
            continue;
        }
        let p = Arc::new(Pending::new(shaders, graphics));
        if quad {
            todo.push((Arc::new(Pending::quad_of(&p)), dependencies));
            variants += 1;
        }
        if base {
            todo.push((p, dependencies));
        }
    }
    drop(containers);
    // Compute first: the slowest to compile.
    todo.sort_by_key(|(p, _)| !p.computes());

    eprintln!("precompile: {indexed} indexed pipelines reused without loading shaders, {} queued ({variants} quad mask variants), blobs in {}", todo.len(), dir.display());

    let indexing = new_stamp.is_some() && super::warm_index::start_population();
    let counts = || {
        use super::blobs::{LOADED, MADE, PASSED_OVER};
        [MADE.load(Relaxed), LOADED.load(Relaxed) + PASSED_OVER.load(Relaxed)]
    };
    let [made0, cached0] = counts();
    let (shader_hits0, shader_misses0) = crate::shader_cache::counts();
    let migrated0 = crate::shader_cache::migrated_count();
    let next = AtomicUsize::new(0);
    let completed = AtomicUsize::new(0);
    let finished = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            bar(todo.len(), || completed.load(Relaxed), &finished, || {
                let [m, c] = counts();
                format!("compiled {}, from cache {}", m - made0, c - cached0)
            })
        });
        let workers: Vec<_> = (0..jobs.max(1))
            .map(|_| {
                s.spawn(|| {
                    loop {
                        // Room in the blob writer's queue first: every blob made is kept.
                        super::blobs::wait_for_writer_room();
                        if next.load(Relaxed) >= todo.len() { break; }
                        let Some(_permit) = super::bulk::acquire() else {
                            std::thread::sleep(super::bulk::RETRY);
                            continue;
                        };
                        let Some((p, proof)) = todo.get(next.fetch_add(1, Relaxed)) else { break };
                        super::warm_index::around(p.key(), *proof, || p.make());
                        completed.fetch_add(1, Relaxed);
                    }
                })
            })
            .collect();
        workers.into_iter().for_each(|w| drop(w.join()));
        finished.store(true, Relaxed);
    });
    super::blobs::flush();
    if indexing { super::warm_index::save(&rechecked); }
    let (shader_hits, shader_misses) = crate::shader_cache::counts();
    tracing::info!(
        cache_hits = shader_hits - shader_hits0,
        translated = shader_misses - shader_misses0,
        reused_from_older_builds = crate::shader_cache::migrated_count() - migrated0,
        "shader cache: preparation finished"
    );
    if let Some(stamp) = new_stamp
        && inputs == super::created::precompile_inputs(dir).ok()
        && let Err(e) = std::fs::write(dir.join(STAMP), stamp)
    {
        eprintln!("precompile: {STAMP} not written: {e}");
    }
    let [made, cached] = counts();
    Ok(Done {
        pipelines: todo.len() + indexed,
        compiled: made - made0,
        cached: cached - cached0 + indexed as u64,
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
        let n = done().min(total);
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
        let inputs = blake3::hash(b"pipeline inputs");
        let replacements = blake3::hash(b"shader replacements");
        let now = stamp("k1", "9 1", "10de:2d58 driver 0x1", inputs, replacements);
        assert_eq!(now, stamp("k1", "9 1", "10de:2d58 driver 0x1", inputs, replacements));
        assert_ne!(now, stamp("k2", "9 1", "10de:2d58 driver 0x1", inputs, replacements));
        assert_ne!(now, stamp("k1", "9 2", "10de:2d58 driver 0x1", inputs, replacements));
        assert_ne!(now, stamp("k1", "9 1", "10de:2d58 driver 0x2", inputs, replacements));
        assert_ne!(now, stamp("k1", "9 1", "10de:2d58 driver 0x1", blake3::hash(b"updated inputs"), replacements));
        assert_ne!(now, stamp("k1", "9 1", "10de:2d58 driver 0x1", inputs, blake3::hash(b"updated replacements")));
    }

    #[test]
    fn the_bar_reads() {
        assert_eq!(
            line(50, 200, 12.4, 3725.0, "x"),
            "pipelines [#######.......................] 50/200  12/s  1:02:05 left  x   "
        );
    }
}
