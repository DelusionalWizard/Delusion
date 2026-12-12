use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_IMAGE, MEM_MAPPED, MEM_PRIVATE, MEMORY_BASIC_INFORMATION, VirtualQuery};
use windows_sys::Win32::System::ProcessStatus::K32GetMappedFileNameW;
use windows_sys::Win32::System::Threading::GetCurrentProcess;

pub(super) fn schedule(phase: &'static str, settle: bool) {
    let spawned = std::thread::Builder::new().name("larp-ram-owners".into()).spawn(move || {
        if settle {
            std::thread::sleep(Duration::from_secs(10));
        }
        report(phase);
    });
    if let Err(error) = spawned {
        tracing::warn!(phase, %error, "RAM ownership: could not start scan");
    }
}

fn mapped_path(address: usize, buffer: &mut [u16]) -> Option<String> {
    // SAFETY: querying our own process; buffer names writable storage.
    let used = unsafe {
        K32GetMappedFileNameW(GetCurrentProcess(), address as *const _, buffer.as_mut_ptr(), buffer.len() as u32)
    } as usize;
    (used > 0 && used < buffer.len()).then(|| String::from_utf16_lossy(&buffer[..used]).to_ascii_lowercase())
}

fn graphics_file(path: &str) -> bool {
    let name = path.rsplit('\\').next().unwrap_or_default();
    path.split('\\').any(|part| matches!(part, "dxcache" | "d3dscache" | "glcache" | "nv_cache"))
        || ["nvwgf", "nvngx", "amdxc", "amdxx", "igd12", "d3d12", "dxgi", "sl."].iter().any(|p| name.starts_with(p))
}

fn game_file(path: &str) -> bool {
    path.ends_with("\\game_scarlett_master.exe") || path.ends_with(".rpf") || path.ends_with(".xvd")
}

/// Committed address ranges, not working-set sizes. OS allocations without
/// a known owner stay unattributed. Mapped addresses can alias the same
/// pages, and file-backed mapped bytes are not private process commit.
fn report(phase: &str) {
    let began = Instant::now();
    let title = crate::regions::title_allocations();
    let mut title_private = 0u64;
    let mut title_mapped = 0u64;
    let mut host_private = 0u64;
    let mut other = 0u64;
    // Allocation base -> (committed range we can query for a name, committed bytes).
    let mut mapped: BTreeMap<usize, (usize, u64)> = BTreeMap::new();
    let mut address = 0usize;
    loop {
        let mut region = MEMORY_BASIC_INFORMATION::default();
        // SAFETY: the OS writes only to the sized out buffer, without reading
        // or touching the contents at the queried address.
        if unsafe { VirtualQuery(address as *const _, &mut region, size_of_val(&region)) } == 0 {
            break;
        }
        let base = region.AllocationBase as usize;
        let start = region.BaseAddress as usize;
        let bytes = region.RegionSize as u64;
        if region.State == MEM_COMMIT {
            match (region.Type, title.contains(&base)) {
                (MEM_PRIVATE, true) => title_private += bytes,
                (MEM_PRIVATE, false) => host_private += bytes,
                (MEM_MAPPED, true) => title_mapped += bytes,
                (MEM_MAPPED | MEM_IMAGE, _) => mapped.entry(base).or_insert((start, 0)).1 += bytes,
                _ => other += bytes,
            }
        }
        let next = start.saturating_add(region.RegionSize);
        if next <= address {
            break;
        }
        address = next;
    }
    let mut largest: Vec<_> = mapped.into_values().collect();
    largest.sort_unstable_by_key(|&(_, bytes)| std::cmp::Reverse(bytes));
    let mut graphics_mapped = 0;
    let mut game_file_mapped = 0;
    let mut other_named = 0;
    let mut unclassified_mapped = 0;
    let mut large_named: HashMap<String, u64> = HashMap::new();
    let mut name_buf = [0u16; 2048];
    // File-name queries can be expensive. Identify the largest mappings,
    // and keep unresolved ranges outside the named owner buckets.
    for (i, (address, bytes)) in largest.into_iter().enumerate() {
        let Some(name) = (i < 64).then(|| mapped_path(address, &mut name_buf)).flatten() else {
            unclassified_mapped += bytes;
            continue;
        };
        if graphics_file(&name) {
            graphics_mapped += bytes;
        } else if game_file(&name) {
            game_file_mapped += bytes;
        } else {
            other_named += bytes;
        }
        if let Some(file) = name.rsplit('\\').next() {
            *large_named.entry(file.to_owned()).or_default() += bytes;
        }
    }
    let mut large_named: Vec<_> = large_named.into_iter().collect();
    large_named.sort_unstable_by_key(|(_, bytes)| std::cmp::Reverse(*bytes));
    large_named.truncate(8);
    for (_, bytes) in &mut large_named {
        *bytes >>= 20;
    }

    let [_, titled_sections, _, title_heap] = super::TITLE_PHYSICAL.get().map_or([0; 4], |read| read());
    let (working, commit) = crate::host::process_memory();
    tracing::info!(
        phase,
        elapsed_ms = began.elapsed().as_millis(),
        process_commit_mib = commit >> 20,
        process_working_set_mib = working >> 20,
        title_private_ranges_mib = title_private >> 20,
        title_mapped_ranges_mib = title_mapped >> 20,
        title_section_commit_mib = titled_sections >> 20,
        title_host_heap_allocations_mib = title_heap >> 20,
        known_graphics_file_mappings_mib = graphics_mapped >> 20,
        known_game_file_mappings_mib = game_file_mapped >> 20,
        other_named_mappings_mib = other_named >> 20,
        unclassified_mappings_mib = unclassified_mapped >> 20,
        private_outside_title_ranges_mib = host_private >> 20,
        other_committed_ranges_mib = other >> 20,
        host_d3d12_system_allocations_mib = crate::hostmem::system_bytes() >> 20,
        largest_file_mappings_mib = ?large_named,
        "RAM ownership snapshot"
    );
}
