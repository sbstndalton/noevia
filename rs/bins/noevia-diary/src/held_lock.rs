//! A lock file, taken until it is dropped (the file stays).

use std::fs::{File, OpenOptions, TryLockError};
use std::path::Path;

/// Unlocked by hand, then closed: a program that is being started has a copy of every open file until it runs, and
/// closing ours alone would leave the lock taken for that long (noevia#4754).
#[derive(Debug)]
pub(crate) struct HeldLock(File);

impl Drop for HeldLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn open(path: &Path) -> std::io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

impl HeldLock {
    /// Waits until the lock is free.
    pub(crate) fn wait(path: &Path) -> std::io::Result<HeldLock> {
        let file = open(path)?;
        file.lock()?;
        Ok(HeldLock(file))
    }

    /// `None`: somebody else holds it.
    pub(crate) fn at_once(path: &Path) -> std::io::Result<Option<HeldLock>> {
        let file = open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(HeldLock(file))),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    /// What a program that is just being started has: a copy of the lock's open file. While the lock is held nobody else
    /// gets it; let go, also by a panic, it is free at once, whatever such a copy does.
    #[test]
    fn the_lock_is_free_once_let_go_whoever_still_has_a_copy_of_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("qa.lock");
        let held = HeldLock::wait(&path).unwrap();
        let copy = held.0.try_clone().unwrap();
        assert!(HeldLock::at_once(&path).unwrap().is_none());
        drop(held);
        let again = HeldLock::at_once(&path).unwrap().expect("free once let go");
        drop(copy);
        assert!(HeldLock::at_once(&path).unwrap().is_none());
        let copy = again.0.try_clone().unwrap();
        let worker = std::thread::spawn(move || {
            let _again = again;
            panic!("synthetic");
        });
        assert!(worker.join().is_err());
        assert!(HeldLock::at_once(&path).unwrap().is_some());
        drop(copy);
    }
}
