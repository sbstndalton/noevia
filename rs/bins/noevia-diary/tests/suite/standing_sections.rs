//! `answer_store::standing_sections_text` (noevia-rs#695) against recorded Python outcomes: every
//! case in `standing-sections-fixtures.json` (made by `generate_standing_sections_fixtures.py` from
//! the Python `CorpusStore.get_standing_sections_text`, with Python's own INDEX.md parser and
//! renderer, over synthetic managed tenants) is replayed over the same synthetic tenant through
//! `corpus::answer_layout` and the Rust function, for every recorded cap. A case must either match
//! Python's text exactly, or (only where the fixture says `expect_decline`) be declined at every
//! cap. Nothing is written: the tenant's files are compared before and after. Synthetic data only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use noevia_diary::answer_store;
use noevia_diary::corpus::{self, BaseCorpus};
use noevia_diary::managed;
use serde_json::Value;
use sha2::Digest;
use std::path::{Path, PathBuf};

const FIXTURES: &str = include_str!("../standing-sections-fixtures.json");

fn sha256(data: &[u8]) -> String {
    sha2::Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn base64_decode(text: &str) -> Vec<u8> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let mut acc = 0u32;
    let mut bits = 0;
    for c in text.bytes().filter(|c| *c != b'=') {
        acc = (acc << 6) | ALPHABET.iter().position(|a| *a == c).unwrap() as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

/// A file's bytes from its fixture form: a string, `{"repeat": [unit, count]}` or `{"b64": ..}`.
fn data_of(spec: &Value) -> Vec<u8> {
    if let Some(s) = spec.as_str() {
        return s.as_bytes().to_vec();
    }
    if let Some(r) = spec.get("repeat") {
        let unit = r[0].as_str().unwrap();
        return unit.repeat(r[1].as_u64().unwrap() as usize).into_bytes();
    }
    base64_decode(spec["b64"].as_str().unwrap())
}

fn build_tenant(root: &Path, uid: &str, case: &Value) -> PathBuf {
    let t = root.join("users").join(uid);
    std::fs::create_dir_all(&t).unwrap();
    let db = rusqlite::Connection::open(t.join("managed-diary.db")).unwrap();
    db.execute_batch(
        "CREATE TABLE files(path TEXT PRIMARY KEY, data BLOB NOT NULL, version TEXT NOT NULL, updated REAL NOT NULL);
         CREATE TABLE directories(path TEXT PRIMARY KEY);
         CREATE TABLE workspace_imports(fingerprint TEXT PRIMARY KEY, destination TEXT NOT NULL);
         CREATE TABLE workspace_index_outbox(path TEXT PRIMARY KEY);
         CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE backups(destination TEXT PRIMARY KEY, generation INTEGER NOT NULL DEFAULT -1,
             last_success REAL, retry_at REAL NOT NULL DEFAULT 0, failures INTEGER NOT NULL DEFAULT 0, error TEXT);",
    )
    .unwrap();
    for (k, v) in [
        ("tenant", uid.to_string()),
        ("active", "1".to_string()),
        ("generation", "1".to_string()),
        ("settings", case["settings"].to_string()),
    ] {
        db.execute("INSERT INTO meta VALUES (?,?)", rusqlite::params![k, v])
            .unwrap();
    }
    let tree = &case["tree"];
    for key in ["files", "raw"] {
        for pair in tree[key].as_array().unwrap() {
            let data = data_of(&pair[1]);
            db.execute(
                "INSERT OR REPLACE INTO files VALUES (?,?,?,1.0)",
                rusqlite::params![pair[0].as_str().unwrap(), data, sha256(&data)],
            )
            .unwrap();
        }
    }
    for dir in tree["dirs"].as_array().unwrap() {
        db.execute(
            "INSERT OR IGNORE INTO directories VALUES (?)",
            [dir.as_str().unwrap()],
        )
        .unwrap();
    }
    let idx = rusqlite::Connection::open(t.join("managed-index.db")).unwrap();
    idx.execute_batch(
        "CREATE TABLE dirty_documents (document TEXT PRIMARY KEY);
         CREATE TABLE journal (id TEXT PRIMARY KEY, created_at TEXT NOT NULL, kind TEXT NOT NULL, payload TEXT NOT NULL,
             applied INTEGER NOT NULL DEFAULT 0, applied_at TEXT, attempts INTEGER NOT NULL DEFAULT 0, last_error TEXT);",
    )
    .unwrap();
    std::fs::write(t.join("managed-diary.active"), uid).unwrap();
    t
}

fn files_of(tenant: &Path) -> Vec<(String, Vec<u8>)> {
    let db = rusqlite::Connection::open(tenant.join("managed-diary.db")).unwrap();
    let table = if db.prepare("SELECT 1 FROM files LIMIT 1").is_ok() {
        "files"
    } else {
        "files_gone"
    };
    let mut stmt = db
        .prepare(&format!("SELECT path, data FROM {table} ORDER BY path"))
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn same_as_python(rust: &str, python: &Value) -> bool {
    match python.as_str() {
        Some(text) => rust == text,
        None => {
            rust.chars().count() as u64 == python["chars"].as_u64().unwrap()
                && sha256(rust.as_bytes()) == python["sha256"].as_str().unwrap()
        }
    }
}

#[test]
fn standing_sections_match_python() {
    let doc: Value = serde_json::from_str(FIXTURES).unwrap();
    let uid = doc["tenant"].as_str().unwrap();
    let base = BaseCorpus {
        index_enabled: doc["base_index_enabled"].clone(),
        ..BaseCorpus::default()
    };
    let cases = doc["cases"].as_array().unwrap();
    assert!(cases.len() >= 20, "the fixture file lost its cases");
    let (mut matched, mut declined) = (0, 0);
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let tenant = build_tenant(dir.path(), uid, case);
        let (store, settings) = managed::ready(&tenant, uid)
            .unwrap()
            .unwrap_or_else(|| panic!("{name}: the synthetic tenant is not ready"));
        if case["broken"].as_bool().unwrap() {
            let db = rusqlite::Connection::open(tenant.join("managed-diary.db")).unwrap();
            db.execute_batch("ALTER TABLE files RENAME TO files_gone")
                .unwrap();
        }
        let before = files_of(&tenant);
        let (layout, enabled) = corpus::answer_layout(&base, &settings)
            .unwrap_or_else(|| panic!("{name}: layout declined"));
        let expect_decline = case["expect_decline"].as_bool().unwrap();
        for result in case["results"].as_array().unwrap() {
            let cap = result["max_chars"].as_i64().unwrap();
            let got = answer_store::standing_sections_text(&store, &layout, enabled, cap);
            match (expect_decline, got) {
                (false, Ok(text)) => {
                    assert!(
                        same_as_python(&text, &result["python"]),
                        "{name} cap {cap}: differs from Python\n rust: {text:?}\n python: {}",
                        result["python"]
                    );
                    matched += 1;
                }
                (true, Err(_)) => declined += 1,
                (false, Err(_)) => {
                    panic!("{name} cap {cap}: declined, Python's text is reproducible")
                }
                (true, Ok(_)) => panic!("{name} cap {cap}: answered where it must decline"),
            }
        }
        assert_eq!(files_of(&tenant), before, "{name}: the tenant changed");
    }
    assert!(
        matched > 100 && declined >= 10,
        "{matched} matched, {declined} declined"
    );
}

/// The read routes and the writes keep declining INDEX.md tenants; only the answer half serves them.
#[test]
fn only_the_answer_half_takes_index_tenants() {
    let doc: Value = serde_json::from_str(FIXTURES).unwrap();
    let base = BaseCorpus {
        index_enabled: Value::Bool(true),
        ..BaseCorpus::default()
    };
    for case in doc["cases"].as_array().unwrap() {
        let settings: managed::Settings = serde_json::from_value(case["settings"].clone()).unwrap();
        let answer = corpus::answer_layout(&base, &settings);
        let (_, enabled) = answer.as_ref().unwrap();
        assert_eq!(
            corpus::layout(&base, &settings).is_none(),
            *enabled,
            "{}",
            case["name"]
        );
    }
}
