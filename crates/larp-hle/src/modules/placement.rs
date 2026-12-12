//! Which of the host's processors the title runs on.
//!
//! The console is uniform: eight cores of one kind with two hardware
//! threads each, seven of them the title's, which are the fourteen
//! processors its masks count. The title places its threads by those
//! numbers with `SetThreadGroupAffinity`, its only placement call (the five
//! recording threads share 8 to 12). On the console that only keeps groups
//! of threads apart; it says nothing about which of a host's cores are the
//! better ones, and a host has kinds: cores with a larger shared cache, or
//! cores of a faster class.
//!
//! `LARP_CORES` says what is done:
//! - `fast`, the default: the threads that run the title are bound to the
//!   host's better cores ([`better`]), with the layer's threads that do a
//!   frame's work beside them, and the title's masks are not passed on: the
//!   host's scheduler spreads those threads over those cores. Every other
//!   thread runs on all the processors the process was started with, so
//!   that compiles and writes do not take processors from the title's
//!   threads while the others idle: the layer's pipeline workers, its
//!   writers and watchers, the emulated console units (storage, XMA), and
//!   the host libraries' threads (the host D3D12's, the card driver's, the
//!   host's thread pool). The process itself is not bound: a thread's mask
//!   must lie inside its process's. A new thread starts with its process's
//!   mask, not its creator's (on Windows; Wine's server does the same), so
//!   each thread is bound by itself, before it runs anything of its own:
//!   - the title's main thread first thing (`spawn_main`'s start, [`title_thread`]);
//!   - every thread a title image creates: the title's `CreateThread` is
//!     this module's, which creates it suspended and binds it ([`CreateThread`]);
//!   - the layer's threads that run title code (the task queues' workers,
//!     delayed deliveries and completions, input callbacks, suspend
//!     routines) as each starts ([`title_thread`]);
//!   - the layer's frame threads as each starts (`larp_gpu::on_frame_thread`).
//!
//!   A mask a title image gives a thread with `SetThreadAffinityMask` (the
//!   video library's, for its own threads: one console processor) is not
//!   passed on either ([`SetThreadAffinityMask`]): it would take the thread
//!   off those cores, or put it on one processor of them.
//!
//!   A thread the card driver starts from the host's own side under Proton
//!   is not a Windows thread: it takes its creator's mask (Linux), which is
//!   all of the process's processors unless a bound thread created it. A host
//!   whose cores are all alike to the process binds nothing.
//! - `title`: the process is not bound, and a mask of console processors is
//!   translated: each console processor is one host core, taken in the
//!   host's order, and the thread may run on every hardware thread of the
//!   cores its mask names. (The call as it was put the five recording
//!   threads on two cores and a half on Windows, which numbers a core's two
//!   hardware threads next to each other: the other hardware thread of a
//!   recording thread's core busy for 76 to 84% of its running time, kernel
//!   traces.) A host that cannot give each console processor
//!   a core of its own gets no placement.
//! - `free`: nothing is bound and no mask is passed on.
#![allow(non_snake_case)]
// Title code calls this through its import table, passing pointers the real
// API would trust.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::c_void;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Mutex, OnceLock};

use crate::modules::files::host;
use crate::{HleModule, hle_export};

/// `GROUP_AFFINITY`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct GroupAffinity {
    mask: usize,
    group: u16,
    reserved: [u16; 3],
}

/// Processors the console gives a title, numbered from 0.
const CONSOLE_PROCESSORS: usize = 14;

/// Why the host has no core for each console processor.
#[derive(Clone, Copy)]
enum NoCores {
    /// The host would not describe its cores.
    NotTold,
    /// Its processors are in more than one group: a thread's mask names
    /// processors of one group only.
    Groups,
    /// It has this many cores of its fastest kind, fewer than the console
    /// has processors.
    Few(usize),
}

