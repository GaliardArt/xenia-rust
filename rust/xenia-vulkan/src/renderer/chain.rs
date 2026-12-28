//! A table that remembers in which order it is asked.
//!
//! Titles draw nearly the same things in the same order in every frame. Looking each up in a large
//! hash table means waiting for memory almost every time; what followed last time mostly follows
//! again, and can be fetched ahead.

use std::hash::Hash;
use xenia_core::fast_hash::FastMap;

struct Item<K, V> {
    key: K,
    value: V,
    /// What was asked for after this the last time.
    next: u32,
}

pub struct Chain<K, V> {
    places: FastMap<K, u32>,
    items: Vec<Item<K, V>>,
    /// What was asked for last.
    last: usize,
}

impl<K, V> Default for Chain<K, V> {
    fn default() -> Self {
        Self {
            places: FastMap::default(),
            items: Vec::new(),
            last: 0,
        }
    }
}

impl<K: Copy + Eq + Hash, V> Chain<K, V> {
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn clear(&mut self) {
        self.places.clear();
        self.items.clear();
        self.last = 0;
    }

    pub fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        let at = self.find(key)?;
        Some(&mut self.items[at].value)
    }

    pub fn get_or_insert_with(&mut self, key: K, value: impl FnOnce() -> V) -> &mut V {
        let at = self.find(&key).unwrap_or_else(|| {
            let at = self.items.len();
            self.items.push(Item {
                key,
                value: value(),
                next: 0,
            });
            self.places.insert(key, at as u32);
            self.follow(at);
            at
        });
        &mut self.items[at].value
    }

    /// What will probably be asked for next.
    pub fn upcoming(&self) -> Option<(&K, &V)> {
        let next = self.items.get(self.last)?.next as usize;
        self.items.get(next).map(|item| (&item.key, &item.value))
    }

    /// Forgets everything that `keep` does not want.
    pub fn retain(&mut self, keep: impl Fn(&V) -> bool) {
        let mut moved = vec![0_u32; self.items.len()];
        let mut kept = 0;
        for (item, place) in self.items.iter().zip(&mut moved) {
            if keep(&item.value) {
                *place = kept;
                kept += 1;
            }
        }
        self.items.retain(|item| keep(&item.value));
        self.places.clear();
        self.places.shrink_to(self.items.len() * 2);
        for (at, item) in self.items.iter_mut().enumerate() {
            item.next = moved[item.next as usize];
            self.places.insert(item.key, at as u32);
        }
        self.last = 0;
    }

    fn find(&mut self, key: &K) -> Option<usize> {
        let last = self.items.get(self.last)?;
        if last.key == *key {
            return Some(self.last);
        }
        let guess = last.next as usize;
        let at = if self.items[guess].key == *key {
            guess
        } else {
            *self.places.get(key)? as usize
        };
        self.follow(at);
        Some(at)
    }

    /// Notes that `at` came after the last one, and fetches what should come after it.
    fn follow(&mut self, at: usize) {
        self.items[self.last].next = at as u32;
        self.last = at;
        #[cfg(target_arch = "x86_64")]
        {
            use std::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
            // The one right after was fetched the last time.
            let next = self.items[at].next as usize;
            let next: *const Item<K, V> = &self.items[self.items[next].next as usize];
            // SAFETY: a prefetch of memory of our own.
            unsafe { _mm_prefetch::<_MM_HINT_T0>(next.cast()) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foresees_what_followed_the_last_time() {
        let mut chain = Chain::default();
        for key in [5, 6, 7, 5, 6] {
            chain.get_or_insert_with(key, || ());
        }
        assert_eq!(chain.upcoming(), Some((&7, &())));
    }

    #[test]
    fn finds_what_was_put_in_in_any_order() {
        let mut chain = Chain::default();
        assert!(chain.get_mut(&1).is_none());
        for key in 0..50 {
            assert_eq!(*chain.get_or_insert_with(key, || key * 2), key * 2);
        }
        for step in [1, 7, 7, 13, 49] {
            for key in (0..50).map(|at| at * step % 50) {
                assert_eq!(chain.get_mut(&key), Some(&mut (key * 2)));
                assert_eq!(chain.get_mut(&key), Some(&mut (key * 2)));
            }
            assert!(chain.get_mut(&50).is_none());
        }
        assert_eq!(chain.len(), 50);
        chain.retain(|value| value % 4 == 0);
        assert_eq!(chain.len(), 25);
        for key in 0..50 {
            let left = (key % 2 == 0).then_some(key * 2);
            assert_eq!(chain.get_mut(&key).copied(), left);
        }
        chain.clear();
        assert!(chain.get_mut(&3).is_none());
        assert_eq!(*chain.get_or_insert_with(3, || 1), 1);
    }
}
