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
//! (soft and hard together), all in MB but the faults, and the PC's pages
//! read back from disk a second (hard faults, every process: the sign of
//! memory paged out).
//!
//! At the end of a session ([`summary`], before the title suspends) the log
//! says in `play.log` how the session ran: the frames' times, their pacing,
//! and each long hitch with what was happening during it.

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
static MEMORY: [AtomicU64; 9] = [const { AtomicU64::new(0) }; 9];
const CARD_BUDGET: usize = 0;
const CARD_USED: usize = 1;
const SHARED_USED: usize = 2;
const PRIVATE_RESIDENT: usize = 3;
const COMMITTED: usize = 4;
const PHYS_FREE: usize = 5;
const FAULTS: usize = 6;
const FAULTS_TOTAL: usize = 7;
const PAGES_READ: usize = 8;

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

/// The writer's side: the file, and what the session's summary needs.
struct Out {
    file: std::io::BufWriter<std::fs::File>,
    taken: Vec<Row>,
    stats: Stats,
    failed: bool,
}

static OUT: Mutex<Option<Out>> = Mutex::new(None);

fn writer(file: std::fs::File) {
    let mut out = std::io::BufWriter::with_capacity(1 << 20, file);
    let _ = writeln!(
        out,
        "t_ms,frame_ms,token,pipelines,pipelines_pending,pipeline_held_ms,pipeline_made_here_ms,pipeline_held_draws,card_budget_mb,card_used_mb,shared_used_mb,\
         private_resident_mb,committed_mb,phys_free_mb,page_faults,vram_state,trimmed_mb,vram_trimming,trim_events,shown_per_frame,pages_read_per_s"
    );
    *OUT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
        Some(Out { file: out, taken: Vec::with_capacity(4096), stats: Stats::new(), failed: false });
    loop {
        std::thread::sleep(SAMPLE);
        sample();
        if !drain() {
            tracing::warn!("frame log: a write failed; no more frames are logged");
            return;
        }
    }
}

/// Writes the rows logged since the last time and counts them into the summary; false when a
/// write failed.
fn drain() -> bool {
    let Some(log) = LOG.get().and_then(Option::as_ref) else { return true };
    let mut guard = OUT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(o) = guard.as_mut() else { return true };
    if o.failed {
        return false;
    }
    let Out { file: out, taken, stats, .. } = o;
    std::mem::swap(taken, &mut *log.rows.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
    let m = MEMORY.each_ref().map(|v| v.load(Relaxed));
    let now_ms = log.started.elapsed().as_secs_f64() * 1e3;
    stats.sampled(now_ms, &m);
    {
        for r in taken.drain(..) {
            stats.frame(&r);
            let _ = writeln!(
                out,
                "{:.3},{:.3},{},{},{},{:.3},{:.3},{},{},{},{},{},{},{},{},{},{:.1},{},{},{},{}",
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
                m[PAGES_READ],
            );
        }
    }
    if out.flush().is_err() {
        o.failed = true;
        return false;
    }
    true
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
    if let Some(v) = pages_read() {
        MEMORY[PAGES_READ].store(v, Relaxed);
    }
    if crate::world_ram::spill_test() {
        crate::world_ram::spill_sample(
            MEMORY[CARD_BUDGET].load(Relaxed),
            MEMORY[CARD_USED].load(Relaxed),
            MEMORY[SHARED_USED].load(Relaxed),
            MEMORY[PHYS_FREE].load(Relaxed),
            MEMORY[PAGES_READ].load(Relaxed),
        );
    }
}

/// The PC's pages read from disk a second since the last call (`\Memory\Pages Input/sec`), from
/// the second call on.
fn pages_read() -> Option<u64> {
    use windows_sys::Win32::System::Performance::{
        PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE, PdhAddEnglishCounterW, PdhCollectQueryData, PdhGetFormattedCounterValue,
        PdhOpenQueryW,
    };
    // The query and its counter (handles kept as numbers; used on the writer's thread only).
    static QUERY: OnceLock<Option<(usize, usize)>> = OnceLock::new();
    let (query, counter) = (*QUERY.get_or_init(|| {
        let mut q = std::ptr::null_mut();
        let mut c = std::ptr::null_mut();
        let path: Vec<u16> = "\\Memory\\Pages Input/sec\0".encode_utf16().collect();
        // SAFETY: out-pointers to locals and a terminated path.
        unsafe {
            if PdhOpenQueryW(std::ptr::null(), 0, &mut q) != 0 || PdhAddEnglishCounterW(q, path.as_ptr(), 0, &mut c) != 0 {
                tracing::debug!("frame log: the PC's pages read from disk can't be counted here");
                return None;
            }
            PdhCollectQueryData(q);
        }
        Some((q as usize, c as usize))
    }))?;
    // SAFETY: the query and counter made above; a value the call fills in.
    unsafe {
        if PdhCollectQueryData(query as _) != 0 {
            return None;
        }
        let mut v: PDH_FMT_COUNTERVALUE = std::mem::zeroed();
        if PdhGetFormattedCounterValue(counter as _, PDH_FMT_DOUBLE, std::ptr::null_mut(), &mut v) != 0 {
            return None;
        }
        Some(v.Anonymous.doubleValue.max(0.0) as u64)
    }
}

/// A frame at least this long is a hitch the summary lists.
const HITCH_MS: f64 = 250.0;
/// Hitches the summary names one by one (the longest).
const LISTED: usize = 10;

/// One memory sample, for what happened during a hitch.
#[derive(Clone, Copy)]
struct Sampled {
    t_ms: f64,
    faults: u64,
    pages_read_per_s: u64,
    phys_free_mb: u64,
    shared_mb: u64,
}

#[derive(Clone, Copy, Debug)]
struct Hitch {
    end_ms: f64,
    ms: f64,
    held_ms: f64,
    made_here_ms: f64,
    pending: u64,
    /// Over the samples during it: the most pages read a second, the process's faults, the least
    /// RAM free and the most of the card's overflow in shared memory.
    pages_read_per_s: u64,
    faults: u64,
    phys_free_mb: u64,
    shared_mb: u64,
    /// Its end's sample is not in yet.
    open: bool,
}

impl Hitch {
    /// What most likely held the frame.
    fn cause(&self) -> &'static str {
        if self.held_ms >= self.ms * 0.4 {
            "pipelines being made"
        } else if self.pages_read_per_s >= 1000 {
            "memory read back from disk (paging)"
        } else if self.phys_free_mb > 0 && self.phys_free_mb < 500 {
            "RAM nearly full"
        } else {
            "not attributed (the game's own work, or loading)"
        }
    }
}

