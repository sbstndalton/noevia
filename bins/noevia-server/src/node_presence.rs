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
/// How long a caller that can wait (a revoke, a fence notification, an embedding proof) lets
/// [`NodePresence::confirm_absent`] run: the settle time plus a margin for the polling step.
pub const ABSENT_WAIT: Duration = Duration::from_millis(3_000);
/// One connect attempt; a loopback refusal is immediate, so anything slower is "no answer".
pub const CONNECT: Duration = Duration::from_millis(250);
/// How often [`NodePresence::confirm_absent`] asks again.
const POLL: Duration = Duration::from_millis(250);

/// Refusals further apart than this are not "continuous": [`NodePresence::confirm_absent`] samples every
/// [`POLL`] and a sample takes at most [`CONNECT`], so a longer silence between two refusals means Node may have
/// been up in between (a restart that listened and stopped again), and the settle clock starts afresh.
const GAP: Duration = Duration::from_millis(750);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    /// Node's listener accepted a connection.
    Present,
    /// Nothing listens (refused).
    Refused,
    /// No answer in time or another error: nothing is proven either way.
    Unknown,
}

#[derive(Debug, Default)]
struct Clock {
    /// When the current run of consecutive refusals began.
    since: Option<Instant>,
    /// The latest refusal of that run.
    last: Option<Instant>,
}

#[derive(Debug)]
pub struct NodePresence {
    addr: String,
    settle: Duration,
    clock: Mutex<Clock>,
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
            clock: Mutex::new(Clock::default()),
        }
    }

    async fn look(&self) -> (Look, bool) {
        let seen = tokio::time::timeout(CONNECT, TcpStream::connect(&self.addr)).await;
        let Ok(mut clock) = self.clock.lock() else {
            return (Look::Unknown, false);
        };
        match seen {
            // Accepted: Node is there.
            Ok(Ok(_)) => {
                *clock = Clock::default();
                (Look::Present, false)
            }
            Ok(Err(e)) if e.kind() == ErrorKind::ConnectionRefused => {
                let now = Instant::now();
                // Only CONSECUTIVE refusals count: a long silence since the last one (a stale first refusal,
                // Node up and down again in between) starts the run over.
                let stale = clock.last.is_none_or(|last| now.duration_since(last) > GAP);
                if stale || clock.since.is_none() {
                    clock.since = Some(now);
                }
                clock.last = Some(now);
                let long = clock
                    .since
                    .is_some_and(|since| now.duration_since(since) >= self.settle);
                (Look::Refused, long)
            }
            // No answer in time or any other error: nothing is proven.
            _ => {
                *clock = Clock::default();
                (Look::Unknown, false)
            }
        }
    }

    /// One look. `true` only when the listener has been refusing, look after look, for the whole settle time.
    pub async fn proven_absent(&self) -> bool {
        self.look().await.1
    }

    /// Looks again every [`POLL`] until Node is proven absent or `wait` has passed. It gives up at once when
    /// Node is answering (or the connect gave no answer): only refusals are worth waiting on.
    pub async fn confirm_absent(&self, wait: Duration) -> bool {
        let end = Instant::now() + wait;
        loop {
            let (seen, long) = self.look().await;
            if long {
                return true;
            }
            if seen != Look::Refused || Instant::now() >= end {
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
        // Consecutive refusals (each within the gap of the last) reach the settle time.
        assert!(p.confirm_absent(Duration::from_secs(2)).await);
    }

    /// The stale-timer case: one refusal, a long gap (Node was up or the proof was simply not asked), then a
    /// refusal. That is NOT a settle time of continuous refusals.
    #[tokio::test]
    async fn a_stale_refusal_does_not_count_towards_the_settle_time() {
        let p = NodePresence::with_settle(&dead_port().await, FAST);
        assert!(!p.proven_absent().await);
        tokio::time::sleep(FAST + GAP + Duration::from_millis(100)).await;
        assert!(
            !p.proven_absent().await,
            "a stale first refusal plus one fresh one is not absent"
        );
        // The run began again at the fresh refusal and still has to last the settle time.
        assert!(p.confirm_absent(Duration::from_secs(2)).await);
    }

    /// Node restarts (listens, then goes away again) while the proof is only asked now and then: the absence
    /// clock of the first outage must not carry over into the second.
    #[tokio::test]
    async fn a_node_restart_does_not_carry_the_absence_clock_over() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let p = NodePresence::with_settle(&addr, FAST);
        drop(l);
        assert!(!p.proven_absent().await); // first outage: clock starts
        // Node is back on the same port for a while (nobody asks), then goes away again.
        let l = tokio::net::TcpListener::bind(&addr).await.unwrap();
        tokio::time::sleep(FAST + GAP).await;
        drop(l);
        assert!(
            !p.proven_absent().await,
            "the second outage starts its own clock"
        );
        assert!(p.confirm_absent(Duration::from_secs(2)).await);
    }

    /// `confirm_absent` does not wait out its budget on a Node that answers.
    #[tokio::test]
    async fn confirm_absent_returns_at_once_when_node_answers() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let p = NodePresence::with_settle(&l.local_addr().unwrap().to_string(), FAST);
        let began = std::time::Instant::now();
        assert!(!p.confirm_absent(Duration::from_secs(5)).await);
        assert!(began.elapsed() < Duration::from_millis(500));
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
        assert!(p.confirm_absent(Duration::from_secs(2)).await);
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
