//! What the renderer knows about the vertices and indices of earlier frames.
//!
//! Most of what a title draws is the same in every frame. Such data stays in the GPU's memory;
//! only what is new, or changes all the time, travels across the bus again.

use xenia_core::fast_hash::FastMap;

/// Room for data that stays.
pub const KEPT_BYTES: u64 = 256 << 20;
/// Beyond this much in use everything is forgotten at the next frame, to get rid of what is no
/// longer drawn.
const FULL: u64 = KEPT_BYTES / 8 * 7;
/// After this many frames without a change, a range is mostly compared by samples.
const STEADY: u32 = 8;
/// Every so many frames even a steady range is compared whole.
const WHOLE_EVERY: u64 = 8;

/// How to find out whether a range still holds what it did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    /// Compared in this frame already.
    Known,
    Samples,
    Whole,
}

/// Where the data goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// It is on the GPU, here.
    Present(u64),
    /// To be uploaded for this submission alone; reported by [`Geometry::uploaded`].
    Passing,
    /// To be uploaded here, to stay.
    Keep(u64),
}

#[derive(Clone, Copy, Default)]
struct Entry {
    hash: u64,
    samples: u64,
    /// Frame of the last comparison, and for how many the data has been the same.
    checked: u64,
    steady: u32,
    kept: Option<u64>,
    /// Submission that has a copy of its own, and where.
    passing: Option<(u64, u64)>,
}

pub struct Geometry {
    /// Where the room for data that stays begins; every place given out counts from the same
    /// origin as this.
    base: u64,
    entries: FastMap<(u64, u64), Entry>,
    used: u64,
    /// Counts submissions: what is uploaded for one is gone in the next.
    submission: u64,
}

impl Geometry {
    pub fn new(base: u64) -> Self {
        Self {
            base,
            entries: FastMap::default(),
            used: 0,
            submission: 0,
        }
    }

    /// Starts a submission. True if everything was forgotten: the GPU must then be done with all
    /// of it before anything is kept again.
    pub fn begin(&mut self) -> bool {
        self.submission += 1;
        let full = self.used > FULL || self.entries.len() > 200_000;
        if full {
            self.entries.clear();
            self.used = 0;
        }
        full
    }

    /// What has to be compared before [`Self::place`] can be asked.
    pub fn check(&self, key: (u64, u64), frame: u64) -> Check {
        match self.entries.get(&key) {
            Some(entry) if entry.checked == frame => Check::Known,
            Some(entry) if entry.steady >= STEADY && (frame ^ key.0 >> 4) % WHOLE_EVERY != 0 => {
                Check::Samples
            }
            _ => Check::Whole,
        }
    }

    pub fn same_samples(&self, key: (u64, u64), samples: u64) -> bool {
        self.entries
            .get(&key)
            .is_some_and(|entry| entry.samples == samples)
    }

    /// Notes the content of a range, compared as a whole.
    pub fn note(&mut self, key: (u64, u64), frame: u64, hash: u64, samples: u64) {
        let entry = self.entries.entry(key).or_default();
        if entry.hash != hash || entry.checked == 0 {
            *entry = Entry {
                hash,
                samples,
                ..Entry::default()
            };
        } else if entry.checked != frame {
            entry.steady += 1;
        }
        entry.checked = frame;
    }

    /// Notes that samples of a steady range are the same.
    pub fn note_same(&mut self, key: (u64, u64), frame: u64) {
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.checked = frame;
        }
    }

    /// Where the noted content is or belongs. Data stays once it was the same in two frames.
    pub fn place(&mut self, key: (u64, u64), length: u64) -> Place {
        let submission = self.submission;
        let entry = self.entries.entry(key).or_default();
        if let Some(offset) = entry.kept {
            return Place::Present(offset);
        }
        if let Some((_, offset)) = entry.passing.filter(|(when, _)| *when == submission) {
            return Place::Present(offset);
        }
        let start = self.used.next_multiple_of(16);
        if entry.steady == 0 || start + length > KEPT_BYTES {
            return Place::Passing;
        }
        self.used = start + length;
        let offset = self.base + start;
        entry.kept = Some(offset);
        Place::Keep(offset)
    }

    pub fn uploaded(&mut self, key: (u64, u64), offset: u64) {
        let submission = self.submission;
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.passing = Some((submission, offset));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: (u64, u64) = (0x1000, 64);
    const BASE: u64 = 1 << 28;

    #[test]
    fn unchanged_data_stays_and_changed_data_is_replaced() {
        let mut geometry = Geometry::new(BASE);
        geometry.begin();
        assert_eq!(geometry.check(KEY, 1), Check::Whole);
        geometry.note(KEY, 1, 7, 70);
        assert_eq!(geometry.place(KEY, 64), Place::Passing);
        geometry.uploaded(KEY, 500);
        assert_eq!(geometry.place(KEY, 64), Place::Present(500));
        assert_eq!(geometry.check(KEY, 1), Check::Known);
        // Another submission of the same frame: the copy is gone.
        geometry.begin();
        assert_eq!(geometry.place(KEY, 64), Place::Passing);
        geometry.note(KEY, 2, 7, 70);
        assert_eq!(geometry.place(KEY, 64), Place::Keep(BASE));
        geometry.begin();
        geometry.note(KEY, 3, 7, 70);
        // Found again where it was put.
        assert_eq!(geometry.place(KEY, 64), Place::Present(BASE));
        geometry.note(KEY, 4, 8, 80);
        assert_eq!(geometry.place(KEY, 64), Place::Passing);
        assert!(geometry.same_samples(KEY, 80));
    }

    #[test]
    fn steady_data_is_sampled_but_still_compared_whole_now_and_then() {
        let mut geometry = Geometry::new(BASE);
        for frame in 1..=9 {
            assert_eq!(geometry.check(KEY, frame), Check::Whole);
            geometry.note(KEY, frame, 7, 70);
        }
        let whole = (10..26)
            .filter(|frame| geometry.check(KEY, *frame) == Check::Whole)
            .count();
        assert_eq!(whole, 2);
    }

    #[test]
    fn a_full_store_is_emptied_at_the_next_submission() {
        let mut geometry = Geometry::new(BASE);
        assert!(!geometry.begin());
        for frame in 1..=2 {
            geometry.note(KEY, frame, 7, 70);
            geometry.note((0, 1), frame, 9, 90);
        }
        assert_eq!(geometry.place(KEY, KEPT_BYTES), Place::Keep(BASE));
        assert_eq!(geometry.place((0, 1), 64), Place::Passing);
        assert!(geometry.begin());
        assert_eq!(geometry.check(KEY, 3), Check::Whole);
    }
}
