use diary_corpus_write as corpus;
use serde_json::Value;
use std::{error::Error, fs, path::Path};

/// An exchange whose beginning is missing is never bounded by the one above it. The Python half
/// reads the same table (services/diary/tests/test_corpus_write_native.py).
#[test]
fn an_exchange_without_its_beginning_is_not_found() -> Result<(), Box<dyn Error>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/entry-without-beginning.json");
    let data: Value = serde_json::from_slice(&fs::read(path)?)?;
    let cases = data
        .get("cases")
        .and_then(Value::as_array)
        .ok_or("missing cases")?;
    assert!(cases.len() >= 45, "the table is unexpectedly short");
    for case in cases {
        let field = |name: &str| {
            case.get(name)
                .and_then(Value::as_str)
                .ok_or("missing field")
        };
        let (name, xid, text) = (field("name")?, field("xid")?, field("text")?);
        let found = case.get("found").and_then(Value::as_bool).ok_or("found")?;
        assert_eq!(
            corpus::exchange_text(Some(text), xid).is_some(),
            found,
            "{name}"
        );
        assert_eq!(
            corpus::exchange_hash(Some(text), xid).is_some(),
            found,
            "{name}"
        );
        let edited = corpus::replace_exchange_text(text, xid, "NEW WORDS", "NEW NOTE");
        assert_eq!(edited.is_some(), found, "{name}");
        if let (Some(edited), "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa") = (edited, xid) {
            let above = "the words of the entry above";
            assert_eq!(edited.contains(above), text.contains(above), "{name}");
            assert!(!edited.contains("its own words"), "{name}");
        }
    }
    Ok(())
}

/// `MARKER_RE` as Python reads it: the closing dashes belong to the comment, not to the id.
#[test]
fn a_mark_without_spaces_is_a_mark() {
    for (text, left) in [
        ("a<!--xid:a-b-->b", "ab"),
        ("a<!--xid:a--->b", "ab"),
        ("a<!--xid:--->b", "ab"),
        ("a<!-- xid:a-b-->b", "ab"),
        ("a<!--xid:a-- >b", "a<!--xid:a-- >b"),
        ("a<!--xid:-->b", "a<!--xid:-->b"),
        ("a<!--xid:zz-->b", "a<!--xid:zz-->b"),
    ] {
        assert_eq!(corpus::strip_markers(text), left, "{text}");
    }
}
