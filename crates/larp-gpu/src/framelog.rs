//! The frame log (`LARP_FRAME_LOG=<file.csv>`; nothing otherwise): one CSV
//! row for each of the title's frames that reaches the host's present, for
//! benchmarks that need every frame and not the overlay's last minute
//! (1% lows, the 99th percentile, frames past 50 ms, the longest run of
//! frames past a 33.3 ms budget, and memory that grows lap after lap).
//! `tools/benchstats.py` reads it.
//!
//! The present's thread does a clock read, four atomic loads and a push
//! under a lock no other hot path takes. The memory figures are sampled by
//! the log's own thread every [`SAMPLE`] (the card's two segment groups,
//! the process's and the PC's memory) and carried on each row as of the
//! last sample, so the present makes no call into the system for them. The
//! same thread writes the rows out every [`SAMPLE`]; a run killed loses at
//! most that much.
//!
//! Columns: `t_ms` since the first frame logged, `frame_ms` since the frame
//! before, the title's frame token, host pipelines made or loaded so far
//! and those being made or waited for now (a pipeline made during play is
//! a hitch's usual cause), what the frame's title threads were held by
//! pipelines not made at their draw or dispatch (ms over all threads, of it
//! ms making one themselves, and the draws so held; held less made is the
//! wait for the workers), then as of the last sample: the card's budget
//! and use, the PC's memory shared with the card in use (the card's
//! overflow: past the budget the system moves resources there), the
//! process's private memory resident and committed, the PC's physical
//! memory free, and the process's page faults since the sample before
//! (soft and hard together), all in MB but the faults.

use std::io::Write as _;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How often the memory is sampled and the rows written.
const SAMPLE: Duration = Duration::from_millis(250);

/// One row, before it is written.
struct Row {
    t_us: u64,
    frame_us: u32,
    token: u64,
    pipelines: u64,
    pending: u64,
    held_us: u64,
    made_here_us: u64,
    held_draws: u64,
    /// The card memory governor's state (`crate::cardmem::governor::State`) and what it gave back this frame.
    vram_state: u8,
    trimmed_kb: u64,
    /// VRAM trimming on (`crate::cardmem::trimming`), and its budget-driven give-backs this frame.
    trimming: bool,
    trim_events: u64,
    /// Pictures shown to this frame (1, or 2 to 4 with frame generation): rendered and
    /// displayed rates apart (`displayed fps = shown / frame_ms`).
    shown: u32,
}

/// Trim events at the last row.
static TRIM_EVENTS_BEFORE: AtomicU64 = AtomicU64::new(0);

/// What the governor had given back at the last row, in bytes.
static TRIMMED_BEFORE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

struct Log {
    rows: Mutex<Vec<Row>>,
    started: Instant,
    /// The last frame's time and `crate::pipeline::title_held` then.
    last: Mutex<Option<(Instant, [u64; 3])>>,
}

/// The memory as of the last sample, MB (faults as a count).
static MEMORY: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
const CARD_BUDGET: usize = 0;
const CARD_USED: usize = 1;
const SHARED_USED: usize = 2;
const PRIVATE_RESIDENT: usize = 3;
const COMMITTED: usize = 4;
const PHYS_FREE: usize = 5;
const FAULTS: usize = 6;
const FAULTS_TOTAL: usize = 7;

static LOG: OnceLock<Option<Log>> = OnceLock::new();

fn log() -> Option<&'static Log> {
    LOG.get_or_init(|| {
        let path = std::env::var_os("LARP_FRAME_LOG").filter(|v| !v.is_empty())?;
        let path = std::path::PathBuf::from(path);
        let file = match std::fs::File::create(&path) {
            Ok(f) => f,
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "frame log: cannot be made; no frames are logged");
                return None;
            }
        };
        let started = std::thread::Builder::new().name("frame log".into()).spawn(move || writer(file));
        if started.is_err() {
            return None;
        }
        tracing::info!(path = %path.display(), "frame log: every frame is logged (LARP_FRAME_LOG)");
        Some(Log { rows: Mutex::new(Vec::with_capacity(4096)), started: Instant::now(), last: Mutex::new(None) })
    })
    .as_ref()
}