/// Bucketed times: 0.1 ms steps to 1 s.
struct Histogram(Vec<u32>, u64);

impl Histogram {
    fn new() -> Self {
        Self(vec![0; 10_000], 0)
    }
    fn add(&mut self, ms: f64) {
        let i = ((ms * 10.0) as usize).min(self.0.len() - 1);
        self.0[i] += 1;
        self.1 += 1;
    }
    /// The time below which `q` of them lie.
    fn quantile(&self, q: f64) -> f64 {
        if self.1 == 0 {
            return 0.0;
        }
        let want = ((self.1 as f64) * q).ceil().max(1.0) as u64;
        let mut seen = 0;
        for (i, n) in self.0.iter().enumerate() {
            seen += u64::from(*n);
            if seen >= want {
                return (i as f64 + 0.5) / 10.0;
            }
        }
        100_000.0
    }
}

/// The session's figures, kept by the writer.
struct Stats {
    frames: Histogram,
    changes: Histogram,
    last_ms: Option<f64>,
    /// Frames under a second, their time, and those over 33.3 / 50 ms; frames of a second or more.
    counted_ms: f64,
    over_33: u64,
    over_50: u64,
    stalls: u64,
    stall_ms: f64,
    hitches: Vec<Hitch>,
    hitch_count: u64,
    samples: std::collections::VecDeque<Sampled>,

    pages_peak: u64,
    free_least: u64,
}

impl Stats {
    fn new() -> Self {
        Self {
            frames: Histogram::new(),
            changes: Histogram::new(),
            last_ms: None,
            counted_ms: 0.0,
            over_33: 0,
            over_50: 0,
            stalls: 0,
            stall_ms: 0.0,
            hitches: Vec::new(),
            hitch_count: 0,
            samples: std::collections::VecDeque::new(),

            pages_peak: 0,
            free_least: u64::MAX,
        }
    }