/// The host's cores of its fastest kind in the host's order, as the mask of
/// each core's processors: the first [`CONSOLE_PROCESSORS`] of them, one
/// for each console processor.
fn cores() -> &'static Result<[u64; CONSOLE_PROCESSORS], NoCores> {
    static CORES: OnceLock<Result<[u64; CONSOLE_PROCESSORS], NoCores>> = OnceLock::new();
    CORES.get_or_init(|| {
        let cores = host_cores();
        match &cores {
            Ok(cores) => tracing::info!(
                "thread placement: a console processor is a host core; console processors 0 to {} are the host's \
                 processors {}",
                CONSOLE_PROCESSORS - 1,
                cores.iter().map(|&core| listed(core)).collect::<Vec<_>>().join(", ")
            ),
            Err(why) => tracing::info!(
                "thread placement: the host has no core for each of the console's {CONSOLE_PROCESSORS} processors \
                 ({}); the title's placement of its threads is not passed on",
                match why {
                    NoCores::NotTold => "it would not describe its cores".to_owned(),
                    NoCores::Groups => "its processors are in more than one group".to_owned(),
                    NoCores::Few(cores) => format!("it has {cores} cores of its fastest kind"),
                }
            ),
        }
        cores
    })
}

/// `RelationProcessorCore`.
const CORE: u32 = 0;
/// `RelationCache`.
const CACHE: u32 = 2;

/// The host's description of itself by `relation`
/// (`GetLogicalProcessorInformationEx`): of each entry, its bytes.
fn described(relation: u32) -> Option<Vec<Vec<u8>>> {
    let describe = host!("kernel32.dll", "GetLogicalProcessorInformationEx": extern "system" fn(u32, *mut u8, *mut u32) -> i32);
    let mut len = 0u32;
    describe(relation, std::ptr::null_mut(), &mut len);
    // (In 8-byte words: the entries hold 8-byte masks.)
    let mut words = vec![0u64; (len as usize).div_ceil(8)];
    if len == 0 || describe(relation, words.as_mut_ptr().cast(), &mut len) == 0 {
        return None;
    }
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).take(len as usize).collect();
    let mut entries = Vec::new();
    let mut at = 0;
    while at + 8 <= bytes.len() {
        let size = word(&bytes, at + 4, 4) as usize;
        if size < 8 || at + size > bytes.len() {
            return None;
        }
        if word(&bytes, at, 4) as u32 == relation {
            entries.push(bytes[at..at + size].to_vec());
        }
        at += size;
    }
    Some(entries)
}

/// The `n` bytes of `bytes` at `at` as a number.
fn word(bytes: &[u8], at: usize, n: usize) -> u64 {
    bytes[at..at + n].iter().rev().fold(0u64, |v, &b| v << 8 | u64::from(b))
}

/// The host's cores: of each, its efficiency class and its processors.
fn classed_cores() -> Result<Vec<(u8, u64)>, NoCores> {
    /// A `SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX` of a core with one group:
    /// relationship and size, flags, efficiency class, 20 reserved bytes,
    /// the group count at 30, the group's mask at 32 and its number at 40.
    const ENTRY: usize = 48;
    let mut found = Vec::new();
    for entry in described(CORE).ok_or(NoCores::NotTold)? {
        if entry.len() < ENTRY {
            return Err(NoCores::NotTold);
        }
        if word(&entry, 30, 2) != 1 || word(&entry, 40, 2) != 0 {
            return Err(NoCores::Groups);
        }
        found.push((entry[9], word(&entry, 32, 8)));
    }
    Ok(found)
}

/// The host's better cores, as a mask of their processors: of its cores of
/// the fastest class, those under the largest third-level cache where the
/// sizes of those caches differ (a processor with the stacked cache on one
/// half of its cores), else all of that class. `None` where the host does
/// not describe its cores or has several processor groups.
fn better() -> Option<u64> {
    /// A cache's entry: its level at 8, its size at 12, its processors'
    /// mask at 40 and their group at 48.
    const ENTRY: usize = 56;
    let cores = classed_cores().ok()?;
    let fastest = cores.iter().map(|core| core.0).max()?;
    let fast = cores.iter().filter(|core| core.0 == fastest).fold(0, |all, core| all | core.1);
    // (size, the processors under it) of each third-level cache over them.
    let caches: Vec<(u64, u64)> = described(CACHE)
        .unwrap_or_default()
        .iter()
        .filter(|entry| entry.len() >= ENTRY && entry[8] == 3 && word(entry, 48, 2) == 0)
        .map(|entry| (word(entry, 12, 4), word(entry, 40, 8)))
        .filter(|cache| cache.1 & fast != 0)
        .collect();
    let largest = caches.iter().map(|cache| cache.0).max();
    let under = caches.iter().filter(|cache| Some(cache.0) == largest).fold(0, |all, cache| all | cache.1);
    Some(if under & fast != 0 { under & fast } else { fast })
}

