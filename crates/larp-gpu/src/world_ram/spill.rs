//! Compact heaps and a small number of DXGI budget samples for the shoreline A/B.

use std::sync::{Mutex, OnceLock};

use crate::hostmem::{Place, Pool};

pub(crate) fn requested() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LARP_WORLD_SPILL_TEST").is_some_and(|v| v == "1"))
}

#[derive(Clone, Copy)]
struct Sample {
    shared_mib: u64,
    ram_low: bool,
}

/// Called from the existing frame-log sampler, including while frames stall.
/// The DXGI use counters are residency totals. Allocator bytes below describe
/// live allocations and reserved heap capacity, not residency per resource.
pub(crate) fn memory_sample(local_budget: u64, local: u64, shared: u64, ram: u64, pages: u64) {
    const CHANGE_MIB: u64 = 256;
    static LAST: Mutex<Option<Sample>> = Mutex::new(None);
    if local_budget == 0 || ram == 0 {
        return;
    }
    let ram_low = ram < 256;
    let previous = {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|p| p.shared_mib.abs_diff(shared) < CHANGE_MIB && p.ram_low == ram_low) {
            return;
        }
        last.replace(Sample { shared_mib: shared, ram_low })
    };
    let account = crate::hostmem::now();
    let mib = |n: u64| n >> 20;
    let pool = |pool: Pool, place: Place| mib(account.pools[pool as usize][place as usize]);
    tracing::info!(
        local_budget_mib = local_budget,
        local_used_mib = local,
        shared_used_mib = shared,
        previous_shared_mib = previous.map(|p| p.shared_mib),
        free_ram_mib = ram,
        pages_read_per_second = pages,
        host_d3d_allocations_mib = mib(account.total(Place::Pc)),
        host_heap_free_mib = mib(account.free[Place::Pc as usize]),
        local_d3d_allocations_mib = mib(account.total(Place::Card)),
        local_heap_free_mib = mib(account.free[Place::Card as usize]),
        streamed_heap_free_mib = mib(account.streamed_free),
        local_texture_objects_mib = pool(Pool::Textures, Place::Card),
        local_streamed_textures_mib = pool(Pool::Streamed, Place::Card),
        local_title_copies_mib = pool(Pool::Copies, Place::Card),
        local_geometry_mib = pool(Pool::Geometry, Place::Card),
        local_rt_mib = pool(Pool::RayTracing, Place::Card),
        host_upload_mib = pool(Pool::Upload, Place::Pc),
        host_bind_mib = pool(Pool::Bind, Place::Pc),
        host_readback_mib = pool(Pool::ReadBack, Place::Pc),
        system_buffer_heap_block_mib = mib(crate::heaps::host_heap_size(true)),
        "world entry GPU memory pressure"
    );
}
