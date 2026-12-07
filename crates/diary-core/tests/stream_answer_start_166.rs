//! noevia-services#166: the streamed deltas are the saved answer's own text (no leading whitespace), and the
//! leading-reasoning scan kept between deltas gives the same deltas as scanning the whole reply.
use diary_core::llm::{strip_reasoning, Event, StreamState};
use serde_json::json;

fn deltas(pieces: &[String]) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut state = StreamState::new("synthetic-model", None, true);
    let mut events = Vec::new();
    for piece in pieces {
        let data = json!({"choices": [{"delta": {"content": piece}}]});
        state.line(&format!("data: {data}"), &mut events)?;
    }
    Ok(events
        .into_iter()
        .filter_map(|e| match e {
            Event::Delta(text) => Some(text),
            _ => None,
        })
        .collect())
}

/// The whole-reply scan at every delta, the 128 characters held back for the log marker.
fn expected(pieces: &[String]) -> Vec<String> {
    let (mut content, mut sent, mut out) = (String::new(), 0, Vec::new());
    for piece in pieces {
        content.push_str(piece);
        let shown: Vec<char> = strip_reasoning(&content, false)
            .trim_start()
            .chars()
            .collect();
        let end = sent.max(shown.len().saturating_sub(128));
        if end > sent {
            out.push(shown.iter().skip(sent).take(end - sent).collect());
            sent = end;
        }
    }
    out
}

#[test]
fn deltas_never_start_with_whitespace_the_saved_answer_lacks(
) -> Result<(), Box<dyn std::error::Error>> {
    let body = "north quay ".repeat(60);
    for lead in ["\n\n", "  ", "<think>hm</think>\n "] {
        let joined = deltas(&[lead.to_owned(), body.clone()])?.concat();
        assert!(
            !joined.is_empty() && body.starts_with(&joined),
            "{lead:?}: {joined:?}"
        );
    }
    Ok(())
}

#[test]
fn any_chunking_gives_the_whole_reply_scan() -> Result<(), Box<dyn std::error::Error>> {
    const PARTS: [&str; 16] = [
        "<think>",
        "</think>",
        "<thinking>",
        "</thinking>",
        "<THINK>",
        "</Think>",
        " ",
        "\n",
        "<",
        ">",
        "<thin",
        "king",
        "word",
        "a>b",
        "</",
        "é.",
    ];
    let mut seed = 166_u64;
    let mut next = |n: u64| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((seed >> 33) % n) as usize
    };
    for _ in 0..600 {
        let mut reply = String::new();
        for _ in 0..=next(14) {
            reply.push_str(PARTS.get(next(16)).copied().unwrap_or_default());
        }
        reply.push_str(&"x".repeat([0, 140, 300].get(next(3)).copied().unwrap_or(0)));
        let chars: Vec<char> = reply.chars().collect();
        let mut pieces = Vec::new();
        let mut at = 0;
        while at < chars.len() {
            let step = 1 + next(6);
            pieces.push(chars.iter().skip(at).take(step).collect::<String>());
            at += step;
        }
        assert_eq!(deltas(&pieces)?, expected(&pieces), "{reply:?}");
    }
    Ok(())
}
