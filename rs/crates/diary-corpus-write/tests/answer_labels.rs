//! An edit keeps who answered, and a typed label stays the person's: the cases Python's tests/test_answer_labels.py reads too.
use diary_corpus_write::{escape_entry_text, replace_exchange_text};
use serde_json::Value;

const CASES: &str = include_str!("../../diary-corpus-parse/tests/answer-labels.json");

#[test]
fn an_edit_keeps_who_answered() -> Result<(), Box<dyn std::error::Error>> {
    let cases: Value = serde_json::from_str(CASES)?;
    let edits = cases.get("edit").and_then(Value::as_array).ok_or("edit")?;
    assert_eq!(edits.len(), 6);
    for case in edits {
        let field = |name: &str| case.get(name).and_then(Value::as_str).ok_or("field");
        let got = replace_exchange_text(
            field("text")?,
            field("xid")?,
            field("me")?,
            field("claude")?,
        );
        assert_eq!(got.as_deref(), Some(field("result")?), "{case}");
    }
    let escapes = cases
        .get("escape")
        .and_then(Value::as_array)
        .ok_or("escape")?;
    assert_eq!(escapes.len(), 4);
    for pair in escapes {
        let at = |i: usize| pair.get(i).and_then(Value::as_str).ok_or("pair");
        assert_eq!(escape_entry_text(at(0)?), at(1)?);
    }
    Ok(())
}
