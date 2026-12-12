use std::collections::HashMap;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, GetThreadPriority, SetThreadPriority, THREAD_PRIORITY,
    THREAD_PRIORITY_ABOVE_NORMAL,
};

type PhaseKey = (u32, usize);
type Average = (u32, u32);
static TIMES: OnceLock<Mutex<HashMap<PhaseKey, Average>>> = OnceLock::new();
static BASE: AtomicUsize = AtomicUsize::new(0);
static POP: AtomicUsize = AtomicUsize::new(0);
static START: OnceLock<Instant> = OnceLock::new();
static CAPTURE: Mutex<Capture> = Mutex::new(Capture {
    rows: Vec::new(),
    written: false,
});

struct Sample {
    phase: u32,
    thread: u32,
    start: u64,
    span: u64,
}

struct Capture {
    rows: Vec<Sample>,
    written: bool,
}

fn enabled(name: &str) -> bool {
    std::env::var(name).is_ok_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "on" | "true" | "yes"
        )
    })
}

fn scheduling() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| enabled("LARP_LPT_DYNAMIC_POP"))
}

fn boosting() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| enabled("LARP_RT_PHASE_BOOST"))
}

fn capture_frame() -> Option<u64> {
    static FRAME: OnceLock<Option<u64>> = OnceLock::new();
    *FRAME.get_or_init(|| std::env::var("LARP_GANTT_FRAME").ok()?.parse().ok())
}

pub fn active() -> bool {
    scheduling() || boosting() || capture_frame().is_some()
}

pub fn install(hash: &str, base: usize) {
    if !scheduling() || larp_game::hooks::hooks(hash).is_none() {
        return;
    }
    BASE.store(base, Ordering::Release);
    // Original call to the queue's lock routine, checked before replacement.
    let site = base + 0x43c42ac;
    let original = [0xe8, 0x8f, 0x73, 0xad, 0x00];
    match unsafe {
        larp_loader::call_site(site, &original, acquire_and_promote as *const () as usize)
    } {
        Ok(()) => tracing::info!("phase scheduler: bounded promotion of measured ready work"),
        Err(error) => {
            tracing::warn!(%error, "phase scheduler: worker queue hook could not be installed")
        }
    }
}

unsafe fn queued_phase(task: usize) -> Option<(PhaseKey, bool)> {
    if task == 0 {
        return None;
    }
    // A queued task owns a phase record until it is popped under the title mutex.
    let phase = unsafe { (task as *const usize).read() };
    if phase == 0 {
        return None;
    }
    let dep = unsafe { (phase as *const usize).read() };
    let ready = dep == 0 || {
        // The title's dependency word is kept alive by the queued phase.
        unsafe { (&*(dep as *const std::sync::atomic::AtomicI32)).load(Ordering::Acquire) < 0 }
    };
    let key = unsafe {
        (
            ((phase + 0x1c) as *const u32).read(),
            ((phase + 8) as *const usize).read(),
        )
    };
    Some((key, ready))
}

extern "system" fn acquire_and_promote(mutex: usize) -> usize {
    let base = BASE.load(Ordering::Acquire);
    // The validated call site originally calls this exact routine.
    let lock: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(base + 0x4e9b640) };
    let result = lock(mutex);
    // Give FIFO at least three of every four opportunities. Use a small
    // window so a promotion cannot cross a wave marker or starve the tail.
    if POP.fetch_add(1, Ordering::Relaxed) & 3 != 0 {
        return result;
    }
    let Some(times) = TIMES.get().and_then(|map| map.try_lock().ok()) else {
        return result;
    };
    unsafe {
        // These are the queue indices and its 128-entry ring on this exact
        // title. The lock taken above protects the entire inspection and move.
        let count = ((base + 0x9c3be50) as *const u32).read() as usize;
        let read = ((base + 0x9c3be4c) as *const u32).read() as usize;
        if !(2..=127).contains(&count) || read >= 128 {
            return result;
        }
        let ring = (base + 0x9c3ba30) as *mut usize;
        let slot = |index: usize| ring.add((read + 1 + index) & 127);
        let Some((head, head_ready)) = queued_phase(slot(0).read()) else {
            return result;
        };
        let head_cost = if head_ready {
            times.get(&head).map_or(0, |value| value.0)
        } else {
            0
        };
        let mut best = (0, head_cost.saturating_add(750).max(2_000));
        for index in 1..count.min(8) {
            let Some((key, ready)) = queued_phase(slot(index).read()) else {
                break;
            };
            if ready
                && let Some(&(cost, samples)) = times.get(&key)
                && samples >= 3
                && cost > best.1
            {
                best = (index, cost);
            }
        }
        if best.0 != 0 {
            let task = slot(best.0).read();
            for index in (1..=best.0).rev() {
                slot(index).write(slot(index - 1).read());
            }
            slot(0).write(task);
        }
    }
    result
}

