//! `GET` and `PUT /api/memory/settings`: the account's Brain memory switches (Brain v2 PR 4), kept in
//! `memory-settings.json` in the account's own folder. Nothing else reads or writes the file.
//!
//! The record maps onto `chat_graph_writer::scope::Settings` ([`gate_settings`]). Everything is off
//! until the owner turns the master switch on; a file that exists but cannot be read gives `None`,
//! and the gate treats that as a denial (never as "on").
//!
//! Per-project switches (`memoryOn`, `includeGlobal`, `learningLogs`) live in the same record under
//! `projectSettings.<projectId>`, so they are readable only by the account that owns the project and
//! need no change to the project record.
use crate::framing_preferences::{ensure_workspace, refusal};
use crate::{files, Account, Fault, Outcome, Reply, Request, BODY_LIMIT};
use chat_graph_writer::scope::Settings;
use js_json::JValue;
use serde_json::{Map, Value};
use server_auth::Identity;
use server_store::{json, RustAuth};
use std::path::Path;

pub const PATH: &str = "/api/memory/settings";
const FILE: &str = "memory-settings.json";
/// Default and largest `brainContextChars` (0 turns Brain context off).
pub const CONTEXT_DEFAULT: u64 = 12_000;
pub const CONTEXT_MAX: u64 = 200_000;
const MAX_PROJECTS: usize = 500;
const MAX_ID: usize = 128;
const INVALID: &str = "Invalid memory settings";
const CONTEXT_MESSAGE: &str = "brainContextChars must be a whole number from 0 to 200000.";

/// Switches that cannot be turned on yet: the Diary is sealed from Brain memory, and cloud/external models get no Brain
/// context while the provider and egress switches are held. A save of `true` is refused (400); a stored `true` (from an
/// older build or a hand edit) is never read as on: the record answers `false` and the gate sees `cloud_ok: false`.
const LOCKED: [&str; 2] = ["diary", "cloudOk"];

/// Account switches: name, default.
const FLAGS: [(&str, bool); 7] = [
    ("master", false),
    ("paused", false),
    ("chats", true),
    ("projects", true),
    ("agents", false),
    ("cloudOk", false),
    ("diary", false),
];
/// Per-project switches: name, default.
const PROJECT_FLAGS: [(&str, bool); 3] = [
    ("memoryOn", true),
    ("includeGlobal", true),
    ("learningLogs", false),
];

/// What the file holds: a complete record, absent (all defaults) or unreadable.
enum Stored {
    Record(Map<String, Value>),
    Absent,
    Unreadable,
}

fn load(dir: &Path) -> Stored {
    match std::fs::read(dir.join(FILE)) {
        Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
            Ok(Value::Object(map)) if well_typed(&map) => Stored::Record(map),
            _ => Stored::Unreadable,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Stored::Absent,
        Err(_) => Stored::Unreadable,
    }
}

/// A stored value of the wrong type is damage, not a default: the whole file is unreadable (a denial),
/// so a stray `"false"` can never read as an `on` default.
fn well_typed(map: &Map<String, Value>) -> bool {
    let flags_ok = |m: &Map<String, Value>, list: &[(&str, bool)]| {
        list.iter()
            .all(|(k, _)| m.get(*k).is_none_or(Value::is_boolean))
    };
    if !flags_ok(map, &FLAGS) {
        return false;
    }
    if !map
        .get("brainContextChars")
        .is_none_or(|v| v.as_u64().is_some_and(|n| n <= CONTEXT_MAX))
    {
        return false;
    }
    match map.get("projectSettings") {
        None => true,
        Some(Value::Object(all)) => all
            .values()
            .all(|p| p.as_object().is_some_and(|p| flags_ok(p, &PROJECT_FLAGS))),
        Some(_) => false,
    }
}

fn flag(map: &Map<String, Value>, key: &str, default: bool) -> bool {
    match map.get(key) {
        Some(Value::Bool(b)) => *b,
        _ => default,
    }
}

fn context_chars(map: &Map<String, Value>) -> u64 {
    match map.get("brainContextChars").and_then(Value::as_u64) {
        Some(n) if n <= CONTEXT_MAX => n,
        _ => CONTEXT_DEFAULT,
    }
}

fn project_record(map: &Map<String, Value>, id: &str) -> Map<String, Value> {
    let stored = map
        .get("projectSettings")
        .and_then(Value::as_object)
        .and_then(|all| all.get(id))
        .and_then(Value::as_object);
    let mut out = Map::new();
    for (key, default) in PROJECT_FLAGS {
        let value = stored.map_or(default, |p| flag(p, key, default));
        out.insert(key.into(), Value::Bool(value));
    }
    out
}

