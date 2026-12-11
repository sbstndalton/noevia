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
use crate::managed;
use crate::write::{self, PyVal, WriteFailure};
use crate::writes::{self, Ctx};
use diary_index_transform as ix;
use serde_json::Value;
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

/// Whether this tenant layout writes `index_month` entries into `INDEX.md`.
pub fn index_month_needed(layout: &corpus::Layout) -> bool {
    layout.index_enabled && !layout.daily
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

/// Result of inspecting whether an `index_month` link is already present in `INDEX.md`, missing
/// (and within native capacity), or must be declined to Python (unsafe path or over-capacity).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonthLinkCheck {
    AlreadyPresent,
    Missing,
    Declined,
}

/// Read-only pre-check for `index_month`: verifies `safe_key(index_path)` and that parsing,
/// registering `(label, month)`, and rendering `INDEX.md` fit within `diary_index_transform`'s
/// capacity limits. Never mutates storage or the journal.
pub fn check_month_link(
    c: &Ctx<'_>,
    month: &str,
    label: &str,
) -> Result<MonthLinkCheck, write::Error> {
    if !index_month_needed(c.layout) {
        return Ok(MonthLinkCheck::AlreadyPresent);
    }
    let index_path = corpus::index_path(c.layout);
    if !managed::safe_key(&index_path) {
        return Ok(MonthLinkCheck::Declined);
    }
    let current = c.store.get(&index_path)?;
    let text = current
        .as_ref()
        .map(|(data, _)| String::from_utf8_lossy(data));
    let Ok(mut idx) = ix::parse_index(text.as_deref()) else {
        return Ok(MonthLinkCheck::Declined);
    };
    match ix::register_month(&mut idx, label, month) {
        Ok(false) => Ok(MonthLinkCheck::AlreadyPresent),
        Ok(true) => {
            if idx.render().is_ok() {
                Ok(MonthLinkCheck::Missing)
            } else {
                Ok(MonthLinkCheck::Declined)
            }
        }
        Err(_) => Ok(MonthLinkCheck::Declined),
    }
}

/// Read-only pre-check before any mutation/enqueue for a write that will also enqueue
/// `index_month`: returns `Ok(false)` when `index_path` is unsafe or `INDEX.md` exceeds native
/// capacity (caller must decline to Python, never quarantine).
pub fn can_register_month(c: &Ctx<'_>, month: &str, label: &str) -> Result<bool, write::Error> {
    Ok(check_month_link(c, month, label)? != MonthLinkCheck::Declined)
}

/// Mark `INDEX.md` dirty and enqueue an `index_month` journal entry (without applying it yet).
/// Callers enqueue both `exchange` and `index_month` before applying either, matching Python
/// `CorpusStore.log_exchange` (`corpus_store.py:446-451`).
pub fn enqueue_month_if_enabled(
    c: &Ctx<'_>,
    month: &str,
    label: &str,
) -> Result<Option<String>, write::Error> {
    if !index_month_needed(c.layout) {
        return Ok(None);
    }
    let index_path = corpus::index_path(c.layout);
    if !managed::safe_key(&index_path) {
        return Err(write::Error::other("unsafe index path"));
    }
    c.journal.mark_dirty(&index_path)?;
    let payload = write::py_json(&[("month", PyVal::Str(month)), ("label", PyVal::Str(label))]);
    let id = c.journal.enqueue("index_month", &payload)?;
    Ok(Some(id))
}

/// Apply an already-enqueued `index_month` journal entry.
///
/// Capacity errors from `diary_index_transform` are mapped to `WriteFailure::Infra` (leaving the
/// row pending for Python recovery) and NEVER to `WriteFailure::Permanent` / quarantine.
pub fn apply_month_entry(
    c: &Ctx<'_>,
    id: &str,
    month: &str,
    label: &str,
) -> Result<bool, write::Error> {
    let index_path = corpus::index_path(c.layout);
    writes::apply_entry(c, id, || {
        c.store.guarded_write_fallible(&index_path, |current| {
            let mut idx = ix::parse_index(current)
                .map_err(|e| WriteFailure::Infra(write::Error::other(e.to_string())))?;
            let changed = ix::register_month(&mut idx, label, month)
                .map_err(|e| WriteFailure::Infra(write::Error::other(e.to_string())))?;
            let next = if changed {
                idx.render()
                    .map_err(|e| WriteFailure::Infra(write::Error::other(e.to_string())))?
            } else {
                current.unwrap_or("").to_string()
            };
            Ok((next, changed))
        })
    })
}

/// Canonical Python key order for `index_update` edit objects (matching
/// `diary/config/prompts/logging.md` and Python `corpus_store.update_standing_sections`):
/// `action`, `date`, `text`, `replacement`, followed by any remaining keys.
const INDEX_EDIT_KEY_ORDER: &[&str] = &["action", "date", "text", "replacement"];

fn serialize_index_ops(ops: &[Value]) -> String {
    let items: Vec<String> = ops
        .iter()
        .map(|op| match op.as_object() {
            Some(map) => write::py_json_object_ordered(map, INDEX_EDIT_KEY_ORDER),
            None => write::py_json_value(op),
        })
        .collect();
    format!("[{}]", items.join(", "))
}