/// What `LARP_CORES` asks for (the module's text).
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Fast,
    Title,
    Free,
}

/// The mode, read when first asked ([`start`]).
fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = match std::env::var("LARP_CORES").as_deref().map(str::trim) {
            Ok("title") => Mode::Title,
            Ok("free") => Mode::Free,
            Ok("fast") | Err(_) => Mode::Fast,
            Ok(other) => {
                tracing::warn!("thread placement: LARP_CORES={other} is none of fast, title and free; fast is used");
                Mode::Fast
            }
        };
        if mode == Mode::Free {
            tracing::info!("thread placement: LARP_CORES=free; nothing is bound");
        }
        mode
    })
}

/// Reads the mode and, in [`Mode::Fast`], which processors threads are
/// bound to, and has the layer's frame threads bound as they start. Called
/// once, before any title code runs.
pub fn start() {
    if bound_to().is_some() {
        larp_gpu::on_frame_thread(frame_thread);
        #[cfg(feature = "diagnostics")]
        larp_gpu::on_report(report);
    }
}

/// The processors the title's threads and the layer's frame threads are
/// bound to (the module's text): in [`Mode::Fast`] the host's better cores
/// within the process's processors, where they are fewer than those;
/// otherwise none, and nothing is bound.
fn bound_to() -> Option<usize> {
    static BOUND: OnceLock<Option<usize>> = OnceLock::new();
    *BOUND.get_or_init(|| if mode() == Mode::Fast { chosen() } else { None })
}

fn chosen() -> Option<usize> {
    let process = host!("kernel32.dll", "GetCurrentProcess": extern "system" fn() -> *mut c_void)();
    let get = host!("kernel32.dll", "GetProcessAffinityMask": extern "system" fn(*mut c_void, *mut usize, *mut usize) -> i32);
    let (mut allowed, mut system) = (0usize, 0usize);
    if get(process, &mut allowed, &mut system) == 0 {
        tracing::warn!("thread placement: the host would not say the process's processors; nothing is bound");
        return None;
    }
    let Some(better) = better() else {
        tracing::info!("thread placement: the host does not describe its cores in one group; nothing is bound");
        return None;
    };
    // (Inside what the process was started with.)
    let wanted = better & allowed as u64;
    if wanted == 0 || wanted == allowed as u64 {
        tracing::info!(
            processors = listed(allowed as u64),
            "thread placement: the host's cores are all alike to the process; nothing is bound"
        );
        return None;
    }
    tracing::info!(
        bound = listed(wanted),
        free = listed(allowed as u64),
        "thread placement: the title's threads and the layer's frame threads are bound to the host's better cores \
         as each starts; every other thread (pipeline compiles, the layer's writers, storage and XMA, the host \
         libraries' threads) runs on all of the process's processors"
    );
    // The pipeline workers leave the bound cores once the title's world
    // starts (`larp_gpu` `pipeline/make.rs`, `workers_to_spare_cores`).
    larp_gpu::pipeline::spare_cores(allowed & !(wanted as usize));
    Some(wanted as usize)
}

/// Whose a bound thread is.
#[derive(Clone, Copy)]
enum Side {
    Title,
    Layer,
}

/// Threads bound so far: the title's, the layer's frame threads; and binds
/// the host refused.
static BOUND_THREADS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// Binds `thread` to [`bound_to`]'s processors, if any.
fn bind(thread: *mut c_void, side: Side) {
    let Some(mask) = bound_to() else { return };
    let set = host!("kernel32.dll", "SetThreadAffinityMask": extern "system" fn(*mut c_void, usize) -> usize);
    if set(thread, mask) == 0 {
        if BOUND_THREADS[2].fetch_add(1, Relaxed) == 0 {
            tracing::warn!(
                error = %std::io::Error::last_os_error(),
                "thread placement: the host refused to bind a thread; it runs on all of the process's processors"
            );
        }
        return;
    }
    BOUND_THREADS[side as usize].fetch_add(1, Relaxed);
}

fn current_thread() -> *mut c_void {
    host!("kernel32.dll", "GetCurrentThread": extern "system" fn() -> *mut c_void)()
}

