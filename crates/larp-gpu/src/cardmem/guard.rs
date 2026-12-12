//! The card guard (`LARP_CARD_GUARD`, on; `=0` off): streamed textures one level coarser while
//! the card's memory is about to pass its budget, and back to the player's choice once there
//! is room.
//!
//! **Why.** Past the budget the system moves card memory to the PC's and the card reads it over
//! the bus: on an 8 GB laptop as a Series S the card's time went from 33-49 ms a frame to
//! 170-195 ms, 5 fps (E30). What grew there was the title's own demand (streamed textures,
//! geometry pieces and the ray-tracing structures built for them) on top of ~4.8 GB the layer
//! needs whatever the title streams. Dropping kept textures did not lower the use (E26/E27),
//! and the title's stream budget stepped down in play had it retry refused loads tens of
//! thousands of times a frame (`super` module comment). The texture detail
//! ([`super::ask_texture_drop`]) refuses nothing: the title chooses coarser bands
//! (`apps/larp` `hooks.rs` `stream_band`) and drops the levels through its own jobs, and the
//! heaps it leaves empty go back (the allocator fills its fullest heap first, so the emptiest
//! drain).
//!
//! **What it does** ([`step`]): once the smoothed use has stood within [`TRIGGER`] of the
//! budget for [`HOLD_S`], one level more (at most [`MOST`]; a second only after [`AGAIN_S`]
//! at the first). After [`Guard::dwell`] at a level with the use [`ROOM`] or more under the
//! budget, one level back. A level given back that is needed again within [`RETRY_S`] doubles
//! the dwell (up to [`DWELL_MOST_S`]), so it does not swing. The player's own texture detail
//! stands: the levels below the title's choice are the larger of the two.

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

const MB: f64 = 1048576.0;
/// Within this of the budget the guard starts counting.
pub(crate) const TRIGGER: f64 = 160.0 * MB;
/// Under the budget by this much a level may be given back.
pub(crate) const ROOM: f64 = 448.0 * MB;
/// How long the use stands near the budget before a level is taken.
pub(crate) const HOLD_S: f64 = 3.0;
/// The least time at a level before another is taken.
pub(crate) const AGAIN_S: f64 = 20.0;
/// The most levels the guard takes.
pub(crate) const MOST: u32 = 2;
/// The first dwell, its ceiling, and how soon a need again counts as a swing.
pub(crate) const DWELL_S: f64 = 60.0;
pub(crate) const DWELL_MOST_S: f64 = 480.0;
pub(crate) const RETRY_S: f64 = 60.0;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Guard {
    pub(crate) level: u32,
    near_since: Option<f64>,
    at_level_since: f64,
    pub(crate) dwell: f64,
    given_back_at: Option<f64>,
}

impl Guard {
    pub(crate) const fn new() -> Guard {
        Guard { level: 0, near_since: None, at_level_since: 0.0, dwell: DWELL_S, given_back_at: None }
    }
}

/// One frame's look: `used` (smoothed) and `budget` in bytes, `now` in seconds. The new level
/// when it changes.
pub(crate) fn step(g: &mut Guard, used: f64, budget: f64, now: f64) -> Option<u32> {
    if used >= budget - TRIGGER {
        let since = *g.near_since.get_or_insert(now);
        let settled = g.level == 0 || now - g.at_level_since >= AGAIN_S;
        if g.level < MOST && now - since >= HOLD_S && settled {
            if g.given_back_at.is_some_and(|t| now - t < RETRY_S) {
                g.dwell = (g.dwell * 2.0).min(DWELL_MOST_S);
            }
            g.level += 1;
            g.at_level_since = now;
            g.near_since = None;
            return Some(g.level);
        }
        return None;
    }
    g.near_since = None;
    if g.level > 0 && used <= budget - ROOM && now - g.at_level_since >= g.dwell {
        g.level -= 1;
        g.at_level_since = now;
        g.given_back_at = Some(now);
        return Some(g.level);
    }
    None
}

/// The guard's levels below the title's choice now.
static LEVEL: AtomicU32 = AtomicU32::new(0);

pub(crate) fn level() -> u32 {
    LEVEL.load(Relaxed)
}

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LARP_CARD_GUARD").map_or(true, |v| !matches!(v.trim(), "0" | "off" | "false" | "no"));
        tracing::info!(on, "card memory: the card guard (streamed textures a level coarser only while the card is about to pass its budget; LARP_CARD_GUARD=0 off)");
        on
    })
}

/// The governor's frame (`super::governor::frame`), with its smoothed figures.
pub(crate) fn frame(g: &mut Guard, used: f64, budget: f64, now: f64) {
    if !on() {
        return;
    }
    let before = g.level;
    if let Some(level) = step(g, used, budget, now) {
        LEVEL.store(level, Relaxed);
        let placed = super::texture_drop_status().is_empty();
        if level > before {
            tracing::warn!(
                level,
                used_mb = (used / MB) as u64,
                budget_mb = (budget / MB) as u64,
                in_effect = placed,
                "card memory: about to pass the card's budget: streamed textures one level coarser until there is room"
            );
        } else {
            tracing::info!(
                level,
                used_mb = (used / MB) as u64,
                budget_mb = (budget / MB) as u64,
                next_dwell_s = g.dwell,
                "card memory: room under the card's budget again: streamed textures one level finer"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: f64 = 7000.0 * MB;

    #[test]
    fn steady_use_under_the_trigger_changes_nothing() {
        let mut g = Guard::new();
        for i in 0..1000 {
            assert_eq!(step(&mut g, B - 220.0 * MB, B, i as f64 * 0.1), None);
        }
    }

    #[test]
    fn near_the_budget_takes_a_level_after_the_hold_and_a_second_only_later() {
        let mut g = Guard::new();
        assert_eq!(step(&mut g, B - 100.0 * MB, B, 0.0), None);
        assert_eq!(step(&mut g, B - 100.0 * MB, B, 2.9), None);
        assert_eq!(step(&mut g, B - 100.0 * MB, B, 3.0), Some(1));
        // Still near: no second level before AGAIN_S at the first.
        for t in 4..23 {
            assert_eq!(step(&mut g, B, B, t as f64), None);
        }
        assert_eq!(step(&mut g, B, B, 23.0), Some(2));
        assert_eq!(step(&mut g, B + 500.0 * MB, B, 100.0), None, "never past MOST");
    }

    #[test]
    fn room_gives_levels_back_after_the_dwell_and_a_swing_doubles_it() {
        let mut g = Guard::new();
        step(&mut g, B, B, 0.0);
        assert_eq!(step(&mut g, B, B, 3.0), Some(1));
        // Some room but not enough: kept.
        assert_eq!(step(&mut g, B - 300.0 * MB, B, 100.0), None);
        assert_eq!(step(&mut g, B - 500.0 * MB, B, 62.0), None, "dwell not over");
        assert_eq!(step(&mut g, B - 500.0 * MB, B, 63.0), Some(0));
        // Needed again soon: the next dwell doubles.
        step(&mut g, B, B, 70.0);
        assert_eq!(step(&mut g, B, B, 73.0), Some(1));
        assert_eq!(g.dwell, 120.0);
        assert_eq!(step(&mut g, B - 500.0 * MB, B, 150.0), None);
        assert_eq!(step(&mut g, B - 500.0 * MB, B, 193.0), Some(0));
    }
}
