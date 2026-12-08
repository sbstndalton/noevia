//! noevia#2978: an import is skipped only on exactly the same text; other content of that day is
//! reported. The same cases as Python `test_compare_day_looks_only_at_that_day`.
#![allow(clippy::unwrap_used)]

use chrono::NaiveDate;
use diary_corpus_write::{compare_day, render_exchange, DayMatch};

fn found(exact: Option<&str>, differs: bool, others: &[&str]) -> DayMatch {
    DayMatch {
        exact: exact.map(str::to_owned),
        differs,
        others: others.iter().map(|x| (*x).to_owned()).collect(),
    }
}

#[test]
fn compare_day_looks_only_at_that_day() {
    let day = |d| NaiveDate::from_ymd_opt(2026, 8, d).unwrap();
    let text = format!(
        "## Saturday, August 15, 2026\n\n### 12:00 — Imported: a.md\n\n{}\n## Sunday, August 16, 2026\n\n### 12:00\n\n{}",
        render_exchange("alpha", "", "aaaaaaaa"),
        render_exchange("beta", "", "bbbbbbbb"),
    );
    let at = |d, me, claude| compare_day(&text, day(d), me, claude, false);
    assert_eq!(at(15, "alpha", ""), found(Some("aaaaaaaa"), false, &[]));
    assert_eq!(at(15, "beta", ""), found(None, true, &["aaaaaaaa"]));
    assert_eq!(at(15, "alpha", "a reply"), found(None, true, &["aaaaaaaa"]));
    assert_eq!(at(17, "alpha", ""), found(None, false, &[]));
    let loose = |whole| compare_day("loose text\n", day(15), "alpha", "", whole);
    assert_eq!(loose(false), found(None, false, &[]));
    assert_eq!(loose(true), found(None, true, &[]));
}
