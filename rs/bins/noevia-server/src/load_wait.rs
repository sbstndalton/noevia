//! A turn whose model load fails while the engine is busy waits for it (up to 90 s) instead of failing.
//!
//! Live incident 2026-12-11: another request held the engine's only model slot ("model limit reached"), and every
//! chat send failed at once with "The selected model could not load". A busy engine is not a broken model: the turn
//! now queues, says so ("Waiting for the engine…"), and tries again; a load that fails while the engine is idle is
//! refused as before, at once.

use std::future::Future;
use std::time::Duration;

/// The longest a turn waits for a busy engine.
pub const WAIT: Duration = Duration::from_secs(90);
/// The pause between two tries.
pub const POLL: Duration = Duration::from_secs(2);
/// The status line is refreshed every this many tries (the first try announces it).
pub const ANNOUNCE_EVERY: u64 = 5;

/// Tries `attempt`; while it fails and `busy` says the engine is in use, waits `poll` and tries again, until `wait`
/// has passed or the client has `left`. `announce(seconds_waited)` is called on the first wait and every
/// [`ANNOUNCE_EVERY`] tries after. Returns whether a load succeeded.
pub async fn retry_while_busy<A, AF, B, BF>(
    mut attempt: A,
    mut busy: B,
    announce: impl Fn(u64),
    left: impl Fn() -> bool,
    wait: Duration,
    poll: Duration,
) -> bool
where
    A: FnMut() -> AF,
    AF: Future<Output = bool>,
    B: FnMut() -> BF,
    BF: Future<Output = bool>,
{
    if attempt().await {
        return true;
    }
    let started = tokio::time::Instant::now();
    let mut tries = 0u64;
    loop {
        if left() || started.elapsed() >= wait || !busy().await {
            return false;
        }
        if tries.is_multiple_of(ANNOUNCE_EVERY) {
            announce(started.elapsed().as_secs());
        }
        tries += 1;
        tokio::time::sleep(poll).await;
        if left() {
            return false;
        }
        if attempt().await {
            return true;
        }
    }
}

#[cfg(test)]
#[allow(clippy::panic)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::cell::RefCell;

    // A busy engine that frees up after `frees_after` tries: the turn waits, announces, then loads.
    #[tokio::test(start_paused = true)]
    async fn a_busy_engine_that_frees_up_loads_after_the_wait() {
        let tries = Cell::new(0u32);
        let said = RefCell::new(Vec::new());
        let ok = retry_while_busy(
            || {
                tries.set(tries.get() + 1);
                async { tries.get() >= 4 }
            },
            || async { true },
            |s| said.borrow_mut().push(s),
            || false,
            WAIT,
            POLL,
        )
        .await;
        assert!(ok);
        assert_eq!(tries.get(), 4);
        assert_eq!(
            said.borrow().as_slice(),
            &[0],
            "announced once, on the first wait"
        );
    }

    // Busy for ever: gives up after the 90 s, as a refused load (the old behaviour), and refreshes the line.
    #[tokio::test(start_paused = true)]
    async fn a_busy_engine_that_never_frees_up_gives_up_after_ninety_seconds() {
        let t0 = tokio::time::Instant::now();
        let said = RefCell::new(Vec::new());
        let ok = retry_while_busy(
            || async { false },
            || async { true },
            |s| said.borrow_mut().push(s),
            || false,
            WAIT,
            POLL,
        )
        .await;
        assert!(!ok);
        let waited = t0.elapsed();
        assert!(
            waited >= WAIT && waited < WAIT + POLL * 2,
            "waited {waited:?}"
        );
        let said = said.borrow();
        assert_eq!(said.first(), Some(&0));
        assert!(said.len() >= 8, "the wait line is refreshed: {said:?}");
    }

    // An idle engine that fails to load is a real failure: no wait, no announcement.
    #[tokio::test(start_paused = true)]
    async fn an_idle_engine_fails_at_once() {
        let t0 = tokio::time::Instant::now();
        let said = RefCell::new(Vec::new());
        let ok = retry_while_busy(
            || async { false },
            || async { false },
            |s| said.borrow_mut().push(s),
            || false,
            WAIT,
            POLL,
        )
        .await;
        assert!(!ok);
        assert_eq!(t0.elapsed(), Duration::ZERO);
        assert!(said.borrow().is_empty());
    }

    // The client leaving ends the wait.
    #[tokio::test(start_paused = true)]
    async fn the_client_leaving_ends_the_wait() {
        let t0 = tokio::time::Instant::now();
        let polls = Cell::new(0u32);
        let ok = retry_while_busy(
            || async { false },
            || async { true },
            |_| {},
            || {
                polls.set(polls.get() + 1);
                polls.get() > 3
            },
            WAIT,
            POLL,
        )
        .await;
        assert!(!ok);
        assert!(t0.elapsed() < WAIT);
    }

    // A first try that works never looks at the engine's state.
    #[tokio::test(start_paused = true)]
    async fn a_load_that_works_first_time_does_not_wait() {
        let asked = Cell::new(false);
        let ok = retry_while_busy(
            || async { true },
            || {
                asked.set(true);
                async { true }
            },
            |_| panic!("no announcement"),
            || false,
            WAIT,
            POLL,
        )
        .await;
        assert!(ok);
        assert!(!asked.get());
    }
}
