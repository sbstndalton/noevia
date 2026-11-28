//! Diary S3 (`DIARY_RUST_INDEX_SUPPORT=1`): native `INDEX.md` support across managed reads,
//! writes, recovery, and exchanges, plus batched cold-open dirty marking in `recovery.rs`.
//!
//! Switch convention (strict):
//! - unset / `""` / `"0"` => OFF (default: exact pre-S3 behaviour; `index_enabled=true` tenants
//!   continue to 421-decline to Python).
//! - `"1"` => ON.
//! - any other value (including non-UTF-8 `OsString`) => refuse startup with exit code 2 without
//!   echoing the value.

use crate::corpus;
use crate::write::{self, PyVal, WriteFailure};
use crate::writes::{self, Ctx};
use diary_index_transform as ix;
use serde_json::{json, Value};
use std::ffi::OsStr;

/// Strict switch enabling native `INDEX.md` support and batched cold-open recovery.
pub const SWITCH: &str = "DIARY_RUST_INDEX_SUPPORT";

/// Error message for any invalid `DIARY_RUST_INDEX_SUPPORT` value (never echoes the value).
pub const INVALID_SWITCH_MSG: &str =
    "invalid DIARY_RUST_INDEX_SUPPORT value (expected unset, empty, 0, or 1)";

/// Strict parser for `DIARY_RUST_INDEX_SUPPORT`.
pub fn parse_switch(raw: Option<&str>) -> Result<bool, &'static str> {
    match raw {
        None | Some("") | Some("0") => Ok(false),
        Some("1") => Ok(true),
        Some(_) => Err(INVALID_SWITCH_MSG),
    }
}

/// Strict `OsStr` parser for `DIARY_RUST_INDEX_SUPPORT`. Non-UTF-8 values are rejected without
/// echoing them.
pub fn parse_switch_os(raw: Option<&OsStr>) -> Result<bool, &'static str> {
    match raw {
        None => Ok(false),
        Some(v) => match v.to_str() {
            Some(s) => parse_switch(Some(s)),
            None => Err(INVALID_SWITCH_MSG),
        },
    }
}

/// Read and validate `DIARY_RUST_INDEX_SUPPORT` from the process environment.
pub fn from_env() -> Result<bool, &'static str> {
    parse_switch_os(std::env::var_os(SWITCH).as_deref())
}

/// Python `corpus_store.sanitize_index_ops`: keep only well-formed index edit ops (JSON objects
/// with a string `text`, and a string `replacement` when that key is present).
pub fn sanitize_index_ops(ops: &Value) -> Vec<Value> {
    let Some(arr) = ops.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter(|op| {
            let Some(obj) = op.as_object() else {
                return false;
            };
            let text_ok = obj.get("text").is_some_and(Value::is_string);
            let repl_ok = match obj.get("replacement") {
                None => true,
                Some(v) => v.is_string(),
            };
            text_ok && repl_ok
        })
        .cloned()
        .collect()
}

/// Enqueue and apply an `index_month` journal entry when the tenant has `INDEX.md` enabled in
/// monthly layout (matching `CorpusStore.log_exchange` in `corpus_store.py`).
///
/// A transient apply failure leaves the journal row pending for replay without failing an already
/// persisted exchange; a `Refused` (backup intent) error propagates to the caller.
pub fn register_month_if_enabled(
    c: &Ctx<'_>,
    month: &str,
    label: &str,
) -> Result<(), write::Error> {
    if !c.layout.index_enabled || c.layout.daily {
        return Ok(());
    }
    let index_path = corpus::index_path(c.layout);
    c.journal.mark_dirty(&index_path)?;
    let payload = write::py_json(&[("month", PyVal::Str(month)), ("label", PyVal::Str(label))]);
    let id = c.journal.enqueue("index_month", &payload)?;
    let _ = writes::apply_entry(c, &id, || {
        c.store.guarded_write(&index_path, |current| {
            let mut idx = ix::parse_index(current).map_err(|e| e.to_string())?;
            let changed = ix::register_month(&mut idx, label, month).map_err(|e| e.to_string())?;
            Ok((
                if changed {
                    idx.render().map_err(|e| e.to_string())?
                } else {
                    current.unwrap_or("").to_string()
                },
                changed,
            ))
        })
    })?;
    Ok(())
}

