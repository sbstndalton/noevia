//! M3: noevia-core's single-writer guard (server/rust-auth.cjs) and this crate must name the
//! same tables and settings keys, or a table would have two writers (or none) under
//! the paired release. CI sets NOEVIA_CORE_CHECKOUT to the exact counterpart in
//! contracts/http/store-guard-core.ref; the frozen behavior oracle core.ref is separate.
//! Runs when that checkout is supplied; skipped otherwise.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::BTreeSet;

#[test]
fn node_refuses_exactly_what_rust_owns() {
    let Ok(core) = std::env::var("NOEVIA_CORE_CHECKOUT") else {
        eprintln!("NOEVIA_CORE_CHECKOUT not set: skipped");
        return;
    };
    let module = std::path::Path::new(&core).join("server/rust-auth.cjs");
    let script = r#"
      const { OWNED_TABLES, OWNED_SETTING_KEYS, FRONT_SETTING_KEYS } = require(process.argv[1]);
      process.stdout.write(JSON.stringify([
        [...OWNED_TABLES],
        [...OWNED_SETTING_KEYS],
        Object.keys(FRONT_SETTING_KEYS),
      ]));
    "#;
    let out = std::process::Command::new("node")
        .arg("-e")
        .arg(script)
        .arg(&module)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("node runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let [node_tables, node_keys, front_keys]: [BTreeSet<String>; 3] =
        serde_json::from_slice(&out.stdout).expect("Node guard exports three lists of names");
    // Shared on purpose: audit_events (both append). diary_connectors is the front's alone since
    // sbstndalton/noevia#2206, but core refuses it through FRONT_TABLES (even inside exempt()), not
    // OWNED_TABLES, as it does storage_connections, chatgpt_oauth_tokens and tool_policies; the
    // front's grants on it are per statement kind (`Access::InsertDelete`). Every other owned table is
    // Node-refused through OWNED_TABLES.
    let rust_tables: BTreeSet<String> = server_store::OWNED_TABLES
        .iter()
        .filter(|(t, _)| *t != "audit_events" && *t != "diary_connectors")
        .map(|(t, _)| (*t).to_string())
        .collect();
    let rust_keys: BTreeSet<String> = server_store::OWNED_SETTING_KEYS
        .iter()
        .map(|k| (*k).to_string())
        .collect();
    assert_eq!(node_tables, rust_tables, "tables");
    assert_eq!(node_keys, rust_keys, "settings keys");
    // Node must still be able to write switched keys while the Rust switch is off.
    let flipped: Vec<&str> = server_store::SWITCHED_SETTING_KEYS
        .iter()
        .copied()
        .filter(|k| node_keys.contains(*k) || front_keys.contains(*k))
        .collect();
    assert!(
        flipped.is_empty(),
        "core refuses switched settings keys {flipped:?} while Node still owns the switch-off path"
    );
}

/// sbstndalton/noevia#3163: the switched keys are run through the pinned core guard itself, installed on a
/// real SQLite connection (node:sqlite, with its TEMP triggers), for every single-key write shape Node uses,
/// outside and inside exempt(). Every refusal path counts, OWNED_SETTING_KEYS, FRONT_SETTING_KEYS (its own
/// codes) and the triggers, so a later core that refuses a switched key through any of them fails here.
/// Controls prove the harness sees a refusal: an always-owned key and a front key are refused.
#[test]
fn the_pinned_guard_lets_node_write_every_switched_key() {
    let Ok(core) = std::env::var("NOEVIA_CORE_CHECKOUT") else {
        eprintln!("NOEVIA_CORE_CHECKOUT not set: skipped");
        return;
    };
    let module = std::path::Path::new(&core).join("server/rust-auth.cjs");
    let script = r#"
      const { DatabaseSync } = require('node:sqlite');
      const { createRustAuthGuard } = require(process.argv[1]);
      const keys = JSON.parse(process.argv[2]);
      const db = new DatabaseSync(':memory:');
      db.exec('CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT)');
      const guard = createRustAuthGuard();
      guard.install(db);
      const shapes = [
        ['insert', (k) => db.prepare('INSERT INTO settings(key, value) VALUES(?, ?)').run(k, '"QA"')],
        ['replace', (k) => db.prepare('INSERT OR REPLACE INTO settings(key, value) VALUES(?, ?)').run(k, '"QA2"')],
        ['literal', (k) => db.prepare(`REPLACE INTO settings(key, value) VALUES('${k}', ?)`).run('"QA3"')],
        ['exec', (k) => db.exec(`DELETE FROM settings WHERE key='${k}'`)],
        ['delete', (k) => db.prepare(`DELETE FROM settings WHERE key='${k}'`).run()],
      ];
      const attempt = (k) => {
        const refused = [];
        for (const exempt of [false, true]) for (const [how, write] of shapes) {
          try { exempt ? guard.exempt(() => write(k)) : write(k); }
          catch (e) { refused.push(`${exempt ? 'exempt ' : ''}${how}: ${e.code || e.message}`); }
        }
        return refused;
      };
      const out = { switched: {}, owned: attempt('setup_code_hash'), front: attempt('routing_modes_allowed') };
      for (const k of keys) out.switched[k] = attempt(k);
      process.stdout.write(JSON.stringify(out));
    "#;
    let keys = serde_json::to_string(server_store::SWITCHED_SETTING_KEYS).unwrap();
    let out = std::process::Command::new("node")
        .arg("--no-warnings")
        .arg("-e")
        .arg(script)
        .arg(&module)
        .arg(&keys)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("node runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let seen: serde_json::Value = serde_json::from_slice(&out.stdout).expect("one JSON report");
    // Controls: an always-owned key is refused outside exempt() only; a front key everywhere.
    let owned: Vec<&str> = seen["owned"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(owned.len(), 5, "the always-owned control: {owned:?}");
    assert!(owned.iter().all(|r| !r.starts_with("exempt ")), "{owned:?}");
    assert_eq!(
        seen["front"].as_array().unwrap().len(),
        10,
        "the front-key control: {}",
        seen["front"]
    );
    for key in server_store::SWITCHED_SETTING_KEYS {
        let refused = &seen["switched"][key];
        assert_eq!(
            refused,
            &serde_json::json!([]),
            "core refuses switched settings key {key} ({refused}) while Node still owns the switch-off path"
        );
    }
}

/// Every statement shape that writes an owned table must be recognised by Node's guard, not just
/// the plain `INSERT INTO t`: WITH ... writes, schema-qualified and quoted names, REPLACE/UPSERT.
#[test]
fn node_detects_every_write_shape_on_every_owned_table() {
    let Ok(core) = std::env::var("NOEVIA_CORE_CHECKOUT") else {
        eprintln!("NOEVIA_CORE_CHECKOUT not set: skipped");
        return;
    };
    let module = std::path::Path::new(&core).join("server/rust-auth.cjs");
    let script = r#"
      const { writeTargets } = require(process.argv[1]);
      const tables = JSON.parse(process.argv[2]);
      const shapes = [
        (t) => `INSERT INTO ${t}(a) VALUES(?)`,
        (t) => `INSERT OR REPLACE INTO ${t}(a) VALUES(?)`,
        (t) => `REPLACE INTO ${t}(a) VALUES(?)`,
        (t) => `UPSERT INTO ${t}(a) VALUES(?)`,
        (t) => `INSERT INTO ${t}(a) VALUES(?) ON CONFLICT(a) DO UPDATE SET a=1`,
        (t) => `UPDATE ${t} SET a=1`,
        (t) => `DELETE FROM ${t}`,
        (t) => `WITH x AS (SELECT 1) INSERT INTO ${t}(a) SELECT * FROM x`,
        (t) => `WITH x AS (SELECT 1) UPDATE ${t} SET a=1`,
        (t) => `WITH x AS (SELECT 1) DELETE FROM ${t}`,
        (t) => `INSERT INTO main.${t}(a) VALUES(?)`,
        (t) => `UPDATE "main"."${t}" SET a=1`,
        (t) => `DELETE FROM [${t}]`,
        (t) => `DELETE FROM \`${t}\``,
      ];
      const missed = [];
      for (const t of tables) for (const s of shapes) {
        const sql = s(t);
        if (!writeTargets(sql).some((x) => x.table === t)) missed.push(sql);
      }
      process.stdout.write(JSON.stringify(missed));
    "#;
    let tables: Vec<&str> = server_store::OWNED_TABLES
        .iter()
        .map(|(t, _)| *t)
        .filter(|t| *t != "audit_events" && *t != "diary_connectors")
        .collect();
    let out = std::process::Command::new("node")
        .arg("-e")
        .arg(script)
        .arg(&module)
        .arg(serde_json::to_string(&tables).unwrap())
        .stdin(std::process::Stdio::null())
        .output()
        .expect("node runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let missed = String::from_utf8(out.stdout).unwrap();
    assert_eq!(missed, "[]", "Node's guard misses these write shapes");
}

/// sbstndalton/noevia#2206: the front is the only writer of `diary_connectors`, so core's guard must
/// refuse every Node statement on it (FRONT_TABLES: refused inside exempt() too, no statement
/// allowed), and the front's grant on it is insert and delete, never an update.
#[test]
fn node_refuses_every_write_of_the_connector_table_the_front_writes() {
    let Ok(core) = std::env::var("NOEVIA_CORE_CHECKOUT") else {
        eprintln!("NOEVIA_CORE_CHECKOUT not set: skipped");
        return;
    };
    let module = std::path::Path::new(&core).join("server/rust-auth.cjs");
    let script = r#"
      const { FRONT_TABLES } = require(process.argv[1]);
      const t = FRONT_TABLES.diary_connectors;
      process.stdout.write(JSON.stringify(t ? { allowed: t.allowed, code: t.code } : null));
    "#;
    let out = std::process::Command::new("node")
        .arg("-e")
        .arg(script)
        .arg(&module)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("node runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        r#"{"allowed":null,"code":"RUST_DIARY_ROUTES_OWNED"}"#
    );
    let access = server_store::OWNED_TABLES
        .iter()
        .find(|(t, _)| *t == "diary_connectors")
        .map(|(_, a)| *a);
    assert_eq!(access, Some(server_store::Access::InsertDelete));
}
