//! `WriteTx::set_inference_budget_if`: the Automatic row is rewritten only while it is still exactly
//! the text that was read, so an administrator's save in between is never overwritten.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use server_store::rusqlite::Connection;
use server_store::{RustAuth, RustInferenceBudget, Writer};

const AUTO: &str = r#"{"mode":"auto","budgetGib":60}"#;
const REFRESHED: &str = r#"{"mode":"auto","budgetGib":71.8}"#;
const ADMIN: &str = r#"{"budgetGib":50}"#;

fn row(db: &Connection) -> Option<String> {
    db.query_row(
        "SELECT value FROM settings WHERE key='inference:memory-budget'",
        [],
        |r| r.get(0),
    )
    .ok()
}

#[test]
fn the_rewrite_is_conditional_on_the_row_that_was_read() {
    let dir = tempfile::tempdir().unwrap();
    let db = Connection::open(dir.path().join("cowork.db")).unwrap();
    db.execute_batch(include_str!("fixtures/node-schema.sql"))
        .unwrap();
    let writer = Writer::open(dir.path(), RustAuth::owned()).unwrap();
    let cas = |was: &str, value: &str| {
        writer
            .write(|tx| tx.set_inference_budget_if(RustInferenceBudget::owned(), was, value))
            .unwrap()
    };
    // No row: nothing to refresh, and nothing is inserted.
    assert_eq!(cas(AUTO, REFRESHED), 0);
    assert_eq!(row(&db), None);
    // The row is what was read: it is rewritten.
    db.execute(
        "INSERT INTO settings(key,value) VALUES('inference:memory-budget', ?1)",
        [AUTO],
    )
    .unwrap();
    assert_eq!(cas(AUTO, REFRESHED), 1);
    assert_eq!(row(&db).as_deref(), Some(REFRESHED));
    // An administrator saved a number since the row was read: the stale rewrite writes nothing.
    db.execute(
        "UPDATE settings SET value=?1 WHERE key='inference:memory-budget'",
        [ADMIN],
    )
    .unwrap();
    assert_eq!(cas(REFRESHED, r#"{"mode":"auto","budgetGib":75}"#), 0);
    assert_eq!(row(&db).as_deref(), Some(ADMIN));
}
