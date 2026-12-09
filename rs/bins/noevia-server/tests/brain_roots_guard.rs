//! Every graph the server opens goes through `chat_graph_writer::root::Brain`, so a memory scope's root is
//! chosen in one place (Brain v2). The raw `GraphReader` / `GraphWriter` stay `pub` (the crate's own
//! integration tests use them) but hidden; this test is what keeps the server from naming them at all, under
//! any spelling (an alias, a type alias, `<T>::open`, a line break before `::open`).

#![allow(clippy::unwrap_used, clippy::panic)]

use std::path::Path;

fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            if p.file_name().is_some_and(|n| n != "target") {
                walk(&p, out);
            }
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn the_server_never_names_the_raw_graph_types() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    walk(root, &mut files);
    assert!(files.len() > 10);
    let words = ["GraphReader", "GraphWriter"];
    for f in files {
        if f.file_name().is_some_and(|n| n == "brain_roots_guard.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&f).unwrap();
        for w in words {
            assert!(!text.contains(w), "{} names {w}", f.display());
        }
    }
}
