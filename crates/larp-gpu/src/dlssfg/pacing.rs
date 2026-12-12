//! Five-second windows of application-side FG timing. FSR exposes each
//! Present call. Streamline owns its generated presents and exposes counts.
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::{Generator, held};

static ACTIVE: AtomicBool = AtomicBool::new(false);
static SESSION: Mutex<Option<Session>> = Mutex::new(None);

#[derive(Default)]
struct Window {
    titles: Vec<u32>,
    to_real: Vec<u32>,
    to_generated: Vec<u32>,
    skipped: u32,
    dropped: u32,
    sdk_reports: u32,
    sdk_generated: u64,
    sdk_missing: u64,
    sdk_zero: u32,
    input_misses: u32,
    pair_allocations: u32,
    peak_bytes: u64,
}

struct Session {
    mode: (Generator, u32),
    since: Instant,
    last_title: Option<Instant>,
    last_present: Option<Instant>,
    title_id: u64,
    last_sdk: Option<u64>,
    input_limit: u64,
    window: Window,
}

fn micros(d: Duration) -> u32 {
    d.as_micros().min(u128::from(u32::MAX)) as u32
}

// Nearest-rank p50, p95 and maximum, in milliseconds. Empty channels
// mean the backend exposed no samples during this window.
fn distribution(v: &mut [u32]) -> Option<[f64; 3]> {
    if v.is_empty() {
        return None;
    }
    v.sort_unstable();
    let at = |p: usize| f64::from(v[(v.len() * p).div_ceil(100usize) - 1]) / 1000.0;
    Some([at(50usize), at(95usize), at(100usize)])
}

impl Session {
    fn report(&mut self, now: Instant) {
        let mut w = std::mem::take(&mut self.window);
        let (options_warnings, state_warnings) = crate::streamline::fg_warning_totals();
        tracing::info!(backend = self.mode.0.name(), requested_generated = self.mode.1,
            seconds = now.duration_since(self.since).as_secs_f32(),
            title_samples = w.titles.len(), title_ms = ?distribution(&mut w.titles),
            real_present_samples = w.to_real.len(), to_real_ms = ?distribution(&mut w.to_real),
            generated_present_samples = w.to_generated.len(), to_generated_ms = ?distribution(&mut w.to_generated),
            bypassed_title_frames = w.skipped, late_generated_drops = w.dropped,
            dlss_options_vram_warnings_total = options_warnings, dlss_state_vram_warnings_total = state_warnings,
            sdk_comparable_reports = w.sdk_reports, sdk_generated = w.sdk_generated,
            sdk_generated_shortfall = w.sdk_missing, sdk_zero_reports = w.sdk_zero,
            input_allocation_misses = w.input_misses, input_allocations = w.pair_allocations,
            peak_input_mib_at_allocation = w.peak_bytes >> 20, input_limit_mib = self.input_limit >> 20,
            "FG pacing: CPU intervals [p50, p95, max] ms; present samples end at successful Present return; Streamline supplies counts");
        self.since = now;
    }

    fn sdk_report(&mut self, presented: u32) {
        let previous = self.last_sdk.replace(self.title_id);
        if presented == 0 {
            self.window.sdk_zero += 1;
        }
        if previous != self.title_id.checked_sub(1) || presented == 0 {
            return;
        }
        let generated = presented - 1;
        self.window.sdk_reports += 1;
        self.window.sdk_generated += u64::from(generated);
        self.window.sdk_missing += u64::from(self.mode.1.saturating_sub(generated));
    }
}

pub(super) fn title(generator: Generator, each: u32) {
    if each == 0 && !ACTIVE.load(Ordering::Relaxed) {
        return;
    }
    let mut guard = held(&SESSION);
    let now = Instant::now();
    if guard.as_ref().is_some_and(|s| s.mode != (generator, each)) {
        guard.take().unwrap().report(now);
    }
    if each == 0 {
        ACTIVE.store(false, Ordering::Release);
        return;
    }
    let s = guard.get_or_insert_with(|| Session {
        mode: (generator, each),
        since: now,
        last_title: None,
        last_present: None,
        title_id: 0,
        last_sdk: None,
        input_limit: 0,
        window: Window::default(),
    });
    ACTIVE.store(true, Ordering::Release);
    s.title_id += 1;
    if let Some(last) = s.last_title.replace(now) {
        s.window.titles.push(micros(now - last));
    }
    if now - s.since >= Duration::from_secs(5) {
        s.report(now);
    }
}

pub(crate) fn presented(generated: bool) {
    if !ACTIVE.load(Ordering::Acquire) {
        return;
    }
    if let Some(s) = held(&SESSION).as_mut() {
        let now = Instant::now();
        if let Some(last) = s.last_present.replace(now) {
            let samples = if generated {
                &mut s.window.to_generated
            } else {
                &mut s.window.to_real
            };
            samples.push(micros(now - last));
        }
    }
}

pub(super) fn dropped() {
    if let Some(s) = held(&SESSION).as_mut() {
        s.window.dropped += 1;
    }
}
pub(super) fn bypassed() {
    if let Some(s) = held(&SESSION).as_mut() {
        s.window.skipped += 1;
    }
}
pub(super) fn streamline_report(count: u32) {
    if let Some(s) = held(&SESSION).as_mut() {
        s.sdk_report(count);
    }
}

pub(super) fn input_miss(bytes: u64, limit: u64) {
    if let Some(s) = held(&SESSION).as_mut() {
        s.window.input_misses += 1;
        s.window.peak_bytes = s.window.peak_bytes.max(bytes);
        s.input_limit = limit;
    }
}
pub(super) fn allocation(bytes: u64, limit: u64) {
    if let Some(s) = held(&SESSION).as_mut() {
        s.window.pair_allocations += 1;
        s.window.peak_bytes = s.window.peak_bytes.max(bytes);
        s.input_limit = limit;
    }
}

pub(crate) fn finish() {
    let mut guard = held(&SESSION);
    if let Some(mut s) = guard.take() {
        s.report(Instant::now());
    }
    ACTIVE.store(false, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn intervals_and_gaps_in_sdk_observations() {
        assert_eq!(distribution(&mut []), None);
        assert_eq!(distribution(&mut [3000, 1000, 2000]), Some([2., 3., 3.]));
        let mut s = Session {
            mode: (Generator::Dlss, 2),
            since: Instant::now(),
            last_title: None,
            last_present: None,
            title_id: 1,
            last_sdk: None,
            input_limit: 0,
            window: Window::default(),
        };
        s.sdk_report(2);
        s.title_id = 2;
        s.sdk_report(2);
        s.title_id = 4;
        s.sdk_report(5);
        assert_eq!(
            (
                s.window.sdk_reports,
                s.window.sdk_generated,
                s.window.sdk_missing
            ),
            (1, 1, 1)
        );
    }
}