/// Binds the calling thread, one that runs title code, where the title's
/// threads run (the module's text), and gives it the console's floating
/// point mode ([`console_float_mode`]). Called first by such a thread.
pub fn title_thread() {
    console_float_mode();
    bind(current_thread(), Side::Title);
}

/// MXCSR's flush-to-zero (results) and denormals-are-zero (inputs) bits.
const FTZ_DAZ: u32 = 0x8000 | 0x0040;

/// Whether title threads get [`FTZ_DAZ`] (`LARP_DENORMALS`, from larp-dilih 1.2.3, after
/// GIMZZY's fork): unset, `flush` or `1` flush; `keep`, `0` or `off` leave the host's mode.
fn flush_denormals() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let flush = std::env::var("LARP_DENORMALS")
            .ok()
            .is_none_or(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "keep" | "0" | "off"));
        tracing::info!(flush, "title threads: denormal floats flushed to zero as on the console (LARP_DENORMALS)");
        flush
    })
}

/// Sets flush-to-zero and denormals-are-zero on the calling thread, as the
/// console runs title code. A Windows thread starts with both off, and the
/// title's audio (reverb tails, filters and voices fading out) then decays
/// into denormal floats, which the processor handles 10 to 100 times
/// slower: the more tails a session has left decaying, the more CPU the
/// mixer needs, until it misses its 5 ms blocks and the sound crackles
/// (after 20 to 30 minutes of play, the CPU time rising all the while).
pub fn console_float_mode() {
    if flush_denormals() {
        set_ftz_daz();
    }
}

/// [`FTZ_DAZ`] on for the calling thread.
fn set_ftz_daz() {
    #[cfg(target_arch = "x86_64")]
    {
        let mut csr = 0u32;
        // SAFETY: reads and writes this thread's SSE control word; only the
        // two denormal bits change.
        unsafe {
            std::arch::asm!("stmxcsr [{}]", in(reg) &raw mut csr, options(nostack));
            csr |= FTZ_DAZ;
            std::arch::asm!("ldmxcsr [{}]", in(reg) &raw const csr, options(nostack));
        }
    }
}

/// A title thread's start routine and its parameter, for [`title_start`].
struct Start {
    start: extern "system" fn(*mut c_void) -> u32,
    parameter: *mut c_void,
}

/// Where a title image's new thread starts: the console's floating point
/// mode first, then the title's own start routine.
extern "system" fn title_start(start: *mut c_void) -> u32 {
    // SAFETY: made by `CreateThread` below with `Box::into_raw`, for this
    // thread alone.
    let Start { start, parameter } = *unsafe { Box::from_raw(start.cast::<Start>()) };
    console_float_mode();
    start(parameter)
}

/// [`title_thread`] for a thread of the layer's that does a frame's work
/// (`larp_gpu::on_frame_thread`).
fn frame_thread() {
    bind(current_thread(), Side::Layer);
}

/// The report's line, when threads were bound since the last one.
#[cfg(feature = "diagnostics")]
fn report() {
    static SAID: Mutex<[u64; 3]> = Mutex::new([0; 3]);
    let now: [u64; 3] = std::array::from_fn(|i| BOUND_THREADS[i].load(Relaxed));
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if *said == now {
        return;
    }
    *said = now;
    tracing::debug!(
        "thread placement: bound to the better cores so far: {} title threads, {} of the layer's frame threads; \
         {} binds refused",
        now[0],
        now[1],
        now[2]
    );
}

/// `CREATE_SUSPENDED`.
const CREATE_SUSPENDED: u32 = 4;