/// Convert sanitized JSON ops into `diary_index_transform::EditOp`.
fn to_edit_ops(ops: &[Value]) -> Result<Vec<ix::EditOp>, WriteFailure> {
    ops.iter()
        .map(|v| {
            let text = v
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| WriteFailure::Permanent("missing text".into()))?;
            let replacement = match v.get("replacement") {
                None => None,
                Some(Value::String(s)) => Some(Some(s.clone())),
                _ => return Err(WriteFailure::Permanent("invalid replacement".into())),
            };
            Ok(ix::EditOp {
                action: v
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                text: text.to_string(),
                replacement,
                date: v.get("date").and_then(Value::as_str).map(str::to_owned),
            })
        })
        .collect()
}

/// Enqueue and apply `index_update` standing-section edits (matching
/// `CorpusStore.update_standing_sections` in `corpus_store.py`).
/// Returns `Ok(None)` when `index_enabled` is false or both sanitized op lists are empty.
pub fn update_standing_sections(
    c: &Ctx<'_>,
    open_questions: &Value,
    timeline: &Value,
    today: &str,
) -> Result<Option<String>, write::Error> {
    if !c.layout.index_enabled {
        return Ok(None);
    }
    let oq = sanitize_index_ops(open_questions);
    let tl = sanitize_index_ops(timeline);
    if oq.is_empty() && tl.is_empty() {
        return Ok(None);
    }
    let index_path = corpus::index_path(c.layout);
    c.journal.mark_dirty(&index_path)?;
    let payload = json!({
        "open_questions": oq,
        "timeline": tl,
        "today": today,
    })
    .to_string();
    let id = c.journal.enqueue("index_update", &payload)?;
    let _ = writes::apply_entry(c, &id, || {
        let oq_ops = to_edit_ops(&oq)?;
        let tl_ops = to_edit_ops(&tl)?;
        c.store.guarded_write(&index_path, |current| {
            let mut idx = ix::parse_index(current).map_err(|e| e.to_string())?;
            let changed = ix::apply_index_edits(&mut idx, &oq_ops, &tl_ops, today)
                .map_err(|e| e.to_string())?;
            Ok((
                if changed {
                    idx.render().map_err(|e| e.to_string())?
                } else {
                    current.unwrap_or("").to_string()
                },
                changed,
            ))
        })
    })?;
    Ok(Some(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_switch_accepts_only_off_and_one() {
        assert_eq!(parse_switch(None), Ok(false));
        assert_eq!(parse_switch(Some("")), Ok(false));
        assert_eq!(parse_switch(Some("0")), Ok(false));
        assert_eq!(parse_switch(Some("1")), Ok(true));
        for bad in ["on", "true", "yes", "2", " 1", "1 ", "00", "off", "secret!"] {
            assert_eq!(parse_switch(Some(bad)), Err(INVALID_SWITCH_MSG));
        }
        assert!(!INVALID_SWITCH_MSG.contains("secret!"));
    }

    #[cfg(unix)]
    #[test]
    fn strict_switch_rejects_non_utf8_os_string_without_echoing() {
        use std::os::unix::ffi::OsStrExt;
        let bad = OsStr::from_bytes(b"secret-\xff-value");
        assert_eq!(parse_switch_os(Some(bad)), Err(INVALID_SWITCH_MSG));
        assert!(!INVALID_SWITCH_MSG.contains("secret"));
    }

    #[test]
    fn sanitize_index_ops_matches_python_rules() {
        let raw = json!([
            {"action": "add", "text": "Keep me"},
            {"action": "replace", "text": "Old", "replacement": "New"},
            {"action": "add", "text": 123},
            {"action": "replace", "text": "Bad repl", "replacement": null},
            "not-an-object",
            {"text": "Minimal valid"}
        ]);
        let kept = sanitize_index_ops(&raw);
        assert_eq!(kept.len(), 3);
        assert_eq!(
            kept.first().and_then(|v| v.get("text")),
            Some(&json!("Keep me"))
        );
        assert_eq!(
            kept.get(1).and_then(|v| v.get("replacement")),
            Some(&json!("New"))
        );
        assert_eq!(
            kept.get(2).and_then(|v| v.get("text")),
            Some(&json!("Minimal valid"))
        );
        assert!(sanitize_index_ops(&json!("not-a-list")).is_empty());
        assert!(sanitize_index_ops(&json!(null)).is_empty());
    }
}
