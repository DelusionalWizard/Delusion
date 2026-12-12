//! The automatic frame-rate cap (settings.ini `frame_rate_auto`, on by default;
//! `LARP_FRAME_RATE_AUTO=off`).
//!
//! The title paces itself by the frame interval its cap gives ([`larp_gpu::frame`]). A cap it
//! cannot hold makes every frame start late by a different amount: on the test laptop at a cap
//! of 60 the world ran at 24-30 fps with the change from one frame to the next at 20-28 ms
//! (95th percentile). At half the cap the frames it can finish in time come evenly.
//!
//! So while the cap is 60 or more: when about a third of the frames of the last 4 seconds take
//! longer than the cap allows, two seconds running, the title is given half of it; when the 95th
//! percentile of the last 10 seconds' work fits the full cap with room, the full cap again. Each
//! try that fails at once doubles the time before the next (10 s up to 160 s), so it does not swing.
//! The cap chosen is kept as chosen; only the value given to the title moves, through the same
//! settings set the menu uses ([`crate::settings`]).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

use larp_gpu::frame::times::{self, Frame};

/// The decision, apart from the clock and the title (tested).
#[derive(Debug)]
struct Decider {
    /// The cap chosen (frames a second).
    base: f32,
    /// Running at half of it.
    low: bool,
    /// One-second checks in a row with too many frames late.
    late_checks: u32,
    /// When it went to half, and when it last went back up (seconds of its clock).
    low_since: f64,
    raised_at: Option<f64>,
    /// How long it stays at half before it tries the full cap again.
    dwell: f64,
}

const FIRST_DWELL: f64 = 10.0;
const MOST_DWELL: f64 = 160.0;
/// A frame later than this part over the cap's interval is late; this part of the frames late
/// over 4 s, two checks running, goes to half.
const LATE_BY: f32 = 1.10;
const LATE_SHARE: f32 = 0.30;
/// Back up when the 95th percentile of work over 10 s is under this part of the full cap's interval.
const ROOM: f32 = 0.85;

impl Decider {
    const fn new() -> Self {
        Self { base: 0.0, low: false, late_checks: 0, low_since: 0.0, raised_at: None, dwell: FIRST_DWELL }
    }

    /// The rate given to the title now.
    fn rate(&self) -> f32 {
        if self.low { self.base / 2.0 } else { self.base }
    }

    /// Whether this cap is one it acts on.
    fn applies(base: f32) -> bool {
        base >= 59.5
    }

    /// The cap chosen is `base`: a new one starts over.
    fn set_base(&mut self, base: f32) {
        if (base - self.base).abs() > 0.01 {
            *self = Self { base, ..Self::new() };
        }
    }

    /// One check at `now` (seconds) with the frames of the last 4 s (`short`) and 10 s (`long`):
    /// the new rate if it changes.
    fn check(&mut self, now: f64, short: &[Frame], long: &[Frame]) -> Option<f32> {
        if !Self::applies(self.base) {
            return None;
        }
        let interval = 1000.0 / self.base;
        if !self.low {
            if self.raised_at.is_some_and(|t| now - t > 60.0) {
                // The full cap held a minute: the next fall starts over.
                self.dwell = FIRST_DWELL;
                self.raised_at = None;
            }
            if short.len() < 30 {
                return None;
            }
            let late = short.iter().filter(|f| f.busy_ms > interval * LATE_BY).count() as f32 / short.len() as f32;
            self.late_checks = if late >= LATE_SHARE { self.late_checks + 1 } else { 0 };
            if self.late_checks < 2 {
                return None;
            }
            if self.raised_at.is_some_and(|t| now - t < 20.0) {
                // The last try at the full cap failed at once.
                self.dwell = (self.dwell * 2.0).min(MOST_DWELL);
            }
            self.low = true;
            self.low_since = now;
            self.late_checks = 0;
            return Some(self.rate());
        }
        if now - self.low_since < self.dwell || long.len() < 50 {
            return None;
        }
        let mut busy: Vec<f32> = long.iter().map(|f| f.busy_ms).collect();
        busy.sort_by(f32::total_cmp);
        let p95 = busy[(busy.len() * 95 / 100).min(busy.len() - 1)];
        if p95 >= interval * ROOM {
            return None;
        }
        self.low = false;
        self.raised_at = Some(now);
        Some(self.rate())
    }
}

static ON: AtomicBool = AtomicBool::new(true);
static DECIDER: Mutex<Decider> = Mutex::new(Decider::new());
/// The rate last given to the title (frames a second x 100; 0 none yet).
static GIVEN: AtomicU32 = AtomicU32::new(0);

fn decider() -> std::sync::MutexGuard<'static, Decider> {
    DECIDER.lock().unwrap_or_else(|e| e.into_inner())
}

fn clock() -> f64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

/// The option's value (`None`, the default: on).
pub(crate) fn ask(on: bool) {
    if ON.swap(on, Relaxed) != on {
        tracing::info!(on, "frame rate: automatic cap (half of a cap of 60 or more while it is not held)");
    }
}

