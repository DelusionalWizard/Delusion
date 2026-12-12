//! Admission for speculative PSO builds. Use the tighter of free physical RAM
//! and remaining commit. Already-running builds finish, and one bulk job can
//! always progress. A pipeline a title thread needs now bypasses this gate.
use std::sync::{
    Mutex,
    atomic::{AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

pub(super) const RETRY: Duration = Duration::from_millis(125);
const MIB: u64 = 1 << 20;
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
static SAMPLE: Mutex<Option<(Instant, usize)>> = Mutex::new(None);

fn allowance(total: u64, free: u64, commit: u64) -> usize {
    // Leave the OS and streaming jobs a reserve. Budget each additional
    // concurrent compile at 384 MiB; this is a scheduling allowance.
    let reserve = (total / 10).clamp(1024 * MIB, 3072 * MIB);
    1 + (free.min(commit).saturating_sub(reserve) / (384 * MIB)) as usize
}

pub(super) struct Permit;

impl Drop for Permit {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(super) fn acquire() -> Option<Permit> {
    let mut sample = SAMPLE.lock().unwrap_or_else(|e| e.into_inner());
    let limit = match *sample {
        Some((at, limit)) if at.elapsed() < Duration::from_millis(250) => limit,
        previous => {
            let mut mem: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
            mem.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
            // SAFETY: an initialized output structure of the advertised size.
            let limit = if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0 {
                allowance(mem.ullTotalPhys, mem.ullAvailPhys, mem.ullAvailPageFile)
            } else {
                previous.map_or(usize::MAX, |(_, n)| n)
            };
            if previous.is_none_or(|(_, n)| (n <= 2) != (limit <= 2)) {
                tracing::info!(
                    bulk_slots = limit,
                    available_ram_mib = mem.ullAvailPhys / MIB,
                    remaining_commit_mib = mem.ullAvailPageFile / MIB,
                    "pipeline bulk compile memory allowance"
                );
            }
            *sample = Some((Instant::now(), limit));
            limit
        }
    };
    ACTIVE
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
            (n < limit).then_some(n + 1)
        })
        .ok()
        .map(|_| Permit)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pressure_on_either_resource_preserves_one_worker() {
        let total = 16 * 1024 * MIB;
        let healthy = 8 * 1024 * MIB;
        assert_eq!(allowance(total, 400 * MIB, healthy), 1);
        assert_eq!(allowance(total, healthy, 400 * MIB), 1);
        assert_eq!(allowance(total, 0, 0), 1);
        assert!(allowance(total, healthy, healthy) > 12);
        assert!(allowance(total, 3 * 1024 * MIB, healthy) < 6);
    }
}

#[cfg(test)]
mod bench {
    use super::*;
    #[test]
    #[ignore = "synthetic admission benchmark"]
    fn bulk_admission_hot_path() {
        let start = Instant::now();
        for _ in 0..100_000 {
            let permit = acquire().expect("one worker can always proceed");
            drop(std::hint::black_box(permit));
        }
        eprintln!("100,000 cached bulk admissions and releases: {:?}", start.elapsed());
    }
}
