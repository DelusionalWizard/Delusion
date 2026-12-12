//! A released title resource invalidates view-table entries independently of the
//! host's directly indexed descriptor slots. Carry only the expired generation
//! and its null-view recipe to a GPU-idle sweep. Never keep the resource here.
use super::{View, host::HostHeap};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};

type Mirrors = Vec<(Weak<HostHeap>, u64, u64)>;
static MIRRORS: Mutex<Mirrors> = Mutex::new(Vec::new());
static ENDED: LazyLock<Mutex<HashMap<u64, NullView>>> = LazyLock::new(Default::default);
static PENDING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy)]
pub(super) struct NullView {
    pub unordered: bool,
    pub desc: Option<[u32; 10]>,
}

pub(super) fn register(heap: &Arc<HostHeap>, start: u64, step: u64) {
    let mut mirrors = MIRRORS.lock().unwrap_or_else(|e| e.into_inner());
    mirrors.retain(|(h, _, _)| h.strong_count() != 0);
    mirrors.push((Arc::downgrade(heap), start, step));
}

pub(super) fn ended(index: u32, generation: u32, view: &View) {
    let (unordered, desc) = match view {
        View::Shader(_, desc) => (false, *desc),
        View::Unordered(_, _, desc) => (true, *desc),
        _ => return,
    };
    let key = u64::from(generation) << 32 | u64::from(index);
    let mut ended = ENDED.lock().unwrap_or_else(|e| e.into_inner());
    ended.insert(key, NullView { unordered, desc });
    PENDING.store(true, Ordering::Release);
}

/// Called under the submission lock, after previous GPU flights have settled.
pub(crate) fn sweep() {
    audit_reset();
    if !PENDING.load(Ordering::Acquire) {
        return;
    }
    let mut ended = {
        let mut entries = ENDED.lock().unwrap_or_else(|e| e.into_inner());
        PENDING.store(false, Ordering::Relaxed);
        std::mem::take(&mut *entries)
    };
    let mirrors: Vec<_> = MIRRORS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter_map(|(h, start, step)| Some((h.upgrade()?, *start, *step)))
        .collect();
    let mut retry = HashSet::new();
    let before = crate::hostmem::alias_heap_bytes();
    let mut staged = 0;
    for &stamp in ended.keys() {
        match super::stage::release_ended_pool(stamp) {
            Some(true) => staged += 1,
            None => {
                retry.insert(stamp);
            }
            Some(false) => {}
        }
    }
    let mut cleared = 0;
    for (heap, start, step) in mirrors {
        cleared += heap.release_ended_pool_views(start, step, &ended, &mut retry);
    }
    if cleared != 0 || staged != 0 {
        tracing::info!(
            cleared,
            staged,
            expired_views = ended.len(),
            deferred = retry.len(),
            alias_mib_before = before >> 20,
            alias_mib_after = crate::hostmem::alias_heap_bytes() >> 20,
            "alias pool: released descriptor references to ended pool members at GPU idle"
        );
    }
    if !retry.is_empty() {
        ended.retain(|key, _| retry.contains(key));
        let mut entries = ENDED.lock().unwrap_or_else(|e| e.into_inner());
        entries.extend(ended);
        PENDING.store(true, Ordering::Release);
    }
}

/// Sample twice after a reservation is replaced. No per-frame descriptor
/// scans, and the observation keeps no title resources alive.
fn audit_reset() {
    use std::time::{Duration, Instant};
    static AUDIT: Mutex<(u64, u8, Option<Instant>)> = Mutex::new((0, 0, None));
    let current = crate::regions::pool_placements();
    let mut audit = AUDIT.lock().unwrap_or_else(|e| e.into_inner());
    if audit.0 != current {
        let samples = if audit.0 == 0 { 0 } else { 2 };
        *audit = (current, samples, Some(Instant::now()));
    }
    if audit.1 == 0
        || !audit
            .2
            .is_some_and(|t| t.elapsed() >= Duration::from_secs(if audit.1 == 2 { 2 } else { 6 }))
    {
        return;
    }
    audit.1 -= 1;
    audit.2 = Some(Instant::now());
    drop(audit);
    let mirrors: Vec<_> = MIRRORS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter_map(|(h, _, _)| h.upgrade())
        .collect();
    let old_slots: Option<usize> = mirrors.iter().map(|h| h.old_pool_slots(current)).sum();
    let owners = crate::resource::old_pool_owners(current);
    tracing::info!(
        current,
        ?old_slots,
        old_title_textures = owners.map(|o| o.0),
        busy_textures = owners.map(|o| o.1),
        live_alias_mib = crate::hostmem::alias_heap_bytes() >> 20,
        "alias pool: owners remaining after renderer reset"
    );
}