/// The value to give the title for the cap chosen, `base`.
pub(crate) fn effective(base: f64) -> f64 {
    let mut d = decider();
    d.set_base(base as f32);
    if ON.load(Relaxed) && Decider::applies(d.base) { f64::from(d.rate()) } else { base }
}

/// The title was given `rate`.
pub(crate) fn given(rate: f64) {
    GIVEN.store((rate * 100.0).round() as u32, Relaxed);
}

/// Whether the title should be given another rate than it was (the settings' update gives it).
pub(crate) fn pending() -> bool {
    let given = GIVEN.load(Relaxed);
    if given == 0 {
        return false;
    }
    let d = decider();
    let want = if ON.load(Relaxed) && Decider::applies(d.base) { d.rate() } else { d.base };
    (want * 100.0).round() as u32 != given
}

/// Once a frame (the settings' update condition): a check a second.
pub(crate) fn tick() {
    static NEXT: Mutex<Option<Instant>> = Mutex::new(None);
    if !ON.load(Relaxed) {
        return;
    }
    {
        let mut next = NEXT.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        if next.is_some_and(|n| now < n) {
            return;
        }
        *next = Some(now + Duration::from_secs(1));
    }
    let long = times::recent(Duration::from_secs(10));
    let short = times::recent(Duration::from_secs(4));
    let mut d = decider();
    let was = d.rate();
    if let Some(now) = d.check(clock(), &short, &long) {
        let mut busy: Vec<f32> = short.iter().map(|f| f.busy_ms).collect();
        busy.sort_by(f32::total_cmp);
        tracing::info!(
            from = was,
            to = now,
            chosen = d.base,
            median_work_ms = busy.get(busy.len() / 2).copied().unwrap_or(0.0),
            next_try_s = d.dwell,
            "frame rate: automatic cap {}",
            if now < was { "lowered: the chosen cap is not held" } else { "back to the chosen cap: it fits with room" }
        );
    }
}

/// The menu's line.
pub(crate) fn status() -> String {
    let d = decider();
    if !ON.load(Relaxed) {
        return String::new();
    }
    if !Decider::applies(d.base) {
        return "acts on a cap of 60 or more".into();
    }
    if d.low { format!("running at {:.0}: {:.0} not held", d.rate(), d.base) } else { format!("at {:.0}", d.base) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(n: usize, busy: f32) -> Vec<Frame> {
        vec![Frame { period_ms: busy.max(16.7), busy_ms: busy }; n]
    }

    #[test]
    fn a_cap_not_held_goes_to_half_after_two_checks() {
        let mut d = Decider::new();
        d.set_base(60.0);
        let slow = frames(100, 38.0);
        assert_eq!(d.check(1.0, &slow, &slow), None);
        assert_eq!(d.check(2.0, &slow, &slow), Some(30.0));
        assert_eq!(d.rate(), 30.0);
    }

    #[test]
    fn a_held_cap_stays_and_one_hitch_does_not_move_it() {
        let mut d = Decider::new();
        d.set_base(60.0);
        let mut fine = frames(240, 12.0);
        fine[10] = Frame { period_ms: 400.0, busy_ms: 400.0 };
        for t in 1..20 {
            assert_eq!(d.check(f64::from(t), &fine, &fine), None);
        }
    }

    #[test]
    fn it_goes_back_up_only_with_room_and_after_its_dwell() {
        let mut d = Decider::new();
        d.set_base(60.0);
        let slow = frames(100, 38.0);
        d.check(1.0, &slow, &slow);
        d.check(2.0, &slow, &slow);
        let light = frames(300, 9.0);
        // Not before the dwell; then up.
        assert_eq!(d.check(5.0, &light, &light), None);
        assert_eq!(d.check(13.0, &light, &light), Some(60.0));
        // Work near the full cap's interval at 30: no room, stays.
        let mut d = Decider::new();
        d.set_base(60.0);
        d.check(1.0, &slow, &slow);
        d.check(2.0, &slow, &slow);
        assert_eq!(d.check(30.0, &frames(300, 15.5), &frames(300, 15.5)), None);
    }

    #[test]
    fn a_try_that_fails_at_once_waits_twice_as_long() {
        let mut d = Decider::new();
        d.set_base(60.0);
        let slow = frames(100, 38.0);
        let light = frames(300, 9.0);
        d.check(1.0, &slow, &slow);
        d.check(2.0, &slow, &slow);
        assert_eq!(d.check(12.0, &light, &light), Some(60.0));
        d.check(13.0, &slow, &slow);
        assert_eq!(d.check(14.0, &slow, &slow), Some(30.0));
        assert_eq!(d.dwell, 20.0);
        assert_eq!(d.check(30.0, &light, &light), None);
        assert_eq!(d.check(34.5, &light, &light), Some(60.0));
    }

    #[test]
    fn caps_under_60_are_left_alone() {
        let mut d = Decider::new();
        d.set_base(40.0);
        let slow = frames(100, 60.0);
        for t in 1..10 {
            assert_eq!(d.check(f64::from(t), &slow, &slow), None);
        }
        assert_eq!(d.rate(), 40.0);
    }
}
