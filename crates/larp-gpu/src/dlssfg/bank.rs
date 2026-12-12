//! The cache owns idle pairs. A checked-out pair is shared only by its frame's
//! recording, submission and GPU retirement records. On shutdown, weak entries
//! account for outstanding pairs without keeping their device allocations alive.
use std::sync::{Arc, Weak};

struct Entry<T> {
    cached: Option<Arc<T>>,
    live: Weak<T>,
    bytes: u64,
}

pub(super) struct Bank<T>(Vec<Entry<T>>);

impl<T> Bank<T> {
    pub(super) const fn new() -> Self {
        Self(Vec::new())
    }

    pub(super) fn reuse(&self, matches: impl Fn(&T) -> bool) -> Option<Arc<T>> {
        self.0
            .iter()
            .filter_map(|e| e.cached.as_ref())
            .find(|item| Arc::strong_count(item) == 1 && matches(item))
            .cloned()
    }

    pub(super) fn usage(&self) -> u64 {
        self.0
            .iter()
            .filter(|e| e.live.strong_count() != 0)
            .map(|e| e.bytes)
            .sum()
    }

    // Called on a cache miss under the checkout lock. Remove mismatched idle
    // allocations before deciding whether this frame fits.
    pub(super) fn allocate(
        &mut self,
        bytes: u64,
        limit: u64,
        make: impl FnOnce() -> Option<T>,
    ) -> Option<Arc<T>> {
        self.0
            .retain(|e| e.live.strong_count() > usize::from(e.cached.is_some()));
        if bytes == 0 || bytes > limit.saturating_sub(self.usage()) {
            return None;
        }
        let pair = Arc::new(make()?);
        self.0.push(Entry {
            live: Arc::downgrade(&pair),
            cached: Some(pair.clone()),
            bytes,
        });
        Some(pair)
    }

    pub(super) fn release(&mut self) {
        self.0.retain_mut(|e| {
            e.cached.take();
            e.live.strong_count() != 0
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn leases_across_resize_and_restart_stay_in_budget() {
        let mut bank = Bank::new();
        let a = bank.allocate(4, 8, || Some(1)).unwrap();
        assert!(bank.reuse(|_| true).is_none());
        let b = bank.allocate(4, 8, || Some(2)).unwrap();
        assert!(bank.allocate(1, 8, || Some(3)).is_none());
        drop(a);
        let reused = bank.reuse(|&key| key == 1).unwrap();
        bank.release();
        assert!(bank.reuse(|_| true).is_none());
        assert!(bank.allocate(4, 8, || Some(3)).is_none());
        drop(reused);
        assert!(bank.allocate(4, 8, || None).is_none());
        assert_eq!(bank.usage(), 4);
        drop(b);
        assert!(bank.allocate(8, 8, || Some(3)).is_some());
        assert_eq!(bank.usage(), 8);
        assert!(bank.allocate(7, 8, || Some(4)).is_some());
        assert_eq!(bank.usage(), 7);
    }
}

#[cfg(test)]
mod bench {
    use super::*;
    #[test]
    #[ignore = "synthetic CPU checkout benchmark"]
    fn three_frames_in_flight() {
        let mut bank = Bank::new();
        let mut flights = [None, None, None];
        let start = std::time::Instant::now();
        for i in 0..100_000 {
            let slot = &mut flights[i % 3];
            drop(slot.take());
            let pair = bank.reuse(|_| true).or_else(|| bank.allocate(16, 48, || Some(42)));
            *slot = Some(std::hint::black_box(pair.unwrap()));
        }
        eprintln!("100000 input pair checkouts, 3 frames in flight: {:?}", start.elapsed());
        assert_eq!(bank.usage(), 48);
    }
}