/// One of the title's frames reached the host's present.
pub(crate) fn frame() {
    let Some(log) = log() else { return };
    let now = Instant::now();
    let held = crate::pipeline::title_held();
    let before = log.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner).replace((now, held));
    let Some((before, held_before)) = before else { return };
    let [made, loaded, making, waiting] = crate::pipeline::host_counts();
    let (vram_state, trimmed_mb) = crate::cardmem::governor::log_columns();
    let row = Row {
        t_us: now.duration_since(log.started).as_micros() as u64,
        frame_us: now.duration_since(before).as_micros().min(u128::from(u32::MAX)) as u32,
        token: crate::frame::current(),
        pipelines: made + loaded,
        pending: making + waiting,
        held_us: held[0].saturating_sub(held_before[0]) / 1000,
        made_here_us: held[1].saturating_sub(held_before[1]) / 1000,
        held_draws: held[2].saturating_sub(held_before[2]),
        vram_state,
        trimmed_kb: {
            let total = (trimmed_mb * 1024.0) as u64;
            total.saturating_sub(TRIMMED_BEFORE.swap(total, Relaxed))
        },
        shown: crate::dlssfg::shown_each(),
        trimming: crate::cardmem::trim_events().1,
        trim_events: {
            let total = crate::cardmem::trim_events().0;
            total.saturating_sub(TRIM_EVENTS_BEFORE.swap(total, Relaxed))
        },
    };
    log.rows.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(row);
}

fn writer(file: std::fs::File) {
    let mut out = std::io::BufWriter::with_capacity(1 << 20, file);
    let _ = writeln!(
        out,
        "t_ms,frame_ms,token,pipelines,pipelines_pending,pipeline_held_ms,pipeline_made_here_ms,pipeline_held_draws,card_budget_mb,card_used_mb,shared_used_mb,\
         private_resident_mb,committed_mb,phys_free_mb,page_faults,vram_state,trimmed_mb,vram_trimming,trim_events,shown_per_frame"
    );
    let mut taken = Vec::with_capacity(4096);
    loop {
        std::thread::sleep(SAMPLE);
        sample();
        let Some(log) = LOG.get().and_then(Option::as_ref) else { continue };
        std::mem::swap(&mut taken, &mut *log.rows.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        let m = MEMORY.each_ref().map(|v| v.load(Relaxed));
        for r in taken.drain(..) {
            let _ = writeln!(
                out,
                "{:.3},{:.3},{},{},{},{:.3},{:.3},{},{},{},{},{},{},{},{},{},{:.1},{},{},{}",
                r.t_us as f64 / 1000.0,
                f64::from(r.frame_us) / 1000.0,
                r.token,
                r.pipelines,
                r.pending,
                r.held_us as f64 / 1000.0,
                r.made_here_us as f64 / 1000.0,
                r.held_draws,
                m[CARD_BUDGET],
                m[CARD_USED],
                m[SHARED_USED],
                m[PRIVATE_RESIDENT],
                m[COMMITTED],
                m[PHYS_FREE],
                m[FAULTS],
                r.vram_state,
                r.trimmed_kb as f64 / 1024.0,
                u8::from(r.trimming),
                r.trim_events,
                r.shown,
            );
        }
        if out.flush().is_err() {
            tracing::warn!("frame log: a write failed; no more frames are logged");
            return;
        }
    }
}

/// Samples the memory into [`MEMORY`].
fn sample() {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mb = |b: u64| b >> 20;
    if let Some(g) = crate::host::host().and_then(|h| h.video_memory_groups()) {
        MEMORY[CARD_BUDGET].store(mb(g[0][0]), Relaxed);
        MEMORY[CARD_USED].store(mb(g[0][1]), Relaxed);
        MEMORY[SHARED_USED].store(mb(g[1][1]), Relaxed);
    }
    MEMORY[PRIVATE_RESIDENT].store(mb(crate::host::private_resident()), Relaxed);
    let mut c = PROCESS_MEMORY_COUNTERS { cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
    // SAFETY: our own process and a sized structure.
    if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) } != 0 {
        MEMORY[COMMITTED].store(mb(c.PagefileUsage as u64), Relaxed);
        let total = u64::from(c.PageFaultCount);
        let before = MEMORY[FAULTS_TOTAL].swap(total, Relaxed);
        MEMORY[FAULTS].store(if before == 0 { 0 } else { total.wrapping_sub(before) & 0xFFFF_FFFF }, Relaxed);
    }
    // SAFETY: plain data the call fills in.
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: a sized structure.
    if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
        MEMORY[PHYS_FREE].store(mb(m.ullAvailPhys), Relaxed);
    }
}
