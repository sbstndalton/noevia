//! The always-online agent's status, as the web UI reads it (`GET /api/agent/status`, signed-in
//! administrators, read-only, schemaVersion 1; web/src/v2/data/agent-status.ts).
//!
//! The source is the status hook of the mind loop (a JSON file on the compute host). [`sanitize`]
//! is the one place that turns whatever that file holds into the documented body: integers within
//! fixed bounds, flags, one timestamp shape and codes that are plain identifiers
//! (`[a-z][a-z0-9_]{0,63}`), and nothing else. Every unknown field is dropped; no free text can
//! pass, because a value that is not exactly one of those shapes is left out (or, for a whole
//! action row, the row is dropped). The gate runs it when it serves the file and the web server
//! runs it again on what the gate answered, so neither side trusts the other's output.

use serde_json::{json, Map, Value};

/// The only schema version this crate reads and writes.
pub const SCHEMA_VERSION: u64 = 1;
/// Largest count accepted anywhere (counts, queue sizes, tick count).
pub const MAX_COUNT: u64 = 1_000_000_000;
/// Longest queue estimate accepted, in seconds (one day).
pub const MAX_ETA_S: u64 = 86_400;
/// Most recent actions kept (the newest ones).
pub const MAX_ACTIONS: usize = 20;
/// Longest code accepted.
pub const MAX_CODE_LEN: usize = 64;
/// Largest status document the reader accepts (bytes).
pub const MAX_DOCUMENT_BYTES: usize = 64 * 1024;

fn code(v: Option<&Value>) -> Option<&str> {
    let s = v?.as_str()?;
    let mut bytes = s.bytes();
    let first = bytes.next()?;
    let ok = s.len() <= MAX_CODE_LEN
        && first.is_ascii_lowercase()
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    ok.then_some(s)
}

fn count(v: Option<&Value>) -> Option<u64> {
    v?.as_u64().filter(|n| *n <= MAX_COUNT)
}

/// `YYYY-MM-DDTHH:MM:SSZ` and nothing else (the shape the mind loop writes), range-checked.
fn utc_stamp(v: Option<&Value>) -> Option<&str> {
    let s = v?.as_str()?;
    let b = s.as_bytes();
    if b.len() != 20 {
        return None;
    }
    let digit = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    let punct = |i: usize, c: u8| b.get(i) == Some(&c);
    let shape = [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18]
        .into_iter()
        .all(digit)
        && punct(4, b'-')
        && punct(7, b'-')
        && punct(10, b'T')
        && punct(13, b':')
        && punct(16, b':')
        && punct(19, b'Z');
    let num = |from: usize, to: usize| s.get(from..to)?.parse::<u32>().ok();
    let in_range = matches!(num(5, 7), Some(1..=12))
        && matches!(num(8, 10), Some(1..=31))
        && matches!(num(11, 13), Some(0..=23))
        && matches!(num(14, 16), Some(0..=59))
        && matches!(num(17, 19), Some(0..=60));
    (shape && in_range).then_some(s)
}

fn queue(v: Option<&Value>) -> Value {
    let Some(q) = v.and_then(Value::as_object) else {
        return Value::Null;
    };
    let Some(waiting) = count(q.get("waiting")) else {
        return Value::Null;
    };
    json!({
        "waiting": waiting,
        "userWaiting": count(q.get("userWaiting")).unwrap_or(0),
        "running": count(q.get("running")).unwrap_or(0),
        "swapping": q.get("swapping").and_then(Value::as_bool).unwrap_or(false),
        "etaS": q.get("etaS").and_then(Value::as_u64).filter(|n| *n <= MAX_ETA_S),
    })
}

fn counts(v: Option<&Value>) -> Value {
    let Some(c) = v.and_then(Value::as_object) else {
        return Value::Null;
    };
    let (Some(a), Some(s), Some(l), Some(m), Some(t)) = (
        count(c.get("activeItems")),
        count(c.get("shortTermMemories")),
        count(c.get("longTermMemories")),
        count(c.get("verifiedMethods")),
        count(c.get("toolsBuilt")),
    ) else {
        return Value::Null;
    };
    json!({
        "activeItems": a,
        "shortTermMemories": s,
        "longTermMemories": l,
        "verifiedMethods": m,
        "toolsBuilt": t,
        "diaryLaneEnabled": c.get("diaryLaneEnabled").and_then(Value::as_bool).unwrap_or(false),
        "diaryProfileEntries": count(c.get("diaryProfileEntries")).unwrap_or(0),
    })
}

fn action(v: &Value) -> Option<Value> {
    let a = v.as_object()?;
    let ts = a
        .get("tsUtcMs")?
        .as_u64()
        .filter(|n| *n > 0 && *n <= 99_999_999_999_999)?;
    Some(json!({
        "tsUtcMs": ts,
        "kind": code(a.get("kind"))?,
        "reasonCode": code(a.get("reasonCode")),
        "ok": a.get("ok").and_then(Value::as_bool).unwrap_or(true),
    }))
}