/// A title image's new thread, bound where the title's threads run (the
/// module's text) before it runs: created suspended, bound, then let go
/// unless the title asked for it suspended.
pub extern "system" fn CreateThread(
    attributes: *const c_void,
    stack: usize,
    start: *const c_void,
    parameter: *mut c_void,
    flags: u32,
    id: *mut u32,
) -> *mut c_void {
    let create = host!("kernel32.dll", "CreateThread": extern "system" fn(*const c_void, usize, *const c_void, *mut c_void, u32, *mut u32) -> *mut c_void);
    // Which of the title's frame threads this is (its own start and block, before ours wraps them).
    let recording = record_side(start as usize, parameter as usize);
    // What it runs, for the thread time report (`larp_loader::report_thread_cpu`).
    let what = title_entry(start as usize, parameter as usize);
    // The title's start routine behind ours, which sets the console's
    // floating point mode first ([`title_start`]).
    let (start, parameter, wrapped) = if !start.is_null() && flush_denormals() {
        // SAFETY: the title passes a thread start routine.
        let routine = unsafe { std::mem::transmute::<*const c_void, extern "system" fn(*mut c_void) -> u32>(start) };
        let wrapped = Box::into_raw(Box::new(Start { start: routine, parameter }));
        (title_start as *const c_void, wrapped.cast::<c_void>(), Some(wrapped))
    } else {
        (start, parameter, None)
    };
    let free_if_not_made = |thread: *mut c_void| {
        if thread.is_null()
            && let Some(wrapped) = wrapped
        {
            // SAFETY: no thread was made to take it.
            drop(unsafe { Box::from_raw(wrapped) });
        }
        thread
    };
    let noted = |thread: *mut c_void| {
        if !thread.is_null()
            && let Some(what) = what.clone()
        {
            let tid = host!("kernel32.dll", "GetThreadId": extern "system" fn(*mut c_void) -> u32)(thread);
            larp_loader::note_thread(tid, what);
        }
        thread
    };
    if bound_to().is_none() && recording.is_none() {
        return noted(free_if_not_made(create(attributes, stack, start, parameter, flags, id)));
    }
    let thread = noted(free_if_not_made(create(attributes, stack, start, parameter, flags | CREATE_SUSPENDED, id)));
    if thread.is_null() {
        return thread;
    }
    if bound_to().is_some() {
        bind(thread, Side::Title);
    }
    if let Some(kind) = recording {
        raise_recording(thread, kind);
    }
    if flags & CREATE_SUSPENDED == 0 {
        host!("kernel32.dll", "ResumeThread": extern "system" fn(*mut c_void) -> u32)(thread);
    }
    thread
}

/// A title image's mask for a thread: in [`Mode::Fast`] not passed on (the
/// module's text; the answer is the mask the thread is taken to have, the
/// better cores); in the other modes the host's call as it is.
pub extern "system" fn SetThreadAffinityMask(thread: *mut c_void, mask: usize) -> usize {
    static SAID: std::sync::Once = std::sync::Once::new();
    match bound_to() {
        Some(bound) => {
            SAID.call_once(|| {
                tracing::debug!(
                    asked = listed(mask as u64),
                    "thread placement: a title image places a thread with SetThreadAffinityMask; not passed on"
                )
            });
            bound
        }
        None => host!("kernel32.dll", "SetThreadAffinityMask": extern "system" fn(*mut c_void, usize) -> usize)(thread, mask),
    }
}

fn host_cores() -> Result<[u64; CONSOLE_PROCESSORS], NoCores> {
    // (efficiency class, the core's processors)
    let found = classed_cores()?;
    // On a host with two kinds of core, the faster kind (the higher class).
    let fastest = found.iter().map(|core| core.0).max().ok_or(NoCores::NotTold)?;
    let mut masks: Vec<u64> = found.iter().filter(|core| core.0 == fastest && core.1 != 0).map(|core| core.1).collect();
    masks.sort_unstable_by_key(|mask| mask.trailing_zeros());
    if masks.len() < CONSOLE_PROCESSORS {
        return Err(NoCores::Few(masks.len()));
    }
    Ok(std::array::from_fn(|k| masks[k]))
}

/// The processors of `mask` as text: "8-12", "0-7, 13".
fn listed(mask: u64) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut n = 0;
    while n < 64 {
        if mask >> n & 1 == 0 {
            n += 1;
            continue;
        }
        let first = n;
        while n < 64 && mask >> n & 1 == 1 {
            n += 1;
        }
        out.push(if n - 1 == first { format!("{first}") } else { format!("{first}-{}", n - 1) });
    }
    out.join(", ")
}

/// What the layer does with a mask the title places a thread with, in
/// [`Mode::Title`].
enum Placed {
    /// A mask of console processors: these host processors.
    Host(u64),
    /// A mask of console processors on a host with no core for each: the
    /// thread is not placed.
    Dropped,
    /// Not console processors (no processor, or one past the console's:
    /// the title's mask of "all", which it makes from the host's own
    /// count): to the host as it is.
    AsItIs,
}

