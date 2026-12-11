//! Every graph is opened through `chat_graph_writer::root::Brain`, so a memory scope's root is chosen in one
//! place (Brain v2). The raw `GraphReader` / `GraphWriter` stay `pub` (the crate's own integration tests use
//! them) but hidden; `fs::Root` is already crate-private. This test keeps every other bin and crate from
//! naming them at all, under any spelling (an alias, a type alias, `<T>::open`, a line break before
//! `::open`): it scans every `.rs` file of `rs/bins` and `rs/crates` except the writer crate itself and this
//! file.

#![allow(clippy::unwrap_used, clippy::panic)]

use std::path::{Path, PathBuf};

fn walk(dir: &Path, skip: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            if p.file_name().is_some_and(|n| n == "target") || p == skip {
                continue;
            }
            walk(&p, skip, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn no_bin_or_crate_but_the_writer_names_the_raw_graph_types() {
    let rs = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let skip = rs.join("crates/chat-graph-writer");
    let this = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/brain_roots_guard.rs")
        .canonicalize()
        .unwrap();
    let mut files = Vec::new();
    for top in ["bins", "crates"] {
        walk(&rs.join(top), &skip, &mut files);
    }
    assert!(files.len() > 100, "scanned only {} files", files.len());
    let words = ["GraphReader", "GraphWriter", "fs::Root"];
    for f in files {
        if f.canonicalize().unwrap() == this {
            continue;
        }
        let text = std::fs::read_to_string(&f).unwrap();
        for w in words {
            assert!(!text.contains(w), "{} names {w}", f.display());
        }
    }
}
