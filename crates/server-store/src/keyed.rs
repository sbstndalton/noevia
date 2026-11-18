//! Locks keyed by a path, taken with a bounded wait (noevia-rs#566 review: no global lock held over a
//! slow check, no unbounded queue). A key is held by at most one guard; others for the same key wait
//! at most `wait`, and at most `max_waiting` of them at once: past either bound the take is
//! [`Busy`] (the front answers 503 with a retry). Keys that nobody holds or waits for are dropped, so
//! the table is as large as what is in use.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The key stayed held for the whole wait, or too many were already waiting for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Busy;

#[derive(Default)]
struct Slot {
    held: bool,
    waiting: usize,
}

pub struct KeyedLocks {
    slots: Mutex<Option<HashMap<PathBuf, Slot>>>,
    freed: Condvar,
    wait: Duration,
    max_waiting: usize,
}

impl KeyedLocks {
    pub const fn new(wait: Duration, max_waiting: usize) -> Self {
        Self {
            slots: Mutex::new(None),
            freed: Condvar::new(),
            wait,
            max_waiting,
        }
    }

    fn table(&self) -> MutexGuard<'_, Option<HashMap<PathBuf, Slot>>> {
        self.slots.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Holds `key` until the guard drops; [`Busy`] past the wait or the waiter bound.
    pub fn lock(&self, key: &Path) -> Result<KeyGuard<'_>, Busy> {
        let deadline = Instant::now() + self.wait;
        let mut table = self.table();
        {
            let slot = table
                .get_or_insert_with(HashMap::new)
                .entry(key.to_path_buf())
                .or_default();
            if !slot.held {
                slot.held = true;
                return Ok(self.guard(key));
            }
            if slot.waiting >= self.max_waiting {
                return Err(Busy);
            }
            slot.waiting += 1;
        }
        loop {
            let now = Instant::now();
            let timed_out = now >= deadline;
            if !timed_out {
                table = self
                    .freed
                    .wait_timeout(table, deadline - now)
                    .unwrap_or_else(|p| p.into_inner())
                    .0;
            }
            let map = table.get_or_insert_with(HashMap::new);
            let slot = map.entry(key.to_path_buf()).or_default();
            if !slot.held {
                slot.held = true;
                slot.waiting = slot.waiting.saturating_sub(1);
                return Ok(self.guard(key));
            }
            if timed_out || Instant::now() >= deadline {
                slot.waiting = slot.waiting.saturating_sub(1);
                return Err(Busy);
            }
        }
    }

    fn guard(&self, key: &Path) -> KeyGuard<'_> {
        KeyGuard {
            locks: self,
            key: key.to_path_buf(),
        }
    }
}

/// A held key; dropping it frees the key for the next waiter.
pub struct KeyGuard<'a> {
    locks: &'a KeyedLocks,
    key: PathBuf,
}

impl Drop for KeyGuard<'_> {
    fn drop(&mut self) {
        let mut table = self.locks.table();
        if let Some(map) = table.as_mut() {
            if let Some(slot) = map.get_mut(&self.key) {
                slot.held = false;
                if slot.waiting == 0 {
                    map.remove(&self.key);
                }
            }
        }
        drop(table);
        self.locks.freed.notify_all();
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests {
    use super::*;

    #[test]
    fn another_key_is_not_delayed_by_a_held_one() {
        let locks = KeyedLocks::new(Duration::from_secs(5), 4);
        let _a = locks.lock(Path::new("/a")).unwrap();
        let at = Instant::now();
        let _b = locks.lock(Path::new("/b")).unwrap();
        assert!(at.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn the_same_key_waits_a_bounded_time_then_is_busy() {
        let locks = KeyedLocks::new(Duration::from_millis(150), 4);
        let _a = locks.lock(Path::new("/a")).unwrap();
        let at = Instant::now();
        assert_eq!(locks.lock(Path::new("/a")).err(), Some(Busy));
        let waited = at.elapsed();
        assert!(waited >= Duration::from_millis(150), "{waited:?}");
        assert!(waited < Duration::from_secs(2), "{waited:?}");
    }

    #[test]
    fn a_waiter_gets_the_key_once_freed() {
        let locks = KeyedLocks::new(Duration::from_secs(5), 4);
        let a = locks.lock(Path::new("/a")).unwrap();
        std::thread::scope(|s| {
            let waiter = s.spawn(|| locks.lock(Path::new("/a")).map(|_| ()));
            std::thread::sleep(Duration::from_millis(50));
            drop(a);
            assert_eq!(waiter.join().unwrap(), Ok(()));
        });
        assert!(locks.table().as_ref().unwrap().is_empty(), "nothing left");
    }

    #[test]
    fn past_the_waiter_bound_a_take_is_busy_at_once() {
        let locks = KeyedLocks::new(Duration::from_secs(5), 1);
        let a = locks.lock(Path::new("/a")).unwrap();
        std::thread::scope(|s| {
            let first = s.spawn(|| locks.lock(Path::new("/a")).map(|_| ()));
            let deadline = Instant::now() + Duration::from_secs(5);
            while locks.table().as_ref().unwrap()[Path::new("/a")].waiting == 0 {
                assert!(Instant::now() < deadline, "waiter never queued");
                std::thread::sleep(Duration::from_millis(5));
            }
            let at = Instant::now();
            assert_eq!(locks.lock(Path::new("/a")).err(), Some(Busy));
            assert!(at.elapsed() < Duration::from_millis(500));
            drop(a);
            assert_eq!(first.join().unwrap(), Ok(()));
        });
    }
}