fn placed(mask: u64) -> Placed {
    if mask == 0 || mask >> CONSOLE_PROCESSORS != 0 {
        return Placed::AsItIs;
    }
    match cores() {
        Ok(cores) => Placed::Host(
            (0..CONSOLE_PROCESSORS).filter(|k| mask >> k & 1 == 1).fold(0, |host, k| host | cores[k]),
        ),
        Err(_) => Placed::Dropped,
    }
}

/// Says each mask of console processors the title places threads with once,
/// with what became of it.
fn said(mask: u64, host: Option<u64>, done: bool) {
    static SAID: Mutex<Vec<u64>> = Mutex::new(Vec::new());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if said.contains(&mask) {
        return;
    }
    said.push(mask);
    match host {
        Some(host) => tracing::debug!(
            console = listed(mask),
            host = listed(host),
            accepted = done,
            "thread placement: the title places a thread on console processors; it runs on the host's"
        ),
        None => tracing::debug!(console = listed(mask), "thread placement: the title places a thread on console processors; not passed on"),
    }
}

/// The title's placement of a thread: not passed on, or translated from the
/// console's processors to the host's, by the mode (the module's text).
pub extern "system" fn SetThreadGroupAffinity(
    thread: *mut c_void,
    affinity: *const GroupAffinity,
    previous: *mut GroupAffinity,
) -> i32 {
    let set = host!("kernel32.dll", "SetThreadGroupAffinity": extern "system" fn(*mut c_void, *const GroupAffinity, *mut GroupAffinity) -> i32);
    if affinity.is_null() {
        return set(thread, affinity, previous);
    }
    // SAFETY: the title passes a `GROUP_AFFINITY`.
    let asked = unsafe { affinity.read_unaligned() };
    let placed = if mode() == Mode::Title { placed(asked.mask as u64) } else { Placed::Dropped };
    match placed {
        Placed::AsItIs => set(thread, affinity, previous),
        Placed::Host(mask) => {
            // (The group as the title has it: it reads the thread's own
            // first, and the cores are all of group 0.)
            let host = GroupAffinity { mask: mask as usize, ..asked };
            let done = set(thread, &host, previous);
            said(asked.mask as u64, Some(mask), done != 0);
            done
        }
        Placed::Dropped => {
            said(asked.mask as u64, None, true);
            if previous.is_null() {
                return 1;
            }
            // What the thread has, as the call would have told it.
            let get = host!("kernel32.dll", "GetThreadGroupAffinity": extern "system" fn(*mut c_void, *mut GroupAffinity) -> i32);
            get(thread, previous)
        }
    }
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "placement",
        dlls: &[
            "kernel32.dll",
            "kernelbase.dll",
            "api-ms-win-core-processtopology-*",
            "api-ms-win-core-processthreads-*",
        ],
        exports: vec![
            hle_export!(SetThreadGroupAffinity),
            hle_export!(SetThreadAffinityMask),
            hle_export!(CreateThread),
            hle_export!(SetThreadPriority),
            hle_export!(SetProcessPriorityBoost),
        ],
    }
}

// ---- The recording side's priority and the wake boost (after larp-dilih 1.2.3, from GIMZZY's
// larp fork v3.0.0: `LARP_RECORD_SIDE`'s `priority` part and `LARP_PRIORITY_BOOST=keep`) ----
//
// The title asks its render thread above normal (9) and its recording threads normal (8), under
// its job pools at highest (10): on the console they have cores of their own; here they share the
// better cores with the pools and lose to them when every core is busy, and a frame waits for its
// recording. dilih measured frames over 50 ms going from 20.6 and 15.5 a minute to 0.4 and 2.6
// with this and the boost (their hardware). The title also turns the host's wake boost off for the
// whole process at its start (0x1421b5cf7), so a thread woken by an event waits its turn.
//
// How a thread is told apart [dilih's notes on the exe]: every frame thread is made by one
// function that hands `CreateThread` one start (a trampoline) and a block whose first word is the
// thread's entry. The trampoline's bytes are checked first; a different exe sorts nothing.