/// The record the routes answer: every switch with its stored or default value.
fn full_record(map: &Map<String, Value>) -> Value {
    let mut out = Map::new();
    for (key, default) in FLAGS {
        let on = flag(map, key, default) && !LOCKED.contains(&key);
        out.insert(key.into(), Value::Bool(on));
    }
    out.insert("brainContextChars".into(), context_chars(map).into());
    let mut projects = Map::new();
    if let Some(all) = map.get("projectSettings").and_then(Value::as_object) {
        for id in all.keys() {
            projects.insert(id.clone(), Value::Object(project_record(map, id)));
        }
    }
    out.insert("projectSettings".into(), Value::Object(projects));
    Value::Object(out)
}

/// The gate's view of the account for one working project (`None`: no project). A missing file is the
/// default (everything off); a file that cannot be read is `None`: the caller denies.
pub fn gate_settings(dir: &Path, project: Option<&str>) -> Option<Settings> {
    let map = match load(dir) {
        Stored::Absent => return Some(Settings::OFF),
        Stored::Unreadable => return None,
        Stored::Record(map) => map,
    };
    let (project_on, include_global) = match project {
        Some(id) => {
            let p = project_record(&map, id);
            (flag(&p, "memoryOn", true), flag(&p, "includeGlobal", true))
        }
        None => (true, true),
    };
    Some(Settings {
        master: flag(&map, "master", false),
        paused: flag(&map, "paused", false),
        chats: flag(&map, "chats", true),
        projects: flag(&map, "projects", true),
        agents: flag(&map, "agents", false),
        // Inert for now: see LOCKED. Never read from the file.
        cloud_ok: false,
        project_on,
        include_global,
    })
}

/// The Brain context budget for the account (characters; 0 is off). Unreadable or absent: the default.
pub fn brain_context_chars(dir: &Path) -> u64 {
    match load(dir) {
        Stored::Record(map) => context_chars(&map),
        _ => CONTEXT_DEFAULT,
    }
}

fn bad(message: &str) -> Fault {
    Fault::Status(400, message.into())
}

fn valid_project_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

/// Validates the body and merges it over what is stored. Only the keys the body names change.
fn merge(base: Map<String, Value>, body: &Value) -> Result<Map<String, Value>, Fault> {
    let Value::Object(given) = body else {
        return Err(bad(INVALID));
    };
    let mut out = base;
    let mut changed = false;
    for (key, _) in FLAGS {
        if let Some(value) = given.get(key) {
            if !value.is_boolean() {
                return Err(bad(&format!("{key} must be true or false")));
            }
            if LOCKED.contains(&key) && value.as_bool() == Some(true) {
                return Err(bad(&format!("{key} cannot be turned on yet")));
            }
            out.insert(key.into(), value.clone());
            changed = true;
        }
    }
    if let Some(value) = given.get("brainContextChars") {
        match value.as_u64() {
            Some(n) if n <= CONTEXT_MAX => {
                out.insert("brainContextChars".into(), n.into());
            }
            _ => return Err(bad(CONTEXT_MESSAGE)),
        }
        changed = true;
    }
    if let Some(value) = given.get("projectSettings") {
        let Value::Object(patches) = value else {
            return Err(bad("projectSettings must be an object"));
        };
        let mut all = out
            .get("projectSettings")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for (id, patch) in patches {
            if !valid_project_id(id) {
                return Err(bad("projectSettings has an invalid project id"));
            }
            if patch.is_null() {
                // `null` forgets the project's overrides (back to the defaults).
                all.remove(id);
                continue;
            }
            let Value::Object(patch) = patch else {
                return Err(bad("each project's settings must be an object or null"));
            };
            let mut record = project_record(&out, id);
            for (key, value) in patch {
                if !PROJECT_FLAGS.iter().any(|(k, _)| k == key) {
                    return Err(bad(&format!("unknown project setting {key}")));
                }
                if !value.is_boolean() {
                    return Err(bad(&format!("{key} must be true or false")));
                }
                record.insert(key.clone(), value.clone());
            }
            all.insert(id.clone(), Value::Object(record));
        }
        if all.len() > MAX_PROJECTS {
            return Err(bad("projectSettings has too many projects"));
        }
        out.insert("projectSettings".into(), Value::Object(all));
        changed = true;
    }
    if !changed {
        return Err(bad(INVALID));
    }
    Ok(out)
}

fn to_reply(record: &Value, status: u16) -> Result<Outcome, Fault> {
    let text = serde_json::to_string(record).map_err(|_| Fault::Internal)?;
    let value: JValue = js_json::parse(&text).map_err(|_| Fault::Internal)?;
    Ok(Reply::json(status, &value).into())
}

