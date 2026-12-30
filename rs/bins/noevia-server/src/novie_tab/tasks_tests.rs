//! How her question is read, and what stands around his words. The rest is in tests/suite_2/novie_tab_tasks.rs.
#![allow(clippy::unwrap_used)]

use super::*;

const T: &str = "e2b1c3d4-2222-4a5b-8c6d-7e8f9a0b1c04";

fn asks(text: &str) -> Option<(String, Vec<String>)> {
    read(text, false).question
}

#[test]
fn a_question_is_only_the_exact_last_block() {
    let good = "Two ways.\n\nTASK-QUESTION: Which one?\n- The short one\n- The long one\n";
    let said = read(good, false);
    assert_eq!(said.text, "Two ways.");
    assert_eq!(
        said.question,
        Some((
            "Which one?".into(),
            vec!["The short one".into(), "The long one".into()]
        ))
    );
    assert_eq!(
        asks("TASK-QUESTION: Which color?"),
        Some(("Which color?".into(), vec![]))
    );
    let closed = "```\ncode\n```\nTASK-QUESTION: Which?";
    assert!(asks(closed).is_some(), "code that is over is no reason");
    for bad in [
        "TASK-QUESTION:",
        "TASK-QUESTION:   \n- a",
        "TASK-QUESTION: Which?\n- a\n- b\n- c\n- d",
        "TASK-QUESTION: Which?\n- a\n- a",
        "TASK-QUESTION: Which?\n- a\nand more words",
        "TASK-QUESTION: Which?\n\n- a",
        "TASK-QUESTION: Which?\n* a",
        "TASK-QUESTION: One?\nTASK-QUESTION: Two?",
        "The page says TASK-QUESTION: One?\nTASK-QUESTION: Two?",
        "I would write TASK-QUESTION: Which?",
        "task-question: Which?",
        "> TASK-QUESTION: Which?\n> - a",
        "    TASK-QUESTION: Which?",
        "```\nTASK-QUESTION: Which?\n- a\n```",
        "The file says:\n```\nTASK-QUESTION: Which?\n- a",
        "~~~ text\n```\nTASK-QUESTION: Which?",
        "TASK-QUESTION: Wh\u{202e}ich?",
        "TASK-QUESTION: Which?\n- a\u{200b}",
        "- a\n- b",
    ] {
        assert_eq!(asks(bad), None, "{bad}");
        assert_eq!(read(bad, false).text, bad.trim());
    }
    assert_eq!(asks(&format!("TASK-QUESTION: {}", "x".repeat(301))), None);
    let long = format!("TASK-QUESTION: Which?\n- {}", "x".repeat(81));
    assert_eq!(asks(&long), None);
    // Only its start came: what ends there isn't her end.
    assert_eq!(read(good, true).question, None);
}

#[test]
fn his_words_come_out_as_they_went_in_and_so_does_what_was_sent_along() {
    for words in ["Plan the weekend", "a\n\nb", "]\n x"] {
        let sent = framed(T, words);
        let (head, his, foot) = unframed(&sent).unwrap();
        assert_eq!(his, words);
        assert_eq!(format!("{head}{his}{foot}"), sent);
    }
    // Another wording than today's comes apart, too.
    let old = "[Noevia task 1]\nPlan\n\n[Noevia: Something else.]";
    assert_eq!(unframed(old).unwrap().1, "Plan");
    assert_eq!(unframed("Plan the weekend"), None);
}

/// What goes along is the task's number and how to ask. Nothing about him, his app or his house.
#[test]
fn the_frame_holds_only_the_note() {
    let sent = framed(T, "");
    let rest = sent.replace(T, "");
    assert_eq!(rest, format!("{HEAD}]\n{FOOT}"));
    let door_takes = |k: &str| {
        (16..=64).contains(&k.len())
            && k.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    let (one, two) = (own_key(), own_key());
    assert!(door_takes(&one) && one.len() == 43 && one != two);
}
