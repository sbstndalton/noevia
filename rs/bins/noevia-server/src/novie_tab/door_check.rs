//! Shared fail-closed polling helper: asks the door whether the screen may be shown.
//! No log lines, times, or counts are kept or printed here.

use super::door::{self, Ask, Event};
use super::{only, Settings};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// How often an open screen line re-asks the door (twice per second).
pub const POLL_EVERY: Duration = Duration::from_millis(500);
/// Hard deadline for a single door check and for the gap since the last confirmed `true`.
pub const LATE_AFTER: Duration = Duration::from_millis(1000);

/// Sends one `status` request bounded by `wait` and returns its single `State` event, if valid.
pub async fn ask_state(settings: &Settings, fields: Value, wait: Duration) -> Option<Event> {
    let events = door::once_within(settings, Ask::new("status", fields), wait)
        .await
        .ok()?;
    match only(events).ok()? {
        ev @ Event::State { .. } => Some(ev),
        _ => None,
    }
}

/// Asks the door (without a pass) whether the screen may be shown right now. Anything else is `false`.
pub async fn screen_open(settings: &Settings, wait: Duration) -> bool {
    matches!(
        ask_state(settings, json!({}), wait).await,
        Some(Event::State {
            screen_open: Some(true),
            ..
        })
    )
}

/// Polls `check` every `poll_every` with a hard `late_after` deadline from the last confirmed `true`.
/// Returns as soon as `check` returns `false`, hangs past `late_after`, or stops answering in time.
pub async fn until_closed<F, Fut>(poll_every: Duration, late_after: Duration, mut check: F)
where
    F: FnMut(Duration) -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let mut last_ok = Instant::now();
    loop {
        let next_poll = last_ok + poll_every;
        let deadline = last_ok + late_after;
        tokio::select! {
            biased;
            () = tokio::time::sleep_until(deadline.into()) => return,
            () = tokio::time::sleep_until(next_poll.into()) => {}
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return;
        }
        let ok = tokio::select! {
            biased;
            () = tokio::time::sleep_until(deadline.into()) => false,
            got = check(remaining) => got,
        };
        if !ok {
            return;
        }
        last_ok = Instant::now();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[test]
    fn screen_open_field_is_strict_bool() {
        let parse = |extra: Value| -> Option<bool> {
            let mut v = json!({"event": "state", "unlocked": false});
            if let (Some(dst), Some(src)) = (v.as_object_mut(), extra.as_object()) {
                for (k, val) in src {
                    dst.insert(k.clone(), val.clone());
                }
            }
            match serde_json::from_value::<Event>(v).unwrap() {
                Event::State { screen_open, .. } => screen_open,
                _ => None,
            }
        };
        assert_eq!(parse(json!({"screen_open": true})), Some(true));
        assert_eq!(parse(json!({"screen_open": false})), Some(false));
        assert_eq!(parse(json!({})), None);
        for bad in [json!("true"), json!(1), json!(null), json!({}), json!([true])] {
            assert_eq!(parse(json!({"screen_open": bad})), None);
        }
    }

    #[tokio::test]
    async fn until_closed_stops_on_false_and_late_answer() {
        let calls = Arc::new(AtomicUsize::new(0));
        let c = Arc::clone(&calls);
        let started = Instant::now();
        until_closed(
            Duration::from_millis(25),
            Duration::from_millis(120),
            move |_| {
                let n = c.fetch_add(1, Ordering::SeqCst);
                async move { n == 0 }
            },
        )
        .await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(started.elapsed() < Duration::from_millis(300));

        let started = Instant::now();
        until_closed(
            Duration::from_millis(20),
            Duration::from_millis(100),
            |_| async {
                tokio::time::sleep(Duration::from_millis(500)).await;
                true
            },
        )
        .await;
        assert!(started.elapsed() < Duration::from_millis(250));
    }

    #[test]
    fn door_check_source_contains_no_logging_calls() {
        let src = include_str!("door_check.rs");
        let code = src.split("#[cfg(test)]").next().unwrap_or(src);
        for forbidden in ["eprintln!", "println!", "tracing::", "log::", "note("] {
            assert!(!code.contains(forbidden), "found {forbidden}");
        }
    }
}
