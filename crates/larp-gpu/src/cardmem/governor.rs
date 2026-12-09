//! The pace at which the layer gives card memory back (`LARP_VRAM_GOVERNOR`, on;
//! `=0` restores the old behaviour: whatever the frame's look asked for, at once).
//!
//! **Why.** Giving memory back was a cliff. Once the use passed the target, the kept
//! mip textures (`crate::mips` `Store::trim`) were dropped in one loop until the heaps
//! had their reserve free: hundreds of textures in one submission, and on the next
//! frames the title asked for many of them again (a research flight on an 8 GB card:
//! 127-156 dropped and 165-198 not found, every frame). The figures the system
//! reports also move by hundreds of MB from frame to frame, so the use crossed the
//! target back and forth and the drops came and went with it: stutter, then sudden
//! drops in frame rate.
//!
//! **What this does instead.**
//! - The decision follows a smoothed use (an average over about eight frames) and a
//!   budget that follows a drop at once and a rise slowly (another program taking
//!   card memory must be answered; a budget that comes back can wait).
//! - It has hysteresis: reclaiming starts once the smoothed use passes the target and
//!   goes on until it is [`band`] under it, so it does not switch on and off every frame.
//! - Each frame has an allowance ([`take`]): what may be given back in it. 16-64 MB while
//!   over the target, and only past the budget itself (where the system starts moving
//!   memory to the PC's, the steepest drop of all) up to 192 MB. A few hundred MB
//!   then go in a second or two of frames, never in one.
//! - What was dropped in the last [`PROTECT`] frames is not dropped again unless the
//!   use is past the budget (`crate::mips` asks [`protects`]): that is the reload loop.
//! - The title's stream budget is never stepped down in play (the module comment of
//!   `cardmem`: the title then retried refused loads tens of thousands of times a frame).
//!
//! Every frame's state and what was given back go to the frame log
//! (`crate::framelog`, `vram_state` and `trimmed_mb`) so a run shows whether long
//! frames come with trims; a line every 30 s says the same in the log.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::Relaxed};
use std::time::Instant;

use super::Figures;

/// The pressure the governor sees, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub(crate) enum State {
    /// Under the target by more than [`band`]: nothing is given back.
    Calm = 0,
    /// Between: reclaiming goes on only if it had started (hysteresis).
    Near = 1,
    /// The smoothed use is past the target.
    Over = 2,
    /// The use is past the budget: the system pages to the PC's memory.
    Past = 3,
}

const MB: u64 = 1 << 20;
/// What may be given back in a frame: while over the target, and past the budget.
const PACE_OVER: (u64, u64) = (16 * MB, 64 * MB);
const PACE_PAST: (u64, u64) = (64 * MB, 192 * MB);
/// The smallest step while reclaiming goes on under the target ([`State::Near`]).
const PACE_NEAR: u64 = 16 * MB;
/// Frames a dropped texture's place is protected from another drop (about 4 s at 30 fps).
pub(crate) const PROTECT: u64 = 120;
/// Frames of the smoothing (the weight of a new figure is 1 / this).
const SMOOTH: f64 = 8.0;
/// A budget rise is followed at this share of the difference a frame.
const BUDGET_RISE: f64 = 1.0 / 64.0;

/// The hysteresis band under the target: a thirty-second of the budget, at least 128 MB.
pub(crate) fn band(budget: u64) -> u64 {
    (budget / 32).max(128 * MB)
}

/// Whether the governor paces giving back (`LARP_VRAM_GOVERNOR`, on unless `0`).
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var_os("LARP_VRAM_GOVERNOR").is_none_or(|v| v != "0");
        tracing::info!(on, "card memory: giving back is paced across frames (LARP_VRAM_GOVERNOR)");
        on
    })
}

struct Smooth {
    used: f64,
    budget: f64,
    reclaiming: bool,
    last_line: Option<Instant>,
    /// Frames in each state since the last line.
    frames: [u64; 4],
    trimmed_at_line: u64,
}