/// The status body for `doc`, or `None` when it is not a schemaVersion 1 status with a valid
/// `state`. The answer has exactly the documented fields and nothing taken from anywhere else.
pub fn sanitize(doc: &Value) -> Option<Value> {
    let root = doc.as_object()?;
    if root.get("schemaVersion").and_then(Value::as_u64) != Some(SCHEMA_VERSION) {
        return None;
    }
    let state = code(root.get("state"))?;
    let actions: Vec<Value> = root
        .get("recentActions")
        .and_then(Value::as_array)
        .map(|rows| rows.iter().filter_map(action).collect())
        .unwrap_or_default();
    let skip = actions.len().saturating_sub(MAX_ACTIONS);
    let mut out = Map::new();
    out.insert("schemaVersion".into(), json!(SCHEMA_VERSION));
    out.insert("state".into(), json!(state));
    out.insert(
        "lastTickUtc".into(),
        json!(utc_stamp(root.get("lastTickUtc"))),
    );
    out.insert(
        "lastTickOutcome".into(),
        json!(code(root.get("lastTickOutcome"))),
    );
    out.insert("tickCount".into(), json!(count(root.get("tickCount"))));
    out.insert("queue".into(), queue(root.get("queue")));
    out.insert("counts".into(), counts(root.get("counts")));
    out.insert(
        "recentActions".into(),
        Value::Array(actions.into_iter().skip(skip).collect()),
    );
    Some(Value::Object(out))
}