    fn frame(&mut self, r: &Row) {
        let ms = f64::from(r.frame_us) / 1000.0;
        if ms < 1000.0 {
            self.frames.add(ms);
            self.counted_ms += ms;
            self.over_33 += u64::from(ms > 33.4);
            self.over_50 += u64::from(ms > 50.0);
            if let Some(last) = self.last_ms {
                self.changes.add((ms - last).abs());
            }
            self.last_ms = Some(ms);
        } else {
            self.stalls += 1;
            self.stall_ms += ms;
            self.last_ms = None;
        }
        if ms >= HITCH_MS {
            self.hitch_count += 1;
            let end_ms = r.t_us as f64 / 1000.0;
            let mut h = Hitch {
                end_ms,
                ms,
                held_ms: r.held_us as f64 / 1000.0,
                made_here_ms: r.made_here_us as f64 / 1000.0,
                pending: r.pending,
                pages_read_per_s: 0,
                faults: 0,
                phys_free_mb: u64::MAX,
                shared_mb: 0,
                open: true,
            };
            for s in &self.samples {
                h.take(s);
            }
            self.hitches.push(h);
            // Keep the longest (and the open ones, still being filled in).
            if self.hitches.len() > LISTED * 4 {
                self.hitches.sort_by(|a, b| b.open.cmp(&a.open).then(b.ms.total_cmp(&a.ms)));
                self.hitches.truncate(LISTED * 2);
            }
        }
    }

    /// A memory sample at `t_ms` since the log began.
    fn sampled(&mut self, t_ms: f64, m: &[u64; 9]) {
        let s = Sampled {
            t_ms,
            faults: m[FAULTS],
            pages_read_per_s: m[PAGES_READ],
            phys_free_mb: m[PHYS_FREE],
            shared_mb: m[SHARED_USED],
        };
        self.pages_peak = self.pages_peak.max(s.pages_read_per_s);
        if s.phys_free_mb > 0 {
            self.free_least = self.free_least.min(s.phys_free_mb);
        }
        self.samples.push_back(s);
        // A minute of samples covers any hitch the summary lists.
        while self.samples.front().is_some_and(|f| t_ms - f.t_ms > 60_000.0) {
            self.samples.pop_front();
        }
        for h in self.hitches.iter_mut().filter(|h| h.open) {
            h.take(&s);
            // The sample after its end closes it.
            if t_ms >= h.end_ms + SAMPLE.as_secs_f64() * 1e3 {
                h.open = false;
            }
        }
    }

    /// The summary's lines.
    fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        let n = self.frames.1;
        if n == 0 {
            return out;
        }
        let avg = n as f64 * 1000.0 / self.counted_ms.max(1.0);
        let (p50, p99) = (self.frames.quantile(0.5), self.frames.quantile(0.99));
        out.push(format!(
            "{n} frames over {:.0} s: {avg:.1} fps on average, frame time median {p50:.1} ms, 99th percentile {p99:.1} ms \
             (1% low {:.1} fps); {:.1}% of frames over 33.3 ms, {:.2}% over 50 ms",
            self.counted_ms / 1000.0,
            1000.0 / p99,
            self.over_33 as f64 * 100.0 / n as f64,
            self.over_50 as f64 * 100.0 / n as f64,
        ));
        out.push(format!(
            "pacing: change from one frame to the next median {:.1} ms, 95th percentile {:.1} ms, 99th {:.1} ms",
            self.changes.quantile(0.5),
            self.changes.quantile(0.95),
            self.changes.quantile(0.99),
        ));
        out.push(format!(
            "{} hitches of {HITCH_MS:.0} ms or more; {} stalls of a second or more ({:.1} s in all, loads among them); \
             the PC's pages read from disk peaked at {}/s; least RAM free {} MB",
            self.hitch_count,
            self.stalls,
            self.stall_ms / 1000.0,
            self.pages_peak,
            if self.free_least == u64::MAX { "?".to_owned() } else { self.free_least.to_string() },
        ));
        let mut longest = self.hitches.clone();
        longest.sort_by(|a, b| b.ms.total_cmp(&a.ms));
        let mut causes: Vec<(&str, u32)> = Vec::new();
        for h in &longest {
            match causes.iter_mut().find(|c| c.0 == h.cause()) {
                Some(c) => c.1 += 1,
                None => causes.push((h.cause(), 1)),
            }
        }
        if !causes.is_empty() {
            out.push(format!(
                "the {} longest hitches by cause: {}",
                longest.len(),
                causes.iter().map(|(c, n)| format!("{c} {n}")).collect::<Vec<_>>().join(", ")
            ));
        }
        for h in longest.iter().take(LISTED) {
            out.push(format!(
                "hitch at {:.1} s: {:.0} ms, {}: pipelines held the title {:.0} ms ({:.0} made on its own thread, {} pending), \
                 pages read from disk up to {}/s, the game's page faults {}, RAM free {} MB, card overflow in shared memory {} MB",
                (h.end_ms - h.ms) / 1000.0,
                h.ms,
                h.cause(),
                h.held_ms,
                h.made_here_ms,
                h.pending,
                h.pages_read_per_s,
                h.faults,
                if h.phys_free_mb == u64::MAX { "?".to_owned() } else { h.phys_free_mb.to_string() },
                h.shared_mb,
            ));
        }
        out
    }
}