static SMOOTH_STATE: Mutex<Smooth> = Mutex::new(Smooth {
    used: 0.0,
    budget: 0.0,
    reclaiming: false,
    last_line: None,
    frames: [0; 4],
    trimmed_at_line: 0,
});
static STATE: AtomicU8 = AtomicU8::new(State::Calm as u8);
/// Bytes still allowed this frame.
static ALLOWANCE: AtomicU64 = AtomicU64::new(0);
/// Bytes given back since the start (the frame log's `trimmed_mb`), and this frame.
static TRIMMED: AtomicU64 = AtomicU64::new(0);
static TRIMMED_FRAME: AtomicU64 = AtomicU64::new(0);
/// Bytes the smoothed use is over [`band`] under the target: what reclaiming aims to give back.
pub(crate) static EXCESS: AtomicU64 = AtomicU64::new(0);
static SEEN: AtomicBool = AtomicBool::new(false);

/// The state and the allowance for a frame whose look gave `figures`.
/// Pure, for the tests: (state, allowance, reclaiming after).
pub(crate) fn decide(used: f64, budget: f64, raw_used: u64, target: u64, reclaiming: bool) -> (State, u64, bool, u64) {
    let budget_u = budget as u64;
    let band = band(budget_u) as f64;
    let target = target as f64;
    let state = if raw_used > budget_u {
        State::Past
    } else if used > target {
        State::Over
    } else if used > target - band {
        State::Near
    } else {
        State::Calm
    };
    let goal = target - band;
    let excess = (used - goal).max(0.0) as u64;
    let (allowance, reclaiming) = match state {
        State::Past => ((excess / 4).clamp(PACE_PAST.0, PACE_PAST.1), true),
        State::Over => ((excess / 8).clamp(PACE_OVER.0, PACE_OVER.1), true),
        State::Near if reclaiming => (PACE_NEAR.min(excess.max(MB)), true),
        _ => (0, false),
    };
    (state, allowance, reclaiming, excess)
}

/// A new frame's look gave `figures` (`super::look`).
pub(crate) fn frame(figures: Option<Figures>) {
    TRIMMED_FRAME.store(0, Relaxed);
    let Some(f) = figures else {
        ALLOWANCE.store(0, Relaxed);
        return;
    };
    let mut s = SMOOTH_STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if !SEEN.swap(true, Relaxed) || s.budget == 0.0 {
        (s.used, s.budget) = (f.used as f64, f.budget as f64);
    } else {
        s.used += (f.used as f64 - s.used) / SMOOTH;
        let b = f.budget as f64;
        s.budget = if b < s.budget { b } else { s.budget + (b - s.budget) * BUDGET_RISE };
    }
    let budget = s.budget.min(f.budget as f64);
    let effective = Figures { budget: budget as u64, ..f };
    let (state, allowance, reclaiming, excess) = decide(s.used, budget, f.used, effective.target(), s.reclaiming);
    s.reclaiming = reclaiming;
    STATE.store(state as u8, Relaxed);
    ALLOWANCE.store(allowance, Relaxed);
    EXCESS.store(excess, Relaxed);
    s.frames[state as usize] += 1;
    let now = Instant::now();
    match s.last_line {
        None => s.last_line = Some(now),
        Some(at) if now.duration_since(at).as_secs() >= 30 => {
            let trimmed = TRIMMED.load(Relaxed);
            tracing::info!(
                used_mb = f.used / MB,
                smoothed_mb = s.used as u64 / MB,
                target_mb = effective.target() / MB,
                budget_mb = budget as u64 / MB,
                system_budget_mb = f.system / MB,
                given_back_mb = (trimmed - s.trimmed_at_line) / MB,
                frames_calm_near_over_past = ?s.frames,
                "card memory, last 30 s"
            );
            if s.frames[State::Past as usize] > 0 {
                tracing::warn!(
                    frames = s.frames[State::Past as usize],
                    "card memory: past the system's budget; the system moves memory to the PC's and frames slow"
                );
            }
            s.frames = [0; 4];
            s.trimmed_at_line = trimmed;
            s.last_line = Some(now);
        }
        _ => {}
    }
}

