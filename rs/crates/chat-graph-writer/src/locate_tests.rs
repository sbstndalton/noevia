#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
//! Finding a page when reading its head fails: only "not permitted" means "not ours"; a
//! conflict or any other I/O error fails the write instead of creating a second page.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use crate::fs::READ_HEAD_FAULT;
use crate::{Chat, ChatMessage, GraphError, GraphWriter};

fn chat(id: &str, title: &str) -> Chat {
    Chat {
        id: id.into(),
        title: title.into(),
        previous_title: None,
        project: None,
        topics: Vec::new(),
        created_ms: 1_794_968_700_000,
        updated_ms: 1_794_968_700_000,
        messages: vec![ChatMessage {
            id: "m1".into(),
            role: "user".into(),
            text: "hello".into(),
        }],
    }
}

fn pages(root: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(root.join("pages"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

fn fault(rel: &str, e: Option<GraphError>) {
    READ_HEAD_FAULT.with(|f| *f.borrow_mut() = e.map(|e| (rel.to_string(), e)));
}

#[test]
fn a_conflict_while_locating_fails_the_write_and_never_adds_a_second_page() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    let c = chat("c1", "Soil notes");
    w.write_chat(&c).unwrap();
    assert_eq!(pages(tmp.path()), vec!["Soil notes.md".to_string()]);

    // An editor's atomic save replaces the page while its head is read.
    fault("pages/Soil notes.md", Some(GraphError::Conflict));
    assert_eq!(w.write_chat(&c).map(|_| ()), Err(GraphError::Conflict));
    assert_eq!(
        w.chat_page_name("c1", "Soil notes"),
        Err(GraphError::Conflict)
    );
    fault("pages/Soil notes.md", None);

    // Nothing was written; the next attempt finds the same page.
    assert_eq!(pages(tmp.path()), vec!["Soil notes.md".to_string()]);
    assert_eq!(w.chat_page_name("c1", "Soil notes").unwrap(), "Soil notes");
    w.write_chat(&c).unwrap();
    assert_eq!(pages(tmp.path()), vec!["Soil notes.md".to_string()]);
}

#[test]
fn other_io_errors_while_locating_are_returned_and_never_add_a_second_page() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    let c = chat("c1", "Soil notes");
    w.write_chat(&c).unwrap();
    // A temporary EMFILE reads as `Uncategorized`/`Other`; both must be returned.
    for kind in [
        ErrorKind::Other,
        ErrorKind::Interrupted,
        ErrorKind::OutOfMemory,
    ] {
        fault("pages/Soil notes.md", Some(GraphError::Io(kind)));
        assert_eq!(w.write_chat(&c).map(|_| ()), Err(GraphError::Io(kind)));
        fault("pages/Soil notes.md", None);
        assert_eq!(
            pages(tmp.path()),
            vec!["Soil notes.md".to_string()],
            "{kind:?}"
        );
    }
    w.write_chat(&c).unwrap();
    assert_eq!(pages(tmp.path()), vec!["Soil notes.md".to_string()]);
}

#[test]
fn a_permission_denied_page_is_not_ours_and_the_write_goes_on() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    fs::create_dir_all(tmp.path().join("pages")).unwrap();
    fs::write(tmp.path().join("pages/Locked.md"), "- theirs\n").unwrap();
    fault(
        "pages/Locked.md",
        Some(GraphError::Io(ErrorKind::PermissionDenied)),
    );
    let out = w.write_chat(&chat("c1", "Locked")).unwrap();
    fault("pages/Locked.md", None);
    assert!(out.page_name.starts_with("Locked ("), "{}", out.page_name);
    assert_eq!(
        fs::read_to_string(tmp.path().join("pages/Locked.md")).unwrap(),
        "- theirs\n"
    );
}