struct Priority(THREAD_PRIORITY);

impl Priority {
    fn raise(id: u32) -> Option<Self> {
        if id != 78 || !boosting() {
            return None;
        }
        unsafe {
            let thread = GetCurrentThread();
            let original = GetThreadPriority(thread);
            if original == i32::MAX || original >= THREAD_PRIORITY_ABOVE_NORMAL.0 {
                return None;
            }
            SetThreadPriority(thread, THREAD_PRIORITY_ABOVE_NORMAL).ok()?;
            Some(Self(THREAD_PRIORITY(original)))
        }
    }
}

impl Drop for Priority {
    fn drop(&mut self) {
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), self.0) };
    }
}

pub fn measure<T>(phase: usize, id: u32, run: impl FnOnce() -> T) -> T {
    let _priority = Priority::raise(id);
    let wanted = capture_frame();
    let current = wanted.map(|_| larp_hle::frame::current());
    if let Some((target, now)) = wanted.zip(current)
        && now > target.saturating_add(1)
    {
        write_capture(target);
    }
    let capturing = wanted.is_some() && wanted == current;
    if !capturing && !scheduling() {
        return run();
    }
    let begin = Instant::now();
    let origin = capturing.then(|| *START.get_or_init(|| begin));
    let key = if scheduling() {
        // The supported phase record holds the implementation address at +8.
        Some((id, unsafe {
            ((phase + 8) as *const usize).read_unaligned()
        }))
    } else {
        None
    };
    let result = run();
    let elapsed = begin.elapsed().as_micros().min(u128::from(u64::MAX)) as u64;
    let micros = elapsed.min(100_000) as u32;
    if let Some(key) = key {
        let mut times = TIMES
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if times.len() < 512 || times.contains_key(&key) {
            let (average, samples) = times.entry(key).or_insert((micros, 0));
            *average = (7 * *average + micros) / 8;
            *samples = samples.saturating_add(1);
        }
    }
    if let Some(origin) = origin {
        let start = begin.saturating_duration_since(origin).as_micros() as u64;
        let mut capture = CAPTURE.lock().unwrap_or_else(|e| e.into_inner());
        if !capture.written && capture.rows.len() < 16_384 {
            capture.rows.push(Sample {
                phase: id,
                thread: unsafe { GetCurrentThreadId() },
                start,
                span: elapsed,
            });
        }
    }
    result
}

fn write_capture(frame: u64) {
    let rows = {
        let mut capture = CAPTURE.lock().unwrap_or_else(|e| e.into_inner());
        if capture.written || capture.rows.is_empty() {
            return;
        }
        capture.written = true;
        std::mem::take(&mut capture.rows)
    };
    let path = std::env::var_os("LARP_GANTT_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("logs/phases-{frame}.csv")));
    let write = || -> std::io::Result<()> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = BufWriter::new(std::fs::File::create_new(&path)?);
        writeln!(out, "frame,thread,phase,start_us,duration_us")?;
        for row in &rows {
            writeln!(
                out,
                "{frame},{},{},{},{}",
                row.thread, row.phase, row.start, row.span
            )?;
        }
        out.flush()
    };
    match write() {
        Ok(()) => tracing::info!(path = %path.display(), "phase trace written"),
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "phase trace could not be written")
        }
    }
}

pub fn finish() {
    if let Some(frame) = capture_frame() {
        write_capture(frame);
    }
}
