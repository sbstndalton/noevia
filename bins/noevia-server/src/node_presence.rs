//! Whether Node is provably absent: the runtime proof the Node-only acknowledgements and the front-only
//! embedding owner need before they act without Node (chat executor slice 2, sbstndalton/noevia#3259).
//!
//! Node answers on one loopback address (`config.upstream`). "Absent" is a claim that nothing can still act
//! for Node, so it is deliberately hard to reach:
//! - a connection that is ACCEPTED means Node (or something) is there: never absent;
//! - a connection that is REFUSED means no listener. The first refusal only starts a clock: a Node that is
//!   shutting down closes its listener first and may still finish a write it already had in flight (a grant
//!   redeemed up to [`SETTLE`] earlier is still honoured by its own 2 s dispatch window), so absence is
//!   proven only once the refusals have lasted [`SETTLE`] with no accepted connection in between;
//! - a timeout, a reset, an unreachable network or any other error proves nothing: not absent, and the clock
//!   is cleared.
//!
//! The probe is a bare TCP connect that is closed at once (no bytes sent). It never logs. A caller that cannot
//! wait (a user's revoke) treats "not yet proven" as "Node may be there" and fails as it always did, so the
//! user's retry succeeds; [`NodePresence::confirm_absent`] polls for a caller that can wait (a worker's start).
use std::io::ErrorKind;
use std::sync::Mutex;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::time::Instant;

/// A strict `^1$` switch (the slice 2 switches): unset, empty or `0` is off, exactly `1` is on, anything else
/// refuses the start without echoing the value.
pub fn parse_strict(name: &str, raw: Option<&str>) -> Result<bool, String> {
    match raw {
        None | Some("") | Some("0") => Ok(false),
        Some("1") => Ok(true),
        Some(_) => Err(format!("{name} must be unset, 0 or 1")),
    }
}

/// How long refusals must have lasted before Node counts as absent: past the 2 s grant dispatch window
/// (rust-approval-registry.cjs DISPATCH_WINDOW_MS) and the turn-fence trust window, plus a margin.
pub const SETTLE: Duration = Duration::from_millis(2_500);
/// One connect attempt; a loopback refusal is immediate, so anything slower is "no answer".
pub const CONNECT: Duration = Duration::from_millis(250);
/// How often [`NodePresence::confirm_absent`] asks again.
const POLL: Duration = Duration::from_millis(250);

#[derive(Debug)]
pub struct NodePresence {
    addr: String,
    settle: Duration,
    /// When the refusals began (`None`: Node answered, or nothing has been refused since the last doubt).
    refused_since: Mutex<Option<Instant>>,
}

impl NodePresence {
    /// `authority`: `host:port` of Node's listener (`config.upstream.authority()`).
    pub fn new(authority: &str) -> Self {
        Self::with_settle(authority, SETTLE)
    }

    #[doc(hidden)]
    pub fn with_settle(authority: &str, settle: Duration) -> Self {
        Self {
            addr: authority.to_owned(),
            settle,
            refused_since: Mutex::new(None),
        }
    }

    /// One look. `true` only when the listener has been refusing for the whole settle time.
    pub async fn proven_absent(&self) -> bool {
        let seen = tokio::time::timeout(CONNECT, TcpStream::connect(&self.addr)).await;
        let Ok(mut since) = self.refused_since.lock() else {
            return false;
        };
        match seen {
            // Accepted: Node is there.
            Ok(Ok(_)) => {
                *since = None;
                false
            }
            Ok(Err(e)) if e.kind() == ErrorKind::ConnectionRefused => {
                let first = *since.get_or_insert_with(Instant::now);
                first.elapsed() >= self.settle
            }
            // No answer in time or any other error: nothing is proven.
            _ => {
                *since = None;
                false
            }
        }
    }

    /// Looks again every [`POLL`] until Node is proven absent or `wait` has passed.
    pub async fn confirm_absent(&self, wait: Duration) -> bool {
        let end = Instant::now() + wait;
        loop {
            if self.proven_absent().await {
                return true;
            }
            if Instant::now() >= end {
                return false;
            }
            tokio::time::sleep(POLL).await;
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Real sockets, real (short) time: a paused clock would fire the connect timeout before the loopback
    /// handshake is polled.
    const FAST: Duration = Duration::from_millis(300);

    /// A port nothing listens on (bound, then closed).
    async fn dead_port() -> String {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a = l.local_addr().unwrap().to_string();
        drop(l);
        a
    }

    #[test]
    fn the_switches_are_strict() {
        for off in [None, Some(""), Some("0")] {
            assert_eq!(parse_strict("X", off), Ok(false));
        }
        assert_eq!(parse_strict("X", Some("1")), Ok(true));
        for bad in ["true", "on", "2", " 1", "1 ", "01", "secret-val"] {
            let e = parse_strict("X", Some(bad)).unwrap_err();
            assert!(e.contains('X') && !e.contains("secret-val"), "{e}");
        }
    }

    #[tokio::test]
    async fn refusals_prove_absence_only_after_the_settle_time() {
        let p = NodePresence::with_settle(&dead_port().await, FAST);
        // The first refusal starts the clock and proves nothing yet.
        assert!(!p.proven_absent().await);
        assert!(!p.proven_absent().await);
        tokio::time::sleep(FAST + Duration::from_millis(50)).await;
        assert!(p.proven_absent().await);
    }

    #[tokio::test]
    async fn an_accepted_connection_is_never_absent_and_resets_the_clock() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let p = NodePresence::with_settle(&addr, FAST);
        assert!(!p.proven_absent().await);
        // Node stops listening: refusals begin.
        drop(l);
        assert!(!p.proven_absent().await);
        tokio::time::sleep(FAST + Duration::from_millis(50)).await;
        assert!(p.proven_absent().await);
        // It comes back on the same port: present, and the next outage starts the clock afresh.
        let l = tokio::net::TcpListener::bind(&addr).await.unwrap();
        assert!(!p.proven_absent().await);
        assert!(!p.proven_absent().await);
        drop(l);
        assert!(
            !p.proven_absent().await,
            "a new outage starts a new settle time"
        );
        tokio::time::sleep(FAST + Duration::from_millis(50)).await;
        assert!(p.proven_absent().await);
    }

    #[tokio::test]
    async fn a_malformed_address_proves_nothing() {
        let p = NodePresence::with_settle("not an address", Duration::ZERO);
        for _ in 0..3 {
            assert!(!p.proven_absent().await);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[tokio::test]
    async fn confirm_absent_waits_out_the_settle_time_within_its_budget() {
        let p = NodePresence::with_settle(&dead_port().await, FAST);
        assert!(p.confirm_absent(Duration::from_secs(3)).await);
        let q = NodePresence::with_settle(&dead_port().await, Duration::from_secs(30));
        assert!(!q.confirm_absent(Duration::from_millis(600)).await);
    }
}