fn read_reply(dir: &Path) -> Result<Outcome, Fault> {
    match load(dir) {
        Stored::Record(map) => to_reply(&full_record(&map), 200),
        Stored::Absent => to_reply(&full_record(&Map::new()), 200),
        // An unreadable file answers the defaults, flagged, so the page can offer to save over it.
        Stored::Unreadable => {
            let mut record = full_record(&Map::new());
            if let Value::Object(m) = &mut record {
                m.insert("unreadable".into(), Value::Bool(true));
            }
            to_reply(&record, 200)
        }
    }
}

fn update(dir: &Path, body: &Value, switch: RustAuth) -> Result<Outcome, Fault> {
    // Over an unreadable file the save starts from the defaults (the repair path).
    let base = match load(dir) {
        Stored::Record(map) => map,
        _ => Map::new(),
    };
    let merged = merge(base, body)?;
    let text =
        serde_json::to_string(&Value::Object(merged.clone())).map_err(|_| Fault::Internal)?;
    json::write_owned_text(dir, FILE, &text, switch).map_err(|_| Fault::Internal)?;
    to_reply(&full_record(&merged), 200)
}

fn request_body(req: &Request) -> Result<Value, Fault> {
    if req.body.over || req.body.bytes.len() > BODY_LIMIT {
        return Err(Fault::Status(413, "Request exceeds size limit".into()));
    }
    serde_json::from_slice(&req.body.bytes).map_err(|_| bad("invalid JSON"))
}