/// Convert sanitized JSON ops into `diary_index_transform::EditOp`.
///
/// Rejects non-object ops and non-string `text`, `replacement`, `action`, or `date` fields
/// (matching `recovery::supported` at `recovery.rs:537-548` so noncanonical shapes decline to
/// Python instead of silently coercing).
pub(crate) fn to_edit_ops(ops: &[Value]) -> Result<Vec<ix::EditOp>, &'static str> {
    if ops.len() > 1000 {
        return Err("too many index edit ops");
    }
    ops.iter()
        .map(|v| {
            let obj = v.as_object().ok_or("op is not an object")?;
            let text = obj
                .get("text")
                .and_then(Value::as_str)
                .ok_or("missing or non-string text")?;
            let replacement = match obj.get("replacement") {
                None => None,
                Some(Value::String(s)) => Some(Some(s.clone())),
                Some(_) => return Err("non-string replacement"),
            };
            let action = match obj.get("action") {
                None => String::new(),
                Some(Value::String(s)) => s.clone(),
                Some(_) => return Err("non-string action"),
            };
            let date = match obj.get("date") {
                None => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(_) => return Err("non-string date"),
            };
            Ok(ix::EditOp {
                action,
                text: text.to_string(),
                replacement,
                date,
            })
        })
        .collect()
}

/// Read-only pre-check for `update_standing_sections`: verifies `safe_key(index_path)`, op shapes,
/// and that `diary_index_transform` can parse, apply, and render within capacity limits BEFORE any
/// `mark_dirty` or journal enqueue.
pub fn can_update_standing_sections(
    c: &Ctx<'_>,
    oq: &[Value],
    tl: &[Value],
    today: &str,
) -> Result<bool, write::Error> {
    let index_path = corpus::index_path(c.layout);
    if !managed::safe_key(&index_path) {
        return Ok(false);
    }
    let (Ok(oq_ops), Ok(tl_ops)) = (to_edit_ops(oq), to_edit_ops(tl)) else {
        return Ok(false);
    };
    let current = c.store.get(&index_path)?;
    let text = current
        .as_ref()
        .map(|(data, _)| String::from_utf8_lossy(data));
    let Ok(mut idx) = ix::parse_index(text.as_deref()) else {
        return Ok(false);
    };
    if ix::apply_index_edits(&mut idx, &oq_ops, &tl_ops, today).is_err() || idx.render().is_err() {
        return Ok(false);
    }
    Ok(true)
}

/// Enqueue and apply `index_update` standing-section edits (matching
/// `CorpusStore.update_standing_sections` in `corpus_store.py`).
/// Returns `Ok(None)` when `index_enabled` is false or both sanitized op lists are empty.
/// Declines (returns `Err` without mutating or enqueuing) when `index_path` is unsafe, an op has
/// non-string fields (`date`/`action`/`replacement`), or `INDEX.md` / ops exceed leaf capacity.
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
    if !can_update_standing_sections(c, &oq, &tl, today)? {
        return Err(write::Error::other(
            "INDEX.md standing-sections update declined (capacity or unsupported op)",
        ));
    }
    let oq_ops = to_edit_ops(&oq).map_err(write::Error::other)?;
    let tl_ops = to_edit_ops(&tl).map_err(write::Error::other)?;
    let index_path = corpus::index_path(c.layout);
    c.journal.mark_dirty(&index_path)?;
    let oq_json = serialize_index_ops(&oq);
    let tl_json = serialize_index_ops(&tl);
    let payload = write::py_json(&[
        ("open_questions", PyVal::Raw(&oq_json)),
        ("timeline", PyVal::Raw(&tl_json)),
        ("today", PyVal::Str(today)),
    ]);
    let id = c.journal.enqueue("index_update", &payload)?;
    let applied = writes::apply_entry(c, &id, || {
        c.store.guarded_write_fallible(&index_path, |current| {
            let mut idx = ix::parse_index(current)
                .map_err(|e| WriteFailure::Infra(write::Error::other(e.to_string())))?;
            let changed = ix::apply_index_edits(&mut idx, &oq_ops, &tl_ops, today)
                .map_err(|e| WriteFailure::Infra(write::Error::other(e.to_string())))?;
            let next = if changed {
                idx.render()
                    .map_err(|e| WriteFailure::Infra(write::Error::other(e.to_string())))?
            } else {
                current.unwrap_or("").to_string()
            };
            Ok((next, changed))
        })
    });
    // A quarantined row is set aside, not a failure of this update (sbstndalton/noevia#2377): as
    // before, the caller gets the id and the journal row carries the outcome.
    match applied {
        Ok(_) => {}
        Err(e) if e.is_quarantined() => {}
        Err(e) => return Err(e),
    }
    Ok(Some(id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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

    #[test]
    fn to_edit_ops_declines_non_string_date_and_action() {
        assert!(to_edit_ops(&[json!({"action": "add", "text": "ok", "date": 20261128})]).is_err());
        assert!(to_edit_ops(&[json!({"action": "add", "text": "ok", "date": null})]).is_err());
        assert!(to_edit_ops(&[json!({"action": 42, "text": "ok"})]).is_err());
        assert!(
            to_edit_ops(&[json!({"action": "add", "text": "ok", "date": "2026-11-28"})]).is_ok()
        );
    }
}
