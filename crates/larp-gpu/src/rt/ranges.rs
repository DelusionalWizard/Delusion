use std::collections::BTreeMap;
use std::sync::OnceLock;

/// GPU virtual-address intervals written by one independent batch of builds.
pub(super) struct BuildBatch {
    sorted: Option<BTreeMap<u64, u64>>,
    linear: Vec<(u64, u64)>,
}

impl Default for BuildBatch {
    fn default() -> Self {
        static SORTED: OnceLock<bool> = OnceLock::new();
        let sorted = *SORTED.get_or_init(|| {
            std::env::var("LARP_BARRIERS_SORTED_RT").map_or(true, |v| {
                !matches!(
                    v.trim().to_ascii_lowercase().as_str(),
                    "0" | "off" | "false" | "no"
                )
            })
        });
        Self {
            sorted: sorted.then(BTreeMap::new),
            linear: Vec::new(),
        }
    }
}

fn end(start: u64, bytes: u64) -> u64 {
    start.saturating_add(bytes)
}

pub(super) fn overlaps(a: u64, a_len: u64, b: u64, b_len: u64) -> bool {
    a_len != 0 && b_len != 0 && a < end(b, b_len) && b < end(a, a_len)
}

impl BuildBatch {
    fn overlaps(&self, start: u64, len: u64) -> bool {
        if let Some(sorted) = &self.sorted {
            len != 0
                && sorted
                    .range(..end(start, len))
                    .next_back()
                    .is_some_and(|(_, end)| *end > start)
        } else {
            self.linear
                .iter()
                .any(|&(other, bytes)| overlaps(start, len, other, bytes))
        }
    }

    fn insert(&mut self, start: u64, len: u64) {
        if len == 0 {
            return;
        }
        let Some(sorted) = &mut self.sorted else {
            self.linear.push((start, len));
            return;
        };
        let mut low = start;
        let mut high = end(start, len);
        if let Some((&prev, &end)) = sorted.range(..=low).next_back()
            && end >= low
        {
            low = prev;
            high = high.max(end);
            sorted.remove(&prev);
        }
        while let Some((&next, &end)) = sorted.range(low..=high).next() {
            sorted.remove(&next);
            high = high.max(end);
        }
        sorted.insert(low, high);
    }

    /// The title updates acceleration structures in place, so each tracked
    /// read for an update is already included in its destination range.
    pub(super) fn next(&mut self, dest: (u64, u64), scratch: (u64, u64)) -> bool {
        let conflict = self.overlaps(dest.0, dest.1) || self.overlaps(scratch.0, scratch.1);
        if conflict {
            if let Some(sorted) = &mut self.sorted {
                sorted.clear();
            }
            self.linear.clear();
        }
        self.insert(dest.0, dest.1);
        self.insert(scratch.0, scratch.1);
        conflict
    }
}

#[cfg(test)]
#[test]
fn independent_builds_share_a_batch_and_overlaps_start_a_new_batch() {
    let mut batch = BuildBatch::default();
    assert!(!batch.next((100, 50), (500, 20)));
    assert!(!batch.next((150, 50), (520, 20)));
    assert!(batch.next((900, 20), (519, 2)));
    assert!(
        !batch.next((110, 50), (600, 20)),
        "the prior writes have been ordered"
    );
    assert!(
        batch.next((615, 2), (700, 20)),
        "scratch and destination can share address space"
    );
    assert!(!overlaps(100, 20, 120, 10));
    assert!(overlaps(100, 21, 120, 10));
}
