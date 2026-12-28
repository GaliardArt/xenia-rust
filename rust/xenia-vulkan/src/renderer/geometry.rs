//! What the renderer knows about the vertices and indices of earlier frames.
//!
//! Most of what a title draws is the same in every frame. Such data stays in the GPU's memory;
//! only what is new, or changes all the time, travels across the bus again.

use super::chain::Chain;

/// Room for data that stays.
pub const KEPT_BYTES: u64 = 256 << 20;
/// Beyond this much in use everything is forgotten at the next frame, to get rid of what is no
/// longer drawn.
const FULL: u64 = KEPT_BYTES / 8 * 7;
/// After this many frames without a change, a range is mostly compared by samples.
pub const STEADY: u32 = 8;
/// Data nobody asked for in this many frames is forgotten. Its room on the GPU comes back when
/// everything is.
const STALE: u64 = 300;
/// So many entries are not worth looking for stale ones.
const FEW: usize = 8192;
/// Every so many frames even a steady range is compared whole.
const WHOLE_EVERY: u64 = 8;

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
    entries: Chain<(u64, u64), Entry>,
    used: u64,
    /// Counts submissions: what is uploaded for one is gone in the next.
    submission: u64,
    frame: u64,
    /// Look for stale entries when there are this many.
    sweep_at: usize,
}

impl Geometry {
    pub fn new(base: u64) -> Self {
        Self {
            base,
            entries: Chain::default(),
            used: 0,
            submission: 0,
            frame: 0,
            sweep_at: FEW,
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
        } else if self.entries.len() > self.sweep_at {
            // Titles write much to ever new places. Left here, it would fill the table and then
            // everything had to be uploaded again.
            let frame = self.frame;
            self.entries.retain(|entry| entry.checked + STALE > frame);
            self.sweep_at = (self.entries.len() * 2).max(FEW);
        }
        full
    }

    /// Where the data of a range is or belongs, `length` bytes on the GPU. `hash` is of the whole
    /// range. Ranges with `samples`, the hash of a few places in it, are compared once a frame,
    /// mostly by those after a while without a change; the others whenever they are used, until they
    /// have been the same for a while: then once a frame is enough for them too.
    /// Data stays once it was the same in two frames.
    pub fn find(
        &mut self,
        key: (u64, u64),
        frame: u64,
        length: u64,
        hash: impl FnOnce() -> u64,
        samples: Option<impl FnOnce() -> u64>,
    ) -> Place {
        self.frame = frame;
        let submission = self.submission;
        let entry = self.entries.get_or_insert_with(key, Entry::default);
        let known = entry.checked == frame && (samples.is_some() || entry.steady >= STEADY);
        if !known {
            let samples = samples.map_or(0, |samples| samples());
            let sampled =
                samples != 0 && entry.steady >= STEADY && (frame ^ key.0 >> 4) % WHOLE_EVERY != 0;
            if !(sampled && entry.samples == samples) {
                let hash = hash();
                if entry.hash != hash || entry.checked == 0 {
                    *entry = Entry {
                        hash,
                        samples,
                        ..Entry::default()
                    };
                } else if entry.checked != frame {
                    entry.steady += 1;
                }
            }
            entry.checked = frame;
        }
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

    /// The range that will probably be asked for next, if it is one to be compared then.
    pub fn upcoming(&self) -> Option<(u64, u64)> {
        let (key, entry) = self.entries.upcoming()?;
        (entry.steady < STEADY).then_some(*key)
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

    fn find(geometry: &mut Geometry, frame: u64, hash: u64) -> Place {
        geometry.find(KEY, frame, 64, || hash, None::<fn() -> u64>)
    }

    #[test]
    fn unchanged_data_stays_and_changed_data_is_replaced() {
        let mut geometry = Geometry::new(BASE);
        geometry.begin();
        assert_eq!(find(&mut geometry, 1, 7), Place::Passing);
        geometry.uploaded(KEY, 500);
        assert_eq!(find(&mut geometry, 1, 7), Place::Present(500));
        // Rewritten between two draws of a frame.
        assert_eq!(find(&mut geometry, 1, 8), Place::Passing);
        geometry.uploaded(KEY, 600);
        // Another submission of the same frame: the copy is gone.
        geometry.begin();
        assert_eq!(find(&mut geometry, 1, 8), Place::Passing);
        assert_eq!(find(&mut geometry, 2, 8), Place::Keep(BASE));
        geometry.begin();
        // Found again where it was put.
        assert_eq!(find(&mut geometry, 3, 8), Place::Present(BASE));
        assert_eq!(find(&mut geometry, 4, 9), Place::Passing);
    }

    #[test]
    fn steady_data_is_sampled_but_still_compared_whole_now_and_then() {
        let mut geometry = Geometry::new(BASE);
        let mut whole = 0;
        for frame in 1..=25 {
            let hash = || {
                whole += 1;
                7
            };
            geometry.find(KEY, frame, 64, hash, Some(|| 70));
            // Once a frame is enough.
            geometry.find(KEY, frame, 64, || panic!("compared again"), Some(|| 70));
        }
        assert_eq!(whole, 9 + 2);
        // Another sample: something else is there.
        let place = geometry.find(KEY, 26, 64, || 8, Some(|| 80));
        assert_eq!(place, Place::Passing);
    }

    #[test]
    fn small_data_is_compared_at_every_use_until_it_is_steady() {
        let mut geometry = Geometry::new(BASE);
        let mut whole = 0;
        for frame in 1..=12 {
            for _ in 0..2 {
                let hash = || {
                    whole += 1;
                    7
                };
                geometry.find(KEY, frame, 64, hash, None::<fn() -> u64>);
            }
        }
        // Steady from the ninth frame on.
        assert_eq!(whole, 8 * 2 + 4);
    }

    #[test]
    fn data_that_does_not_come_back_is_forgotten() {
        let mut geometry = Geometry::new(BASE);
        for frame in 1..=900 {
            geometry.begin();
            for at in 0..200 {
                let key = (frame << 16 | at, 64);
                geometry.find(key, frame, 64, || 7, None::<fn() -> u64>);
            }
            let place = find(&mut geometry, frame, 7);
            assert_eq!(place == Place::Passing, frame == 1);
        }
        // Those of 300 frames, and as many until the next look.
        assert!(geometry.entries.len() <= 2 * 300 * 201);
    }

    #[test]
    fn a_full_store_is_emptied_at_the_next_submission() {
        let mut geometry = Geometry::new(BASE);
        assert!(!geometry.begin());
        let find = |geometry: &mut Geometry, key, frame, length| {
            geometry.find(key, frame, length, || 7, None::<fn() -> u64>)
        };
        find(&mut geometry, KEY, 1, KEPT_BYTES);
        find(&mut geometry, (0, 1), 1, 64);
        assert_eq!(find(&mut geometry, KEY, 2, KEPT_BYTES), Place::Keep(BASE));
        assert_eq!(find(&mut geometry, (0, 1), 2, 64), Place::Passing);
        assert!(geometry.begin());
        assert_eq!(find(&mut geometry, KEY, 3, KEPT_BYTES), Place::Passing);
    }
}