impl Hitch {
    /// Counts in a sample that falls inside it (or the one right after its end).
    fn take(&mut self, s: &Sampled) {
        let after = SAMPLE.as_secs_f64() * 1e3;
        if s.t_ms < self.end_ms - self.ms || s.t_ms > self.end_ms + after {
            return;
        }
        self.pages_read_per_s = self.pages_read_per_s.max(s.pages_read_per_s);
        self.faults += s.faults;
        if s.phys_free_mb > 0 {
            self.phys_free_mb = self.phys_free_mb.min(s.phys_free_mb);
        }
        self.shared_mb = self.shared_mb.max(s.shared_mb);
    }
}

/// The session's summary into the log (`play.log`), with the rows still waiting written: at the
/// end of a session, before the title suspends (`larp_hle` `end_title`). Once.
pub fn summary() {
    crate::dlssfg::pacing::finish();
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if LOG.get().and_then(Option::as_ref).is_none() || SAID.swap(true, Relaxed) {
        return;
    }
    sample();
    drain();
    let guard = OUT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(o) = guard.as_ref() else { return };
    for line in o.stats.lines() {
        tracing::info!("session: {line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(t_ms: f64, frame_ms: f64, held_ms: f64) -> Row {
        Row {
            t_us: (t_ms * 1000.0) as u64,
            frame_us: (frame_ms * 1000.0) as u32,
            token: 0,
            pipelines: 0,
            pending: 0,
            held_us: (held_ms * 1000.0) as u64,
            made_here_us: 0,
            held_draws: 0,
            vram_state: 0,
            trimmed_kb: 0,
            trimming: false,
            trim_events: 0,
            shown: 1,
        }
    }

    fn mem(pages: u64, free: u64) -> [u64; 9] {
        let mut m = [0; 9];
        m[PAGES_READ] = pages;
        m[PHYS_FREE] = free;
        m
    }

    #[test]
    fn steady_frames_give_their_rate_and_pacing() {
        let mut s = Stats::new();
        for i in 0..300 {
            s.frame(&row(f64::from(i) * 33.3, 33.3, 0.0));
        }
        let lines = s.lines();
        assert!(lines[0].starts_with("300 frames over 10 s: 30.0 fps"), "{}", lines[0]);
        assert!(lines[1].contains("median 0.1 ms"), "{}", lines[1]);
        assert!(lines[2].starts_with("0 hitches"), "{}", lines[2]);
    }

    #[test]
    fn hitches_are_put_to_their_cause() {
        let mut s = Stats::new();
        s.sampled(900.0, &mem(10, 4000));
        // A frame held by pipelines.
        s.frame(&row(1000.0, 400.0, 350.0));
        s.sampled(1100.0, &mem(10, 4000));
        s.sampled(1400.0, &mem(10, 4000));
        // One with paging under it: samples in it read many pages.
        s.sampled(4000.0, &mem(9000, 300));
        s.sampled(5000.0, &mem(12000, 280));
        s.frame(&row(5200.0, 2000.0, 0.0));
        s.sampled(5300.0, &mem(100, 600));
        s.sampled(5600.0, &mem(100, 600));
        // One with nothing to tell.
        s.frame(&row(9000.0, 300.0, 0.0));
        s.sampled(9100.0, &mem(0, 5000));
        s.sampled(9400.0, &mem(0, 5000));
        let lines = s.lines().join("\n");
        assert!(lines.contains("3 hitches"), "{lines}");
        assert!(lines.contains("hitch at 3.2 s: 2000 ms, memory read back from disk (paging)"), "{lines}");
        assert!(lines.contains("hitch at 0.6 s: 400 ms, pipelines being made"), "{lines}");
        assert!(lines.contains("hitch at 8.7 s: 300 ms, not attributed"), "{lines}");
        assert!(lines.contains("least RAM free 280 MB"), "{lines}");
    }
}
