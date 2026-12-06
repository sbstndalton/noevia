//! Loopback ports for tests. Dev-only: no product crate depends on this crate.
//!
//! A test that starts a process (or a server) on a port it chooses, or that needs an address where
//! nothing listens, needs a port nothing else can take in the meantime. `bind(0)` followed by
//! `drop` is not that: the port goes straight back into the kernel's ephemeral range, where another
//! process's `bind(0)` or an outgoing connection's source port can take it before the started
//! process binds it (or while the test expects "connection refused"). The test then fails to
//! listen, or a probe reaches another test's listener (test purge 2026-12-06: Diary front, router
//! and models flakes).
//!
//! [`free_port`] takes ports from BELOW the ephemeral range, never hands out the same port twice
//! in one process, and claims the port against every other test process on the machine with an
//! exclusive file lock (cargo-nextest runs one process per test, so two processes can walk the same
//! ports). Nothing listens on a returned port: it is right both for "a process I start binds it
//! later" and for "connect must be refused" ([`closed_port`], [`closed_base`]).

use std::fs::{File, OpenOptions};
use std::net::TcpListener;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};

/// Ports in the window, just below the kernel's `ip_local_port_range`.
const SPAN: u32 = 8_000;
/// Next offset into the window, shared by every call in this process.
static NEXT: AtomicU32 = AtomicU32::new(u32::MAX);
/// The claim files, kept open (and so locked) for as long as this process lives.
static HELD: Mutex<Vec<File>> = Mutex::new(Vec::new());

/// A loopback port that is free right now, taken from below the ephemeral range, claimed against
/// every other test process on this machine, and never the same port twice in one process.
///
/// Panics only if no port of the window is free (the host is out of ports).
#[allow(clippy::panic)]
pub fn free_port() -> u16 {
    let ephemeral_low = std::fs::read_to_string("/proc/sys/net/ipv4/ip_local_port_range")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<u32>().ok())
        .unwrap_or(32_768);
    let low = ephemeral_low.saturating_sub(SPAN).max(1_024);
    // A different starting point per process, so two test processes rarely walk the same ports.
    let start = std::process::id().wrapping_mul(2_654_435_761) % SPAN;
    let _ = NEXT.compare_exchange(u32::MAX, start, Ordering::SeqCst, Ordering::SeqCst);
    // Every port of the span is tried once; none free means the host is out of ports.
    (0..SPAN)
        .find_map(|_| {
            let offset = NEXT.fetch_add(1, Ordering::SeqCst) % SPAN;
            let port = u16::try_from(low + offset).ok()?;
            (claim_port(port) && TcpListener::bind(("127.0.0.1", port)).is_ok()).then_some(port)
        })
        .unwrap_or_else(|| panic!("no free loopback port below the ephemeral range"))
}

/// A loopback port nothing listens on: a connect to it is refused. The same port as [`free_port`].
pub fn closed_port() -> u16 {
    free_port()
}

/// `http://127.0.0.1:<port>` for a [`closed_port`].
pub fn closed_base() -> String {
    format!("http://127.0.0.1:{}", closed_port())
}

/// Reserves `port` against every other test process on this machine for as long as this process
/// lives: an exclusive lock on a file named for the port. The window is walked from a per-process
/// starting point, but two test processes running side by side can still pick the same free port
/// before either has started its server on it; the loser's server then failed to listen or a probe
/// reached the other test's listener. A held lock is released by the kernel when the process exits.
fn claim_port(port: u16) -> bool {
    let dir = std::env::temp_dir().join("noevia-test-ports");
    let _ = std::fs::create_dir_all(&dir);
    let Ok(file) = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(port.to_string()))
    else {
        return false;
    };
    if file.try_lock().is_err() {
        return false;
    }
    HELD.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(file);
    true
}
