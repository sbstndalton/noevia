//! What a message asks for where one keyword is not enough (noevia-rs#933).
//!
//! [`creative_request`]: the message asks for new writing (a story, a poem, a note...): a writing verb
//! followed within a few words by the kind of piece. "QA: write a 400-word story about a lighthouse
//! keeper (Diary)" is one; "what did I write in my diary?" is not (the verb follows "I" or "did"),
//! and neither is "summarise my diary" (no piece). Such a message names the Diary, a date or a journal
//! only as a topic or a tag, so neither the Diary rule nor a date may force a Diary read for it; a
//! caller keeps the Diary when the message also says it is the user's own ("my diary", "in my
//! journal": `Patterns::diary`).
//!
//! Words are ASCII letter and digit runs, lower-cased; anything else separates them, so "400-word" is
//! two words and a bracketed "(Diary)" is one. Linear in the message.

/// The verbs that ask for a new piece.
const VERBS: [&str; 10] = [
    "write", "compose", "draft", "create", "generate", "invent", "craft", "pen", "tell", "make",
];
/// The pieces they ask for, space-separated.
const PIECES: &str = "story stories tale tales fable novel novella chapter fiction \
    poem poems poetry haiku haikus limerick sonnet verse ballad song songs lyrics rap \
    script screenplay scene monologue dialogue joke jokes riddle essay essays article blog \
    speech note letter paragraph post blurb";
/// How many words after the verb the piece may come ("write me a short, funny story").
const WINDOW: usize = 6;

/// The message's words, as ASCII lower case.
fn words(message: &[u16]) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for &c in message {
        match u8::try_from(c) {
            Ok(b) if b.is_ascii_alphanumeric() => cur.push(char::from(b.to_ascii_lowercase())),
            _ => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The message asks for a new piece of writing (see the module docs).
pub fn creative_request(message: &[u16]) -> bool {
    let w = words(message);
    w.iter().enumerate().any(|(i, word)| {
        if !VERBS.contains(&word.as_str()) {
            return false;
        }
        // "what did I write", "I write", "did you write": a question about writing, not a request.
        let before = |k: usize| i.checked_sub(k).and_then(|j| w.get(j)).map(String::as_str);
        if matches!(before(1), Some("i" | "we" | "did")) || before(2) == Some("did") {
            return false;
        }
        // "tell" and "make" ask for a piece only as "tell (me|us) a story", "make (up) a poem": an article
        // right after them. "Tell me about the note on 2026-11-24" is a recall question.
        let mut from = i + 1;
        if matches!(word.as_str(), "tell" | "make") {
            if matches!(w.get(from).map(String::as_str), Some("me" | "us" | "up")) {
                from += 1;
            }
            if !matches!(
                w.get(from).map(String::as_str),
                Some("a" | "an" | "some" | "another")
            ) {
                return false;
            }
        }
        w.iter()
            .skip(from)
            .take(WINDOW)
            .any(|next| PIECES.split_ascii_whitespace().any(|p| p == next))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn creative(s: &str) -> bool {
        creative_request(&s.encode_utf16().collect::<Vec<_>>())
    }

    #[test]
    fn writing_requests_are_creative() {
        for m in [
            "QA pb43 r5: write a 400-word story about a lighthouse keeper (Diary)",
            "Write me a short, funny poem about my journal",
            "compose a haiku titled Diary",
            "Can you draft an essay on keeping a diary?",
            "tell me a story set on 3 March 2026",
            "make up a poem about my journal",
            "QA pb42 r5: write a 200-word note about Diary",
        ] {
            assert!(creative(m), "{m}");
        }
    }

    #[test]
    fn diary_questions_are_not_creative() {
        for m in [
            "What did I write in my diary most recently?",
            "what did I write about the story last week?",
            "Did you write a poem in my journal?",
            "I write a poem every day, what did I note yesterday?",
            "summarise my diary for November",
            "add to my diary that I watered the plant",
            "make sense of my journal entries",
            "Tell me about the note on 2026-11-24",
            "make the note from yesterday shorter",
            "",
        ] {
            assert!(!creative(m), "{m}");
        }
    }
}