/// `Thread_Trampoline`'s offset in the title, its first bytes (push rsi; sub rsp, 20h;
/// mov rdx, gs:[58h]; mov rsi, rcx; mov rax, [rcx+10h]), and the entries of the render thread and
/// of the recording threads. Checked against game_scarlett_master.exe b99f876b.
const TRAMPOLINE: usize = 0x2215ea0;
const TRAMPOLINE_BYTES: [u8; 21] = [
    0x56, 0x48, 0x83, 0xec, 0x20, 0x65, 0x48, 0x8b, 0x14, 0x25, 0x58, 0x00, 0x00, 0x00, 0x48, 0x89, 0xce, 0x48, 0x8b, 0x41, 0x10,
];
const RENDER_ENTRY: usize = 0x23cefb0;
const RECORDER_ENTRY: usize = 0x43c4140;
/// `THREAD_PRIORITY_HIGHEST`, the job pools' level; the background-mode values, which are no level.
const HIGHEST: i32 = 2;
const BACKGROUND_MODES: [i32; 2] = [0x10000, 0x20000];

/// A frame thread of the recording side.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Recording {
    Render,
    Recorder,
}

/// Whether the recording side is held at the job pools' level (`LARP_RECORD_PRIORITY`, on unless `0`).
fn record_priority_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LARP_RECORD_PRIORITY").map_or(true, |v| v.trim() != "0");
        tracing::info!(
            on,
            "title threads: the render thread and the recording threads held at the job pools' priority (highest) \
             (LARP_RECORD_PRIORITY=0: as the title asks)"
        );
        on
    })
}

/// Whether the trampoline's bytes are the exe's: as on disk, or with its `mov rdx, gs:[58h]`
/// rewritten by the loader's static-TLS redirection (`call thunk; nop4`).
fn trampoline_known(bytes: &[u8; 21]) -> bool {
    let redirected = bytes[..5] == TRAMPOLINE_BYTES[..5]
        && bytes[5] == 0xe8
        && bytes[10..14] == [0x0f, 0x1f, 0x40, 0x00]
        && bytes[14..] == TRAMPOLINE_BYTES[14..];
    *bytes == TRAMPOLINE_BYTES || redirected
}

/// Which recording-side entry `rva` is.
fn recording_entry(rva: usize) -> Option<Recording> {
    match rva {
        RENDER_ENTRY => Some(Recording::Render),
        RECORDER_ENTRY => Some(Recording::Recorder),
        _ => None,
    }
}

/// `N` bytes of this process at `at`, or None where they cannot be read.
fn read_own<const N: usize>(at: usize) -> Option<[u8; N]> {
    if at == 0 {
        return None;
    }
    let process = host!("kernel32.dll", "GetCurrentProcess": extern "system" fn() -> *mut c_void)();
    let rpm = host!("kernel32.dll", "ReadProcessMemory": extern "system" fn(*mut c_void, *const c_void, *mut c_void, usize, *mut usize) -> i32);
    let mut buf = [0u8; N];
    let mut got = 0usize;
    (rpm(process, at as *const c_void, buf.as_mut_ptr().cast(), N, &mut got) != 0 && got == N).then_some(buf)
}

/// What a title thread runs, as `title+<rva>` (through the title's thread trampoline, the entry
/// its block names): the thread time report's name for it.
fn title_entry(start: usize, parameter: usize) -> Option<String> {
    let base = crate::runtime::main_image()?;
    let rva = |at: usize| at.checked_sub(base).filter(|&r| r < 0x1000_0000);
    let entry = if rva(start) == Some(TRAMPOLINE) {
        read_own::<8>(parameter).map(usize::from_le_bytes).and_then(rva)
    } else {
        rva(start)
    }?;
    let kind = match recording_entry(entry) {
        Some(Recording::Render) => " (render)",
        Some(Recording::Recorder) => " (recorder)",
        None => "",
    };
    Some(format!("title+{entry:#x}{kind}"))
}

/// The recording-side thread a title `CreateThread` makes, if it is one and the switch is on.
fn record_side(start: usize, parameter: usize) -> Option<Recording> {
    if !record_priority_on() {
        return None;
    }
    let base = crate::runtime::main_image()?;
    if start != base + TRAMPOLINE {
        return None;
    }
    static KNOWN: OnceLock<bool> = OnceLock::new();
    let known = *KNOWN.get_or_init(|| {
        let known = read_own::<21>(base + TRAMPOLINE).is_some_and(|b| trampoline_known(&b));
        if !known {
            tracing::warn!("title threads: the thread trampoline is not this exe's; the recording side keeps the title's priorities");
        }
        known
    });
    if !known {
        return None;
    }
    recording_entry(usize::from_le_bytes(read_own::<8>(parameter)?).wrapping_sub(base))
}