pub(crate) fn handle(
    acct: &Account,
    req: &Request,
    authn: &Identity,
    current_time: &dyn Fn() -> i64,
) -> Result<Option<Outcome>, Fault> {
    if req.path != PATH {
        return Ok(None);
    }
    if !matches!(req.method.as_str(), "GET" | "PUT") {
        let mut reply = Reply::error(405, "method not allowed");
        reply.headers.push(("Allow".into(), "GET, PUT".into()));
        return Ok(Some(reply.into()));
    }
    let dir = files::user_dir(acct, &authn.user.id)?;
    let body = if req.method == "PUT" {
        Some(request_body(req)?)
    } else {
        None
    };
    // The same IMMEDIATE writer fence as the other per-account files.
    let result = acct.writer.write(|tx| {
        let reader = tx.reader();
        let current = match acct
            .auth
            .gate_in(&reader, &req.creds, &req.path, current_time())?
        {
            Ok(current) if current.user.id == authn.user.id => current,
            Ok(_) => return Ok(Ok(refusal(server_auth::identity::Refusal::Unauthorized))),
            Err(why) => return Ok(Ok(refusal(why))),
        };
        if let Err(error) = ensure_workspace(acct, &current, &dir) {
            return Ok(Err(error));
        }
        if let Err(why) = acct
            .auth
            .gate_in(&reader, &req.creds, &req.path, current_time())?
        {
            return Ok(Ok(refusal(why)));
        }
        Ok(match body.as_ref() {
            Some(body) => update(&dir, body, acct.switch),
            None => read_reply(&dir),
        })
    })?;
    result.map(Some)
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
mod tests {
    use super::*;
    use serde_json::json;

    fn put(dir: &Path, body: Value) -> Result<Map<String, Value>, Fault> {
        let base = match load(dir) {
            Stored::Record(m) => m,
            _ => Map::new(),
        };
        let merged = merge(base, &body)?;
        std::fs::write(dir.join(FILE), serde_json::to_string(&merged).unwrap()).unwrap();
        Ok(merged)
    }

    #[test]
    fn missing_file_is_the_default_off_and_unreadable_is_a_denial() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(gate_settings(dir.path(), None), Some(Settings::OFF));
        assert_eq!(brain_context_chars(dir.path()), CONTEXT_DEFAULT);
        std::fs::write(dir.path().join(FILE), "{not json").unwrap();
        assert_eq!(gate_settings(dir.path(), Some("p1")), None);
        std::fs::write(dir.path().join(FILE), "[1]").unwrap();
        assert_eq!(gate_settings(dir.path(), None), None);
    }

    #[test]
    fn a_save_changes_only_the_keys_it_names_and_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        put(
            dir.path(),
            json!({"master": true, "brainContextChars": 5000}),
        )
        .unwrap();
        put(dir.path(), json!({"agents": true})).unwrap();
        let s = gate_settings(dir.path(), None).unwrap();
        assert!(s.master && s.agents && s.chats && !s.cloud_ok && !s.paused);
        assert_eq!(brain_context_chars(dir.path()), 5000);
        let Stored::Record(map) = load(dir.path()) else {
            panic!("record")
        };
        let record = full_record(&map);
        assert_eq!(record["master"], json!(true));
        assert_eq!(record["diary"], json!(false));
        assert_eq!(record["brainContextChars"], json!(5000));
    }

    #[test]
    fn include_global_off_reaches_the_gate_for_that_project_only() {
        let dir = tempfile::tempdir().unwrap();
        put(
            dir.path(),
            json!({"master": true, "projectSettings": {"p1": {"includeGlobal": false}}}),
        )
        .unwrap();
        assert!(
            !gate_settings(dir.path(), Some("p1"))
                .unwrap()
                .include_global
        );
        assert!(
            gate_settings(dir.path(), Some("p2"))
                .unwrap()
                .include_global
        );
        assert!(gate_settings(dir.path(), None).unwrap().include_global);
        let p1 = full_record(&match load(dir.path()) {
            Stored::Record(m) => m,
            _ => panic!(),
        });
        assert_eq!(p1["projectSettings"]["p1"]["memoryOn"], json!(true));
        assert_eq!(p1["projectSettings"]["p1"]["learningLogs"], json!(false));
    }

    #[test]
    fn bad_values_are_refused_and_change_nothing() {
        let dir = tempfile::tempdir().unwrap();
        for body in [
            json!({}),
            json!([]),
            json!({"master": "yes"}),
            json!({"brainContextChars": 200_001}),
            json!({"brainContextChars": -1}),
            json!({"brainContextChars": 1.5}),
            json!({"brainContextChars": "12"}),
            json!({"projectSettings": []}),
            json!({"projectSettings": {"": {}}}),
            json!({"projectSettings": {"a/b": {"memoryOn": true}}}),
            json!({"projectSettings": {"p": {"nope": true}}}),
            json!({"projectSettings": {"p": {"memoryOn": 1}}}),
        ] {
            assert!(put(dir.path(), body.clone()).is_err(), "{body}");
        }
        assert!(!dir.path().join(FILE).exists());
        // 0 is allowed (Brain context off) and so is the maximum.
        put(dir.path(), json!({"brainContextChars": 0})).unwrap();
        assert_eq!(brain_context_chars(dir.path()), 0);
        put(dir.path(), json!({"brainContextChars": 200_000})).unwrap();
        assert_eq!(brain_context_chars(dir.path()), 200_000);
    }

    #[test]
    fn a_wrongly_typed_stored_value_makes_the_file_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        for text in [
            r#"{"master":true,"projectSettings":{"p1":{"includeGlobal":"false"}}}"#,
            r#"{"master":"true"}"#,
            r#"{"master":true,"brainContextChars":-3}"#,
            r#"{"master":true,"projectSettings":[]}"#,
            r#"{"master":true,"projectSettings":{"p1":3}}"#,
        ] {
            std::fs::write(dir.path().join(FILE), text).unwrap();
            assert_eq!(gate_settings(dir.path(), Some("p1")), None, "{text}");
        }
    }

    #[test]
    fn diary_and_cloud_cannot_be_turned_on_and_a_stored_true_is_inert() {
        let dir = tempfile::tempdir().unwrap();
        assert!(put(dir.path(), json!({"diary": true})).is_err());
        assert!(put(dir.path(), json!({"cloudOk": true})).is_err());
        assert!(put(dir.path(), json!({"master": true, "cloudOk": true})).is_err());
        assert!(
            !dir.path().join(FILE).exists(),
            "a refused save writes nothing"
        );
        // Turning them off is fine.
        put(
            dir.path(),
            json!({"master": true, "diary": false, "cloudOk": false}),
        )
        .unwrap();
        // A stored true (hand edit / older build) is never read as on.
        std::fs::write(
            dir.path().join(FILE),
            r#"{"master":true,"cloudOk":true,"diary":true}"#,
        )
        .unwrap();
        let s = gate_settings(dir.path(), None).unwrap();
        assert!(s.master && !s.cloud_ok);
        let Stored::Record(map) = load(dir.path()) else {
            panic!("record")
        };
        let record = full_record(&map);
        assert_eq!(record["cloudOk"], json!(false));
        assert_eq!(record["diary"], json!(false));
    }

    #[test]
    fn null_forgets_a_projects_overrides() {
        let dir = tempfile::tempdir().unwrap();
        put(
            dir.path(),
            json!({"projectSettings": {"p1": {"memoryOn": false}}}),
        )
        .unwrap();
        assert!(!gate_settings(dir.path(), Some("p1")).unwrap().project_on);
        put(dir.path(), json!({"projectSettings": {"p1": null}})).unwrap();
        assert!(gate_settings(dir.path(), Some("p1")).unwrap().project_on);
    }

    #[test]
    fn one_accounts_file_is_not_the_others() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        put(a.path(), json!({"master": true})).unwrap();
        assert!(gate_settings(a.path(), None).unwrap().master);
        assert_eq!(gate_settings(b.path(), None), Some(Settings::OFF));
    }
}