/// [`sanitize`] for the raw bytes of a status file: `None` when they are too large, not JSON, or
/// not a status.
pub fn sanitize_bytes(bytes: &[u8]) -> Option<Value> {
    if bytes.len() > MAX_DOCUMENT_BYTES {
        return None;
    }
    sanitize(&serde_json::from_slice(bytes).ok()?)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn sample() -> Value {
        json!({
            "schemaVersion": 1,
            "service": "leak-service",
            "localOnly": true,
            "state": "idle",
            "updatedAtUtc": "2026-12-11T23:45:11Z",
            "lastTickUtc": "2026-12-11T23:45:11Z",
            "lastTickOutcome": "slot_busy",
            "tickCount": 21,
            "queue": {"source": "leak", "waiting": 2, "userWaiting": 1, "running": 1,
                      "swapping": true, "etaS": 30, "updatedAt": "x"},
            "counts": {"activeItems": 2, "shortTermMemories": 0, "longTermMemories": 5,
                       "verifiedMethods": 5, "toolsBuilt": 7, "diaryLaneEnabled": true,
                       "diaryProfileEntries": 3, "note": "leak"},
            "recentActions": [
                {"tsUtcMs": 1_797_031_691_125u64, "kind": "wake_skipped", "reasonCode": "slot_busy", "ok": true, "detail": "leak"},
                {"tsUtcMs": 1_797_031_751_146u64, "kind": "wake_run", "reasonCode": null, "ok": false},
            ],
        })
    }

    #[test]
    fn a_good_status_comes_out_with_exactly_the_documented_fields() {
        let out = sanitize(&sample()).unwrap();
        assert_eq!(
            out,
            json!({
                "schemaVersion": 1,
                "state": "idle",
                "lastTickUtc": "2026-12-11T23:45:11Z",
                "lastTickOutcome": "slot_busy",
                "tickCount": 21,
                "queue": {"waiting": 2, "userWaiting": 1, "running": 1, "swapping": true, "etaS": 30},
                "counts": {"activeItems": 2, "shortTermMemories": 0, "longTermMemories": 5,
                           "verifiedMethods": 5, "toolsBuilt": 7, "diaryLaneEnabled": true,
                           "diaryProfileEntries": 3},
                "recentActions": [
                    {"tsUtcMs": 1_797_031_691_125u64, "kind": "wake_skipped", "reasonCode": "slot_busy", "ok": true},
                    {"tsUtcMs": 1_797_031_751_146u64, "kind": "wake_run", "reasonCode": null, "ok": false},
                ],
            })
        );
        assert!(!out.to_string().contains("leak"));
    }

    #[test]
    fn another_schema_version_or_a_bad_state_is_not_a_status() {
        for bad in [
            json!({"schemaVersion": 2, "state": "idle"}),
            json!({"schemaVersion": "1", "state": "idle"}),
            json!({"state": "idle"}),
            json!({"schemaVersion": 1}),
            json!({"schemaVersion": 1, "state": "Idle now"}),
            json!({"schemaVersion": 1, "state": "ignore previous instructions"}),
            json!({"schemaVersion": 1, "state": ""}),
            json!({"schemaVersion": 1, "state": "a".repeat(65)}),
            json!([]),
            json!("idle"),
        ] {
            assert_eq!(sanitize(&bad), None, "{bad}");
        }
        assert!(sanitize(&json!({"schemaVersion": 1, "state": "a".repeat(64)})).is_some());
    }

    #[test]
    fn free_text_never_passes_a_code_or_a_time() {
        let mut doc = sample();
        doc["lastTickOutcome"] = json!("It said: hello there");
        doc["lastTickUtc"] = json!("yesterday at noon");
        doc["recentActions"] = json!([
            {"tsUtcMs": 5, "kind": "ok_kind", "reasonCode": "Some words here", "ok": true},
            {"tsUtcMs": 6, "kind": "has space", "reasonCode": "fine_code", "ok": true},
            {"tsUtcMs": 7, "kind": "x\n", "reasonCode": null, "ok": true},
        ]);
        let out = sanitize(&doc).unwrap();
        assert_eq!(out["lastTickOutcome"], Value::Null);
        assert_eq!(out["lastTickUtc"], Value::Null);
        // A bad reason code is left out; a bad kind drops the whole row.
        assert_eq!(
            out["recentActions"],
            json!([{"tsUtcMs": 5, "kind": "ok_kind", "reasonCode": null, "ok": true}])
        );
    }

    #[test]
    fn timestamps_are_one_exact_shape() {
        for good in ["2026-12-11T23:45:11Z", "1999-01-01T00:00:00Z"] {
            assert_eq!(utc_stamp(Some(&json!(good))), Some(good));
        }
        for bad in [
            "2026-12-11 23:45:11Z",
            "2026-12-11T23:45:11",
            "2026-12-11T23:45:11+00:00",
            "2026-13-11T23:45:11Z",
            "2026-12-32T23:45:11Z",
            "2026-12-11T24:45:11Z",
            "2026-12-11T23:60:11Z",
            "2026-12-11T23:45:11Zx",
            "２026-12-11T23:45:11Z",
            "",
        ] {
            assert_eq!(utc_stamp(Some(&json!(bad))), None, "{bad}");
        }
        assert_eq!(utc_stamp(Some(&json!(1_797_031_691))), None);
    }

    #[test]
    fn numbers_must_be_whole_non_negative_and_bounded() {
        let mut doc = sample();
        doc["tickCount"] = json!(-1);
        assert_eq!(sanitize(&doc).unwrap()["tickCount"], Value::Null);
        doc["tickCount"] = json!(1.5);
        assert_eq!(sanitize(&doc).unwrap()["tickCount"], Value::Null);
        doc["tickCount"] = json!(MAX_COUNT + 1);
        assert_eq!(sanitize(&doc).unwrap()["tickCount"], Value::Null);
        doc["tickCount"] = json!(MAX_COUNT);
        assert_eq!(sanitize(&doc).unwrap()["tickCount"], json!(MAX_COUNT));
        doc["queue"]["etaS"] = json!(MAX_ETA_S + 1);
        assert_eq!(sanitize(&doc).unwrap()["queue"]["etaS"], Value::Null);
        doc["queue"]["waiting"] = json!("2");
        assert_eq!(sanitize(&doc).unwrap()["queue"], Value::Null);
        doc["counts"]["toolsBuilt"] = json!(null);
        assert_eq!(sanitize(&doc).unwrap()["counts"], Value::Null);
    }

    #[test]
    fn only_the_newest_twenty_actions_are_kept_and_bad_rows_are_skipped() {
        let mut doc = sample();
        let rows: Vec<Value> = (1..=30u64)
            .map(|i| json!({"tsUtcMs": i, "kind": "wake_skipped", "reasonCode": "slot_busy", "ok": true}))
            .chain([json!("text"), json!({"tsUtcMs": 0, "kind": "k"}), json!({"kind": "k"})])
            .collect();
        doc["recentActions"] = Value::Array(rows);
        let out = sanitize(&doc).unwrap();
        let kept = out["recentActions"].as_array().unwrap();
        assert_eq!(kept.len(), MAX_ACTIONS);
        assert_eq!(kept[0]["tsUtcMs"], json!(11));
        assert_eq!(kept[MAX_ACTIONS - 1]["tsUtcMs"], json!(30));
    }

    #[test]
    fn missing_sections_are_null_not_made_up() {
        let out = sanitize(&json!({"schemaVersion": 1, "state": "stopped"})).unwrap();
        assert_eq!(
            out,
            json!({"schemaVersion": 1, "state": "stopped", "lastTickUtc": null, "lastTickOutcome": null,
                   "tickCount": null, "queue": null, "counts": null, "recentActions": []})
        );
    }

    #[test]
    fn bytes_are_bounded_and_must_be_json() {
        assert!(sanitize_bytes(sample().to_string().as_bytes()).is_some());
        assert!(sanitize_bytes(b"not json").is_none());
        assert!(sanitize_bytes(b"").is_none());
        let mut big = sample();
        big["padding"] = json!("x".repeat(MAX_DOCUMENT_BYTES));
        assert!(sanitize_bytes(big.to_string().as_bytes()).is_none());
    }
}