/// The state of this frame.
pub(crate) fn state() -> State {
    match STATE.load(Relaxed) {
        0 => State::Calm,
        1 => State::Near,
        2 => State::Over,
        _ => State::Past,
    }
}

/// Takes `bytes` of this frame's allowance; false (nothing taken) when it is spent.
/// The first drop of a frame is always allowed when there is any allowance, so one
/// texture larger than the allowance still goes.
pub(crate) fn take(bytes: u64) -> bool {
    let mut left = ALLOWANCE.load(Relaxed);
    loop {
        if left == 0 {
            return false;
        }
        let after = left.saturating_sub(bytes);
        match ALLOWANCE.compare_exchange_weak(left, after, Relaxed, Relaxed) {
            Ok(_) => return true,
            Err(now) => left = now,
        }
    }
}

/// Counts `bytes` given back (the kept cache, empty heaps).
pub(crate) fn given_back(bytes: u64) {
    TRIMMED.fetch_add(bytes, Relaxed);
    TRIMMED_FRAME.fetch_add(bytes, Relaxed);
}

/// Whether a texture kept at `kept_frame` is protected from a drop at `frame`.
pub(crate) fn protects(kept_frame: u64, frame: u64) -> bool {
    state() != State::Past && frame < kept_frame + PROTECT
}

/// For the frame log: the state, the MB given back since the start.
pub(crate) fn log_columns() -> (u8, f64) {
    (STATE.load(Relaxed), TRIMMED.load(Relaxed) as f64 / MB as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    #[test]
    fn calm_under_the_band_gives_nothing_back() {
        let budget = 7 * GB;
        let target = budget - budget / 16;
        let (state, allowance, reclaiming, _) = decide((target - 2 * band(budget)) as f64, budget as f64, target, target, false);
        assert_eq!((state, allowance, reclaiming), (State::Calm, 0, false));
    }

    #[test]
    fn over_the_target_gives_back_a_paced_share() {
        let budget = 7 * GB;
        let target = budget - budget / 16;
        let used = target + 300 * MB;
        assert!(used < budget);
        let (state, allowance, reclaiming, _) = decide(used as f64, budget as f64, used, target, false);
        assert_eq!(state, State::Over);
        assert!(reclaiming);
        assert!((PACE_OVER.0..=PACE_OVER.1).contains(&allowance), "{allowance}");
    }

    #[test]
    fn hysteresis_keeps_reclaiming_until_the_band() {
        let budget = 7 * GB;
        let target = budget - budget / 16;
        let near = (target - band(budget) / 2) as f64;
        // Not started: nothing.
        assert_eq!(decide(near, budget as f64, near as u64, target, false).1, 0);
        // Started: goes on in small steps.
        let (state, allowance, reclaiming, _) = decide(near, budget as f64, near as u64, target, true);
        assert_eq!(state, State::Near);
        assert!(reclaiming && allowance > 0 && allowance <= PACE_NEAR);
    }

    #[test]
    fn past_the_budget_is_faster_but_still_bounded() {
        let budget = 7 * GB;
        let target = budget - budget / 16;
        let (state, allowance, _, _) = decide((budget + 3 * GB) as f64, budget as f64, budget + 3 * GB, target, false);
        assert_eq!(state, State::Past);
        assert_eq!(allowance, PACE_PAST.1);
    }

    #[test]
    fn a_spike_in_one_frame_does_not_start_reclaiming() {
        // The smoothed use stays under the band although the raw use crossed the target
        // (but not the budget) for a frame.
        let budget = 7 * GB;
        let target = budget - budget / 16;
        let smoothed = (target - 2 * band(budget)) as f64;
        let (state, allowance, _, _) = decide(smoothed, budget as f64, target + 100 * MB, target, false);
        assert_eq!((state, allowance), (State::Calm, 0));
    }
}
