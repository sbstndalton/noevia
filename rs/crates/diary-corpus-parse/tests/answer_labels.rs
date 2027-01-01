//! Who answered (`**Assistant:**`, `**Claude:**`, `**Novie:**`): the cases Python's tests/test_answer_labels.py reads too.
use diary_corpus_parse::{parse_chunks, parse_diary};
use serde_json::{json, Value};

#[test]
fn a_day_is_read_with_who_answered() -> Result<(), Box<dyn std::error::Error>> {
    let cases: Value = serde_json::from_str(include_str!("answer-labels.json"))?;
    let read = cases.get("read").and_then(Value::as_array).ok_or("read")?;
    assert_eq!(read.len(), 5);
    for case in read {
        let text = case.get("text").and_then(Value::as_str).ok_or("text")?;
        let exchanges: Vec<Value> = parse_diary(text)
            .iter()
            .flat_map(|d| &d.subsections)
            .flat_map(|s| &s.exchanges)
            .map(|e| json!([e.me, e.claude, e.xid, e.by]))
            .collect();
        assert_eq!(Some(&json!(exchanges)), case.get("exchanges"), "{case}");
        // What the Python side gets: the field only with her entries.
        let told = serde_json::to_string(&parse_diary(text))?;
        assert_eq!(told.contains("\"by\""), told.contains("\"by\":\"Novie\""));
        let hers = exchanges.iter().any(|e| e.get(3) == Some(&json!("Novie")));
        assert_eq!(told.contains("\"by\""), hers, "{case}");
        let chunks: Vec<String> = parse_chunks(Some(text))
            .into_iter()
            .map(|c| c.text)
            .collect();
        assert_eq!(Some(&json!(chunks)), case.get("chunks"), "{case}");
    }
    Ok(())
}
