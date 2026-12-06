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
//! [`follow_up`] and [`weak_query`] (noevia-rs#995): a message that only points back at the conversation
//! ("search it up", "figure it out"), and a derived search query with too few words that name a topic.
//! On a turn whose Web chip is ON the search rule then requires the search tool instead of prefetching
//! the thin query, so the model writes the query from the whole conversation.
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

/// noevia-rs#995: words that name no topic for a web search: pronouns, articles, particles,
/// prepositions, auxiliaries, filler, contraction tails and the follow-up verbs themselves.
const NO_TOPIC: &str = "a an the it its this that these those them they their there here he she him her \
    his hers i me my mine you your yours yourself we us our ours one ones some any something anything \
    stuff thing things up down out on off in into onto of for to at by with about from over again more \
    too also and or but then so now just already please pls thanks thank ok okay yes no yeah hey hi \
    quickly really actually maybe can could would will should shall may might must do does did done \
    doing is are was were be been being am have has had get got go going make let lets s t re ll ve d m \
    what whats who whos which how why when where search searched searching look looking lookup check \
    checking find finding figure research google web online internet own yourself";
/// The verbs of an anaphoric follow-up ("search it up", "check that", "figure it out").
const FOLLOW_VERBS: [&str; 8] = [
    "search", "look", "lookup", "check", "find", "figure", "research", "google",
];
/// Fewer content words than this in the derived query, and the gate lets the model write the query.
pub const MIN_QUERY_WORDS: usize = 3;
/// A follow-up longer than this many words is not a bare follow-up.
const MAX_FOLLOW_WORDS: usize = 10;

/// Words for the #995 checks: runs of ASCII letters and digits and of non-ASCII units (so a word in
/// another script stays one word), ASCII lower-cased.
fn topic_words(text: &[u16]) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for &c in text {
        let word_unit = c >= 0x80 || u8::try_from(c).is_ok_and(|b| b.is_ascii_alphanumeric());
        if word_unit {
            cur.push(char::from_u32(u32::from(c)).map_or('\u{fffd}', |ch| ch.to_ascii_lowercase()));
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn no_topic(word: &str) -> bool {
    NO_TOPIC.split_ascii_whitespace().any(|w| w == word)
}

/// How many words of `text` name a topic (see [`NO_TOPIC`]).
pub fn content_words(text: &[u16]) -> usize {
    topic_words(text).iter().filter(|w| !no_topic(w)).count()
}

/// The derived search query is too thin to search for (noevia-rs#995: "search it up" left "up"):
/// fewer than [`MIN_QUERY_WORDS`] content words, or only pronouns, particles and filler.
pub fn weak_query(query: &[u16]) -> bool {
    content_words(query) < MIN_QUERY_WORDS
}

/// The message is an anaphoric follow-up that points back at the conversation ("search it up",
/// "look it up", "check that", "find out", "do your own research", "figure it out", "and that?"):
/// a few words, none naming a topic, with a follow-up verb or an "and" plus a pronoun.
pub fn follow_up(message: &[u16]) -> bool {
    let w = topic_words(message);
    if w.is_empty() || w.len() > MAX_FOLLOW_WORDS || !w.iter().all(|x| no_topic(x)) {
        return false;
    }
    let has = |set: &[&str]| w.iter().any(|x| set.contains(&x.as_str()));
    has(&FOLLOW_VERBS) || (has(&["and"]) && has(&["it", "that", "this", "those", "them"]))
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

    fn u(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn anaphoric_follow_ups_995() {
        for m in [
            "search it up",
            "Search it up!",
            "look it up",
            "can you look that up please",
            "check that",
            "find out",
            "do your own research",
            "figure it out",
            "and that?",
            "google it",
        ] {
            assert!(follow_up(&u(m)), "{m}");
        }
        for m in [
            "search for the newest llama.cpp release",
            "check the weather in Paris",
            "thanks",
            "can you do that",
            "hi",
            "",
            "look it up look it up look it up look it up look it up",
        ] {
            assert!(!follow_up(&u(m)), "{m}");
        }
    }

    #[test]
    fn thin_queries_995() {
        for q in ["up", "it", "that", "this", "more", "it up", "", "the news"] {
            assert!(weak_query(&u(q)), "{q}");
        }
        for q in [
            "who released Qwen4 35B",
            "the latest news on Rust",
            "flights from Boston to Denver",
        ] {
            assert!(!weak_query(&u(q)), "{q}");
        }
    }
}
