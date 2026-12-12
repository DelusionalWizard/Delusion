//! World-entry memory accounting and opt-in recovery of idle host allocations.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering::Relaxed};

static TITLE_PHYSICAL: OnceLock<fn() -> [u64; 4]> = OnceLock::new();
static UPSCALE: AtomicU8 = AtomicU8::new(0);

/// Registers the title's page-section accounting. These are section bytes,
/// distinct from the working set and the driver's shared video memory.
pub fn on_title_physical_memory(report: fn() -> [u64; 4]) {
    let _ = TITLE_PHYSICAL.set(report);
}

pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LARP_WORLD_RAM_RECLAIM").is_some_and(|v| v == "1"))
}

pub(crate) fn attribution_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LARP_WORLD_RAM_OWNERS").is_some_and(|v| v == "1"))
}

mod owners;
mod spill;
pub(crate) use spill::{memory_sample as spill_sample, requested as spill_test};

pub(crate) fn before_world() {
    if !attribution_enabled() {
        return;
    }
    static BEFORE: std::sync::Once = std::sync::Once::new();
    BEFORE.call_once(|| owners::schedule("render phases ready", false));
}

pub(crate) fn upscale_began() {
    if enabled() && UPSCALE.load(Relaxed) == 0
        && UPSCALE.compare_exchange(0, 1, Relaxed, Relaxed).is_ok()
        && attribution_enabled()
    {
        owners::schedule("world active", true);
    }
}

pub(crate) fn sample(now: u64, available: Option<u64>, returned: u64, allocators: Option<(usize, usize)>) {
    if !enabled() {
        return;
    }
    static LAST_REPORT: AtomicU64 = AtomicU64::new(0);
    static WINDOWS_RETURNED: AtomicU64 = AtomicU64::new(0);
    static ALLOCATORS_RETURNED: AtomicU64 = AtomicU64::new(0);

    let (released, idle) = allocators.unwrap_or_default();
    let returned_total = WINDOWS_RETURNED.fetch_add(returned, Relaxed) + returned;
    let allocator_total = ALLOCATORS_RETURNED.fetch_add(released as u64, Relaxed) + released as u64;
    let first_upscale = UPSCALE.load(Relaxed) == 1;
    let last = LAST_REPORT.load(Relaxed);
    if !first_upscale && last != 0 && (allocators.is_none() || now.saturating_sub(last) < 5_000) {
        return;
    }
    if first_upscale {
        UPSCALE.store(2, Relaxed);
    }
    LAST_REPORT.store(now, Relaxed);

    let mib = |bytes: u64| bytes >> 20;
    let (working, committed) = crate::host::process_memory();
    let [section_bytes, section_committed, alias_touched, title_heap] = TITLE_PHYSICAL.get().map_or([0; 4], |read| read());
    let (windows, snapshots) = crate::shadow::ram_report();
    let shared = crate::host::host().and_then(|host| host.video_memory_groups()).map(|groups| mib(groups[1][1]));
    tracing::info!(
        first_upscale,
        free_ram_mib = available.map(mib),
        process_working_set_mib = mib(working),
        process_commit_mib = mib(committed),
        title_section_size_mib = mib(section_bytes),
        title_section_committed_mib = mib(section_committed),
        title_alias_fault_committed_mib = mib(alias_touched),
        title_allocations_on_host_heap_mib = mib(title_heap),
        host_gpu_allocations_in_system_memory_mib = mib(crate::hostmem::system_bytes()),
        shared_gpu_memory_mib = shared,
        shadow_windows_mib = windows.map(mib),
        spare_snapshots_mib = snapshots.map(mib),
        early_shadow_retired_mib = mib(returned_total),
        idle_allocators_retired = allocator_total,
        free_allocators_remaining = allocators.map(|_| idle),
        "world entry RAM"
    );
}