/// Ids of the recording-side threads, and how often the title asked one another level.
static RECORDING: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static RECORDING_SEEN: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static HELD: AtomicU64 = AtomicU64::new(0);

/// Raises a new recording-side thread to the job pools' level before it runs.
fn raise_recording(thread: *mut c_void, kind: Recording) {
    let id = host!("kernel32.dll", "GetThreadId": extern "system" fn(*mut c_void) -> u32)(thread);
    if id != 0 {
        RECORDING.lock().unwrap_or_else(|e| e.into_inner()).push(id);
    }
    let seen = RECORDING_SEEN[kind as usize].fetch_add(1, Relaxed) + 1;
    let done = host!("kernel32.dll", "SetThreadPriority": extern "system" fn(*mut c_void, i32) -> i32)(thread, HIGHEST);
    if seen == 1 || kind == Recording::Recorder && seen.is_power_of_two() {
        tracing::info!(?kind, seen, done = done != 0, "title threads: a recording-side thread held at highest priority");
    }
}

/// The title's `SetThreadPriority`: a recording-side thread is held at the job pools' level
/// whatever level is asked (counted); every other call as it is.
pub extern "system" fn SetThreadPriority(thread: *mut c_void, priority: i32) -> i32 {
    let set = host!("kernel32.dll", "SetThreadPriority": extern "system" fn(*mut c_void, i32) -> i32);
    if !BACKGROUND_MODES.contains(&priority) && priority != HIGHEST && record_priority_on() {
        let id = host!("kernel32.dll", "GetThreadId": extern "system" fn(*mut c_void) -> u32)(thread);
        if id != 0 && RECORDING.lock().unwrap_or_else(|e| e.into_inner()).contains(&id) {
            if HELD.fetch_add(1, Relaxed) == 0 {
                tracing::info!(asked = priority, "title threads: the title asked a recording-side thread another priority; held at highest");
            }
            return set(thread, HIGHEST);
        }
    }
    set(thread, priority)
}

/// Whether the title's request to turn the wake boost off is answered done and not passed on
/// (`LARP_PRIORITY_BOOST`, `keep` unless `0` or `off`).
fn keep_boost() -> bool {
    static KEEP: OnceLock<bool> = OnceLock::new();
    *KEEP.get_or_init(|| std::env::var("LARP_PRIORITY_BOOST").map_or(true, |v| !matches!(v.trim(), "0" | "off")))
}

/// The title's `SetProcessPriorityBoost`: asking the boost off is answered done and not passed on
/// under `keep`, so the process keeps Windows' wake boost as any other; anything else as asked.
pub extern "system" fn SetProcessPriorityBoost(process: *mut c_void, disable: i32) -> i32 {
    let keep = keep_boost();
    tracing::info!(
        disable,
        kept = keep && disable != 0,
        "title threads: the title's SetProcessPriorityBoost (LARP_PRIORITY_BOOST=0 passes it on)"
    );
    if keep && disable != 0 {
        return 1;
    }
    host!("kernel32.dll", "SetProcessPriorityBoost": extern "system" fn(*mut c_void, i32) -> i32)(process, disable)
}

#[cfg(test)]
mod record_side_tests {
    use super::*;

    #[test]
    fn the_trampoline_is_known_as_built_and_as_the_loader_redirects_it() {
        assert!(trampoline_known(&TRAMPOLINE_BYTES));
        let mut redirected = TRAMPOLINE_BYTES;
        redirected[5..14].copy_from_slice(&[0xe8, 1, 2, 3, 4, 0x0f, 0x1f, 0x40, 0x00]);
        assert!(trampoline_known(&redirected));
        let mut other = TRAMPOLINE_BYTES;
        other[0] = 0x55;
        assert!(!trampoline_known(&other));
    }

    #[test]
    fn only_the_render_and_recording_entries_are_the_recording_side() {
        assert_eq!(recording_entry(RENDER_ENTRY), Some(Recording::Render));
        assert_eq!(recording_entry(RECORDER_ENTRY), Some(Recording::Recorder));
        // The submit thread and the job workers keep what the title asks.
        assert_eq!(recording_entry(0x2481e90), None);
        assert_eq!(recording_entry(0x221c1f0), None);
    }
}
