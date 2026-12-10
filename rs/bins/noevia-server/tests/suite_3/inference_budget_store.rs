//! p24-4: `inference_budget::read_row` / `DbRows` over a real `cowork.db` (core's schema from the
//! server-store fixture): the settings row by storage class, as core's settingsStore sees it, and
//! the reader's figure from it. QA data only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use model_writes::budget::Stored;
use noevia_server::inference_budget::{DbRows, Reader, Rows};
use server_store::rusqlite::Connection;
use std::path::PathBuf;

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir() -> Dir {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!(
        "qa-inference-budget-store-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&d).unwrap();
    Dir(d)
}

fn seed(d: &Dir) -> Connection {
    let db = Connection::open(d.0.join("cowork.db")).unwrap();
    db.execute_batch(include_str!(
        "../../../../crates/server-store/tests/fixtures/node-schema.sql"
    ))
    .unwrap();
    db
}

fn set(db: &Connection, sql_value: &str) {
    db.execute(
        "DELETE FROM settings WHERE key='inference:memory-budget'",
        [],
    )
    .unwrap();
    db.execute_batch(&format!(
        "INSERT INTO settings(key,value) VALUES('inference:memory-budget',{sql_value})"
    ))
    .unwrap();
}

#[test]
fn the_row_is_read_by_storage_class() {
    let d = dir();
    let db = seed(&d);
    let rows = DbRows::new(Some(d.0.clone()));
    assert_eq!(rows.read(), Stored::Missing);
    set(&db, r#"'{"budgetGib":24}'"#);
    assert_eq!(rows.read(), Stored::Text(br#"{"budgetGib":24}"#.to_vec()));
    set(&db, "''");
    assert_eq!(rows.read(), Stored::Text(Vec::new()));
    // A BLOB keeps its class under the column's TEXT affinity.
    set(&db, "X'7b22627564676574476962223a33307d'");
    assert_eq!(rows.read(), Stored::Blob(br#"{"budgetGib":30}"#.to_vec()));
    // An integer is stored as TEXT under that affinity: core reads the string '24'.
    set(&db, "24");
    assert_eq!(rows.read(), Stored::Text(b"24".to_vec()));
}

#[test]
fn no_database_is_a_read_that_threw() {
    assert_eq!(DbRows::new(None).read(), Stored::Failed);
    let d = dir();
    assert_eq!(
        DbRows::new(Some(d.0.join("qa-not-there"))).read(),
        Stored::Failed
    );
}

#[test]
fn the_reader_gives_cores_figure_from_the_database() {
    let d = dir();
    let db = seed(&d);
    set(&db, r#"'{"budgetGib":24.5}'"#);
    let meminfo = d.0.join("meminfo");
    std::fs::write(&meminfo, "MemTotal:       67108864 kB\n").unwrap();
    let reader = Reader::new(Box::new(DbRows::new(Some(d.0.clone()))), &|k: &str| {
        (k == "INFERENCE_MEMORY_BUDGET_GIB").then(|| "12".to_owned())
    })
    .with_meminfo(&meminfo);
    let f = reader.get().unwrap();
    assert_eq!(
        js_json::wtf16::stringify(&f.to_json()).unwrap(),
        r#"{"budgetGib":24.5,"source":"admin","defaultGib":12,"minGib":2,"maxGib":1000000,"hostRamGib":64,"limited":false}"#
    );
    // A save by the front is seen on the next read (core reads the row on every use).
    set(&db, r#"'{"budgetGib":8}'"#);
    assert_eq!(reader.get().unwrap().budget_gib, 8.0);
}
