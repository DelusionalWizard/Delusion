//! Where the processor time goes, by thread (`LARP_THREAD_CPU`, on; `=0` off): every
//! [`EVERY`] the busiest threads of the process and the share of one core each used, in the log.
//!
//! In the world the title ran at 26-38 ms a frame with the layer's own preparing at about 5 ms
//! and the card at about 7, and the frame time hardly followed the draws (1,700 draws 26 ms,
//! 5,900 draws 36 ms): some 25 ms of work a frame that is neither. Whether that is one title
//! thread at a full core (its main or render thread: the frame waits for it), many title
//! threads, or the layer's own threads (copies, pipelines, the console's instructions) decides
//! what to work on, and only the system's count of each thread's time says it.
//!
//! A snapshot of the process's threads and one `GetThreadTimes` each, every 10 s, on a thread of
//! its own: nothing on the title's threads. A thread is named by its description, else by what
//! the title's `CreateThread` started ([`note_thread`]), else by its start address.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, GetThreadTimes, OpenThread, THREAD_QUERY_INFORMATION, THREAD_QUERY_LIMITED_INFORMATION,
};

/// How often the report is made.
const EVERY: Duration = Duration::from_secs(10);
/// Threads named in a report.
const NAMED: usize = 10;

/// What the title's `CreateThread` started, by thread id ([`note_thread`]).
static NOTED: Mutex<Option<HashMap<u32, String>>> = Mutex::new(None);

/// A title thread `id` was started at `what` (as `title+0x23cefb0`).
pub fn note_thread(id: u32, what: String) {
    NOTED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(id, what);
}

fn on() -> bool {
    std::env::var("LARP_THREAD_CPU").map_or(true, |v| !matches!(v.trim(), "0" | "off"))
}

/// Starts the report's thread (once).
pub fn report_thread_cpu() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    if !on() {
        return;
    }
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("larp: thread time report".into()).spawn(run);
    });
}

fn hundred_ns(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

/// Each thread of the process: its id and its processor time so far (100 ns units).
fn times() -> Vec<(u32, u64)> {
    let mut out = Vec::new();
    // SAFETY: a snapshot of this process's threads, closed here.
    let (process, snapshot) = unsafe { (GetCurrentProcessId(), CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)) };
    if snapshot == INVALID_HANDLE_VALUE {
        return out;
    }
    // SAFETY: zeroed is a valid THREADENTRY32; its size is set before use.
    let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<THREADENTRY32>() as u32;
    // SAFETY: `snapshot` is open; `entry` is sized.
    let mut more = unsafe { Thread32First(snapshot, &mut entry) } != 0;
    while more {
        if entry.th32OwnerProcessID == process {
            let id = entry.th32ThreadID;
            // SAFETY: a thread of our own process, its handle closed here; four out pointers.
            unsafe {
                let h = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, id);
                if !h.is_null() {
                    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
                    let (mut c, mut e, mut k, mut u) = (zero, zero, zero, zero);
                    if GetThreadTimes(h, &mut c, &mut e, &mut k, &mut u) != 0 {
                        out.push((id, hundred_ns(k) + hundred_ns(u)));
                    }
                    CloseHandle(h);
                }
            }
        }
        // SAFETY: as above.
        more = unsafe { Thread32Next(snapshot, &mut entry) } != 0;
    }
    // SAFETY: we opened it.
    unsafe { CloseHandle(snapshot) };
    out
}

/// A thread's name for the report.
fn label(id: u32) -> String {
    // SAFETY: a thread of our own process, its handle closed here.
    let handle = unsafe { OpenThread(THREAD_QUERY_INFORMATION | THREAD_QUERY_LIMITED_INFORMATION, 0, id) };
    if handle.is_null() {
        return format!("thread {id}");
    }
    let name = crate::stacks::name_of(handle);
    let start = crate::stacks::start_of(handle);
    // SAFETY: we opened it.
    unsafe { CloseHandle(handle) };
    let noted = NOTED.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(&id).cloned());
    match (name.is_empty(), noted) {
        (false, Some(n)) => format!("\"{name}\" {n}"),
        (false, None) => format!("\"{name}\""),
        (true, Some(n)) => n,
        (true, None) => format!("start {}", crate::crash::locate(start)),
    }
}

/// The shares of one core (%) by thread, busiest first, from two looks `span` apart.
pub(crate) fn busiest(before: &HashMap<u32, u64>, now: &[(u32, u64)], span: Duration) -> Vec<(u32, f64)> {
    let span = span.as_secs_f64() * 1e7;
    let mut v: Vec<(u32, f64)> = now
        .iter()
        .map(|&(id, t)| (id, t.saturating_sub(before.get(&id).copied().unwrap_or(t)) as f64 * 100.0 / span))
        .filter(|&(_, pct)| pct > 0.0)
        .collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1));
    v
}

fn run() {
    let mut before: HashMap<u32, u64> = times().into_iter().collect();
    let mut at = Instant::now();
    let mut names: HashMap<u32, String> = HashMap::new();
    loop {
        std::thread::sleep(EVERY);
        let now = times();
        let span = at.elapsed();
        at = Instant::now();
        let busy = busiest(&before, &now, span);
        before = now.into_iter().collect();
        let all: f64 = busy.iter().map(|b| b.1).sum::<f64>() / 100.0;
        if all < 0.05 {
            continue;
        }
        let named: Vec<String> = busy
            .iter()
            .take(NAMED)
            .map(|&(id, pct)| {
                let name = names.entry(id).or_insert_with(|| label(id));
                format!("{pct:.0}% {name}")
            })
            .collect();
        tracing::info!(
            "threads' processor time, last {:.0} s, as shares of one core: all {} threads {all:.1} cores; busiest: {}",
            span.as_secs_f64(),
            busy.len(),
            named.join("; ")
        );
        // Names of threads gone are forgotten.
        names.retain(|id, _| before.contains_key(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_are_of_one_core_over_the_span() {
        let before: HashMap<u32, u64> = [(1, 0), (2, 1_000_000), (3, 5)].into_iter().collect();
        // Over 10 s: thread 1 used 10 s (a full core), thread 2 used 2.5 s, thread 3 nothing,
        // thread 4 is new (counted from its first look).
        let now = [(1, 100_000_000), (2, 26_000_000), (3, 5), (4, 7)];
        let b = busiest(&before, &now, Duration::from_secs(10));
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].0, 1);
        assert!((b[0].1 - 100.0).abs() < 1e-6);
        assert!((b[1].1 - 25.0).abs() < 1e-6);
    }
}
