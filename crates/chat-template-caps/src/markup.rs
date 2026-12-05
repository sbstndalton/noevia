//! Tool-call markup written as answer text (noevia-rs#948).
//!
//! A local engine turns a model's tool call into a structured `tool_calls` entry only when the request
//! offers `tools`: llama.cpp builds the call parser from the chat template for that request alone. A round
//! that offers none (the final-answer round, or the answer round after a gate prefetch) still sends the
//! conversation, and when that conversation holds a call the template renders it in the model's own call
//! markup, which invites the model to write one more. That call then arrives as plain content
//! (`<tool_call><function=web_fetch><parameter=url>…`) and would be shown and saved as the reply.
//!
//! Nothing here is keyed to a model or file name. A call is recognised two ways:
//! - by the template's own markers ([`tool_call_markers`]): the opening text the template writes where it
//!   renders an assistant's `tool_calls`, read lexically from the template text;
//! - by structure, for engines whose template is unknown: a delimiter tag (`<name>`, `<|name|>`,
//!   `[NAME]`) whose body opens a named call (`<tag=…>`, `<tag name=…>`, or a JSON object with `"name"`
//!   and `"arguments"`/`"parameters"`), or a bare `<tag=name>` call tag.
//!
//! Either way a call has its shape: a template marker counts only when a call follows it (a call tag, a JSON
//! object or list, or `name(`), so prose that names the marker ("the `<tool_call>` tag wraps…") is no call;
//! and a bare call tag counts only at the start of a line or when its `>` closes it on that line, so prose or
//! maths like `a<b=c` is none.
//!
//! Code is never a call: text inside a fenced block (```` ``` ```` or `~~~`) or an inline code span is
//! left alone, so an answer that shows the markup in code keeps it.
//!
//! [`Guard`] applies this to a streamed answer: text goes out as it comes, except a tail that could still
//! become a call (held until the next piece decides it); from the first call on, nothing more of that
//! answer goes out. The input is untrusted; nothing here panics, recurses or allocates per byte.

use crate::{tokens, Tok};

/// The longest delimiter tag or template marker recognised.
const MAX_DELIMITER: usize = 64;
/// How far into a JSON body the `"name"` and `"arguments"` keys are looked for.
const JSON_WINDOW: usize = 512;
/// How far after a bare call tag's `<` its closing `>` is looked for.
const BARE_TAG_WINDOW: usize = 128;

/// The opening markers of a tool call as `template` renders one (`<tool_call>`, `[TOOL_CALLS]`, …): the
/// leading delimiter of the first text the template writes inside a `{% for … in ….tool_calls %}` loop,
/// and of the text it writes just before that loop. Only delimiter-shaped text counts (`<…>` or `[…]`, no
/// spaces, at most 64 bytes), so a template that writes a bare JSON object gives none. Sorted, deduplicated.
pub fn tool_call_markers(template: &str) -> Vec<String> {
    if template.len() > crate::MAX_TEMPLATE_BYTES {
        return Vec::new();
    }
    let toks = tokens(template);
    let mut out: Vec<String> = Vec::new();
    // Tags are separated by `;` in the token list.
    let mut tag_start = 0;
    let mut prev_tag: Option<(usize, usize)> = None;
    let mut i = 0;
    while i < toks.len() {
        if matches!(toks.get(i), Some(Tok::Punct(';'))) {
            prev_tag = Some((tag_start, i));
            tag_start = i + 1;
            i += 1;
            continue;
        }
        if i == first_word(&toks, tag_start) && ident_is(toks.get(i), "for") {
            let end = tag_end(&toks, i);
            let over_calls = toks
                .get(i..end)
                .unwrap_or_default()
                .iter()
                .any(|t| matches!(t, Tok::Ident { name, .. } if name == "tool_calls"));
            if over_calls {
                // The text written just before the loop (`'[TOOL_CALLS] ['`).
                if let Some((s, e)) = prev_tag {
                    if let Some(m) = only_literal(&toks, s, e).and_then(leading_delimiter) {
                        out.push(m);
                    }
                }
                // The first non-blank text the loop writes.
                if let Some(m) = first_text_in_loop(&toks, end).and_then(leading_delimiter) {
                    out.push(m);
                }
            }
        }
        i += 1;
    }
    out.sort();
    out.dedup();
    out
}

/// The index of a tag's first token after its whitespace-control marks (`{%-`, `{%+`).
fn first_word(toks: &[Tok], tag_start: usize) -> usize {
    toks.iter()
        .skip(tag_start)
        .position(|t| !matches!(t, Tok::Punct('-' | '+')))
        .map_or(toks.len(), |p| tag_start + p)
}

fn ident_is(t: Option<&Tok>, want: &str) -> bool {
    matches!(t, Some(Tok::Ident { name, attr: false }) if name == want)
}

/// The index of the `;` that ends the tag starting at `from` (or the end).
fn tag_end(toks: &[Tok], from: usize) -> usize {
    toks.iter()
        .skip(from)
        .position(|t| matches!(t, Tok::Punct(';')))
        .map_or(toks.len(), |p| from + p)
}

/// The tag `s..e` when it is one string literal (an output tag `{{ '…' }}`, possibly with `-`).
fn only_literal(toks: &[Tok], s: usize, e: usize) -> Option<&str> {
    let mut lit = None;
    for t in toks.get(s..e)? {
        match t {
            Tok::Lit(l) if lit.is_none() => lit = Some(l.as_str()),
            Tok::Punct('-' | '+') => {}
            _ => return None,
        }
    }
    lit
}

/// The first non-blank literal after the `for` tag ending at `end`, before its `endfor`.
fn first_text_in_loop(toks: &[Tok], end: usize) -> Option<&str> {
    let mut depth = 0usize;
    let mut at_tag_start = true;
    for t in toks.get(end + 1..)? {
        match t {
            Tok::Punct(';') => {
                at_tag_start = true;
                continue;
            }
            Tok::Punct('-' | '+') if at_tag_start => continue,
            Tok::Ident { name, attr: false } if at_tag_start && name == "for" => depth += 1,
            Tok::Ident { name, attr: false } if at_tag_start && name == "endfor" => {
                if depth == 0 {
                    return None;
                }
                depth -= 1;
            }
            Tok::Lit(l) if !l.trim().is_empty() => return Some(l.as_str()),
            _ => {}
        }
        at_tag_start = false;
    }
    None
}

/// The delimiter `text` starts with (after leading whitespace), when it is one.
fn leading_delimiter(text: &str) -> Option<String> {
    let t = text.trim_start();
    match delimiter(t) {
        Shape::Whole(n) => t.get(..n).map(str::to_owned),
        _ => None,
    }
}

/// What a piece of text is, for the scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// A complete delimiter of this many bytes.
    Whole(usize),
    /// The text ends inside what may still become one.
    Open,
    /// Not one.
    No,
}

/// A delimiter tag at the start of `t`: `<name>`, `<|name|>` (any bar-like characters), or `[NAME]`.
fn delimiter(t: &str) -> Shape {
    let b = t.as_bytes();
    let (close, first) = match b.first() {
        Some(b'<') => (b'>', 1),
        Some(b'[') => (b']', 1),
        _ => return Shape::No,
    };
    let mut n = first;
    loop {
        let Some(&c) = b.get(n) else {
            return Shape::Open;
        };
        if c == close {
            // At least one character inside, and the first one not a closing slash.
            return if n > first && b.get(first) != Some(&b'/') {
                Shape::Whole(n + 1)
            } else {
                Shape::No
            };
        }
        let ok = if close == b']' {
            c.is_ascii_uppercase() || c == b'_'
        } else if n == first {
            c.is_ascii_alphabetic() || c == b'_' || c == b'|' || c >= 0x80
        } else {
            !(c.is_ascii_whitespace()
                || matches!(c, b'<' | b'=' | b'"' | b'\'' | b'/' | b'{' | b'}'))
        };
        if !ok || n >= MAX_DELIMITER {
            return Shape::No;
        }
        n += 1;
    }
}

/// `<tag=x…`, or with `named` also `<tag name=…`: a call tag naming its function. Bare (outside a delimiter)
/// only the first counts, so an HTML `<input name=…>` in prose is not a call.
fn call_tag(t: &str, named: bool) -> Shape {
    let b = t.as_bytes();
    if b.first() != Some(&b'<') {
        return Shape::No;
    }
    let mut n = 1;
    while let Some(&c) = b.get(n) {
        if !(c.is_ascii_alphanumeric() || c == b'_' || c == b'-' || c == b':') {
            break;
        }
        n += 1;
    }
    if n == 1 {
        return if b.len() == 1 { Shape::Open } else { Shape::No };
    }
    let rest = t.get(n..).unwrap_or_default();
    if rest.is_empty() {
        return Shape::Open;
    }
    if let Some(after) = rest.strip_prefix('=') {
        return match after.as_bytes().first() {
            None => Shape::Open,
            Some(c) if c.is_ascii_alphabetic() || *c == b'_' || *c == b'"' => Shape::Whole(0),
            _ => Shape::No,
        };
    }
    let spaced = rest.trim_start_matches([' ', '\t']);
    if !named || spaced.len() == rest.len() {
        return Shape::No;
    }
    if spaced.starts_with("name=") {
        Shape::Whole(0)
    } else if "name=".starts_with(spaced) {
        Shape::Open
    } else {
        Shape::No
    }
}

/// A JSON object at the start of `t` that names a call (`"name"`, then `"arguments"` or `"parameters"`).
fn json_call(t: &str) -> Shape {
    if !t.starts_with('{') {
        return Shape::No;
    }
    let window = t.get(..t.len().min(JSON_WINDOW)).unwrap_or(t);
    let named = window.find("\"name\"");
    let args = window
        .find("\"arguments\"")
        .or_else(|| window.find("\"parameters\""));
    match (named, args) {
        (Some(_), Some(_)) => Shape::Whole(0),
        _ if t.len() < JSON_WINDOW && !window.contains('}') => Shape::Open,
        _ => Shape::No,
    }
}

/// `name(`: a call written as a function call.
fn fn_call(t: &str) -> Shape {
    let b = t.as_bytes();
    if !b
        .first()
        .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
    {
        return Shape::No;
    }
    match b
        .iter()
        .find(|c| !(c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-')))
    {
        None => Shape::Open,
        Some(b'(') => Shape::Whole(0),
        Some(_) => Shape::No,
    }
}

/// What follows a template marker, when it is a call: a call tag, a JSON object (or a list of them), or `name(`.
fn after_marker(body: &str) -> Shape {
    let body = body.trim_start();
    if body.is_empty() {
        return Shape::Open;
    }
    let listed = match body.strip_prefix('[') {
        Some(rest) if rest.trim_start().is_empty() => Shape::Open,
        Some(rest) => json_call(rest.trim_start()),
        None => Shape::No,
    };
    call_tag(body, true)
        .max_with(json_call(body))
        .max_with(listed)
        .max_with(fn_call(body))
}

/// A bare call tag (`<tag=x…`) at `rest`, when it counts as one: at the start of a line, or closed by its `>`
/// on that line (so `a<b=c` in prose is none).
fn bare_call(rest: &str, line_start: bool) -> Shape {
    match call_tag(rest, false) {
        Shape::Whole(_) if line_start => Shape::Whole(0),
        Shape::Whole(_) => {
            for &c in rest.as_bytes().iter().skip(1).take(BARE_TAG_WINDOW) {
                match c {
                    b'>' => return Shape::Whole(0),
                    b'\n' | b'<' => return Shape::No,
                    _ => {}
                }
            }
            if rest.len() <= BARE_TAG_WINDOW {
                Shape::Open
            } else {
                Shape::No
            }
        }
        other => other,
    }
}

/// Whether the text at `rest` starts a call; `line_start`: only blanks precede it on its line. `end`: nothing
/// more will come, so an open shape is not one.
fn call_at(rest: &str, markers: &[String], end: bool, line_start: bool) -> Shape {
    let mut open = false;
    for m in markers {
        if let Some(body) = rest.strip_prefix(m.as_str()) {
            match after_marker(body) {
                Shape::Whole(_) => return Shape::Whole(0),
                Shape::Open => open = true,
                Shape::No => {}
            }
        } else if m.starts_with(rest) {
            open = true;
        }
    }
    match bare_call(rest, line_start) {
        Shape::Whole(_) => return Shape::Whole(0),
        Shape::Open => open = true,
        Shape::No => {}
    }
    match delimiter(rest) {
        Shape::Whole(n) => {
            let body = rest.get(n..).unwrap_or_default().trim_start();
            if body.is_empty() {
                open = true;
            } else {
                match call_tag(body, true).max_with(json_call(body)) {
                    Shape::Whole(_) => return Shape::Whole(0),
                    Shape::Open => open = true,
                    Shape::No => {}
                }
            }
        }
        Shape::Open => open = true,
        Shape::No => {}
    }
    if open && !end {
        Shape::Open
    } else {
        Shape::No
    }
}

impl Shape {
    /// The stronger of two answers: a call, else still open, else none.
    fn max_with(self, other: Shape) -> Shape {
        match (self, other) {
            (Shape::Whole(n), _) | (_, Shape::Whole(n)) => Shape::Whole(n),
            (Shape::Open, _) | (_, Shape::Open) => Shape::Open,
            _ => Shape::No,
        }
    }
}

/// Where a scan stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// A call starts here.
    Call(usize),
    /// Undecided from here on: hold the rest.
    Hold(usize),
    /// Everything up to the end is plain text.
    End,
}

/// The scan's position and its code state, kept between pieces of a stream.
#[derive(Debug, Clone, Default)]
struct Scanner {
    pos: usize,
    mid_line: bool,
    prev_newline: bool,
    /// Something other than blanks stands before `pos` on its line.
    line_text: bool,
    /// The open fence's character and length.
    fence: Option<(u8, usize)>,
    /// The open inline code span's backtick count.
    inline: Option<usize>,
}

impl Scanner {
    /// Scans `text` from where the last scan stopped (all of it was plain or held there).
    fn run(&mut self, text: &str, markers: &[String], end: bool) -> Stop {
        let b = text.as_bytes();
        while let Some(&c) = b.get(self.pos) {
            let i = self.pos;
            if !self.mid_line {
                // A fence line: up to three spaces, then three or more backticks or tildes.
                let mut j = i;
                while j < i + 3 && b.get(j) == Some(&b' ') {
                    j += 1;
                }
                if let Some(&f) = b.get(j).filter(|f| **f == b'`' || **f == b'~') {
                    let run = b.iter().skip(j).take_while(|x| **x == f).count();
                    if j + run == b.len() && !end {
                        return Stop::Hold(i);
                    }
                    if run >= 3 {
                        match self.fence {
                            None if self.inline.is_none() => self.fence = Some((f, run)),
                            Some((open, len)) if open == f && run >= len => self.fence = None,
                            _ => {}
                        }
                        let line_end = b
                            .iter()
                            .skip(j)
                            .position(|x| *x == b'\n')
                            .map_or(b.len(), |p| j + p);
                        self.pos = line_end;
                        self.mid_line = true;
                        self.line_text = true;
                        continue;
                    }
                }
                self.mid_line = true;
            }
            if c == b'\n' {
                if self.prev_newline {
                    // A blank line ends an unclosed inline span.
                    self.inline = None;
                }
                self.prev_newline = true;
                self.mid_line = false;
                self.line_text = false;
                self.pos += 1;
                continue;
            }
            self.prev_newline = false;
            if self.fence.is_some() {
                self.pos += 1;
                continue;
            }
            if c == b'`' {
                let run = b.iter().skip(i).take_while(|x| **x == b'`').count();
                if i + run == b.len() && !end {
                    return Stop::Hold(i);
                }
                match self.inline {
                    None => self.inline = Some(run),
                    Some(open) if open == run => self.inline = None,
                    _ => {}
                }
                self.pos += run;
                self.line_text = true;
                continue;
            }
            if self.inline.is_none() && (c == b'<' || c == b'[') {
                let rest = text.get(i..).unwrap_or_default();
                match call_at(rest, markers, end, !self.line_text) {
                    Shape::Whole(_) => return Stop::Call(i),
                    Shape::Open => return Stop::Hold(i),
                    Shape::No => {}
                }
            }
            if c != b' ' && c != b'\t' {
                self.line_text = true;
            }
            self.pos += 1;
        }
        Stop::End
    }
}

/// Whether `text`, read whole, holds a tool call outside code.
pub fn has_call(text: &str, markers: &[String]) -> bool {
    matches!(Scanner::default().run(text, markers, true), Stop::Call(_))
}

/// One streamed answer through the check (module docs).
#[derive(Debug, Clone, Default)]
pub struct Guard {
    markers: Vec<String>,
    text: String,
    shown: usize,
    cut: bool,
    scan: Scanner,
}

impl Guard {
    /// A guard that knows the template's `markers` (empty: by structure only).
    pub fn new(markers: Vec<String>) -> Guard {
        Guard {
            markers,
            ..Guard::default()
        }
    }

    /// The next piece of the answer; returns what of it may go out now.
    pub fn push(&mut self, piece: &str) -> String {
        if self.cut {
            return String::new();
        }
        self.text.push_str(piece);
        self.advance(false)
    }

    /// The answer ended: what was held and is not a call.
    pub fn finish(&mut self) -> String {
        if self.cut {
            return String::new();
        }
        self.advance(true)
    }

    fn advance(&mut self, end: bool) -> String {
        let upto = match self.scan.run(&self.text, &self.markers, end) {
            Stop::Call(at) => {
                self.cut = true;
                at
            }
            Stop::Hold(at) => at,
            Stop::End => self.text.len(),
        }
        .max(self.shown);
        let out = self
            .text
            .get(self.shown..upto)
            .unwrap_or_default()
            .to_owned();
        self.shown = upto;
        if self.cut {
            self.text.truncate(upto);
        }
        out
    }

    /// A call was found: the rest of the answer was not let out.
    pub fn cut(&self) -> bool {
        self.cut
    }

    /// Everything let out so far.
    pub fn shown(&self) -> &str {
        self.text.get(..self.shown).unwrap_or_default()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn through(markers: &[&str], pieces: &[&str]) -> (String, bool) {
        let mut g = Guard::new(markers.iter().map(|s| (*s).to_owned()).collect());
        let mut out = String::new();
        for p in pieces {
            out.push_str(&g.push(p));
        }
        out.push_str(&g.finish());
        assert_eq!(out, g.shown());
        (out, g.cut())
    }

    #[test]
    fn delimiters() {
        assert_eq!(delimiter("<tool_call>x"), Shape::Whole(11));
        assert_eq!(delimiter("<|act_start|>"), Shape::Whole(13));
        assert_eq!(delimiter("[TOOL_CALLS] ["), Shape::Whole(12));
        assert_eq!(delimiter("<tool_"), Shape::Open);
        assert_eq!(delimiter("</tool_call>"), Shape::No);
        assert_eq!(delimiter("<a href=\"x\">"), Shape::No);
        assert_eq!(delimiter("[link](x)"), Shape::No);
        assert_eq!(delimiter("<>"), Shape::No);
    }

    #[test]
    fn plain_text_streams_unchanged() {
        let pieces = [
            "Go 1.25",
            " is out. See [the notes](https://go.dev/doc).",
            " a < b",
            " and x[0].",
        ];
        let (out, cut) = through(&[], &pieces);
        assert_eq!(out, pieces.concat());
        assert!(!cut);
        let html = ["<div>\n<p>hi</p>\n</div>", " <br/>"];
        assert_eq!(through(&[], &html), (html.concat(), false));
    }

    #[test]
    fn a_call_split_across_pieces_is_cut() {
        let (out, cut) = through(
            &[],
            &["Checking.\n<", "tool_ca", "ll>\n<func", "tion=web_fetch>\n<parameter=url>\nhttps://x\n</parameter>\n</function>\n</tool_call>"],
        );
        assert_eq!(out, "Checking.\n");
        assert!(cut);
        let (out, cut) = through(
            &[],
            &["<tool_call>\n{\"name\": \"search\", \"arguments\": {\"q\": \"x\"}}\n</tool_call>"],
        );
        assert_eq!((out.as_str(), cut), ("", true));
        assert_eq!(
            through(&[], &["<function=web_fetch>"]),
            (String::new(), true)
        );
        assert!(
            !through(&[], &["<input name=\"q\">"]).1,
            "bare, only `<tag=` is a call"
        );
        assert_eq!(
            through(&[], &["<call>\n<invoke name=\"x\">"]),
            (String::new(), true)
        );
    }

    #[test]
    fn code_is_never_a_call() {
        let fenced =
            "Example:\n```xml\n<tool_call>\n<function=web_fetch>\n</tool_call>\n```\nDone.";
        let pieces: Vec<String> = fenced.chars().map(String::from).collect();
        let refs: Vec<&str> = pieces.iter().map(String::as_str).collect();
        assert_eq!(through(&["<tool_call>"], &refs), (fenced.to_owned(), false));
        let inline = "Write `<tool_call><function=x>` to call.";
        assert_eq!(
            through(&["<tool_call>"], &[inline]),
            (inline.to_owned(), false)
        );
        let tilde = "~~~\n<function=x>\n~~~\n";
        assert_eq!(through(&[], &[tilde]), (tilde.to_owned(), false));
    }

    #[test]
    fn an_unfinished_shape_is_let_out_at_the_end() {
        assert_eq!(through(&[], &["a <tool_"]), ("a <tool_".to_owned(), false));
        assert_eq!(through(&[], &["x ``"]), ("x ``".to_owned(), false));
    }

    #[test]
    fn template_markers_catch_what_structure_does_not() {
        // `<|act|>` followed by free text is no call by structure; the template says it opens one.
        assert!(!through(&[], &["<|act|>lookup(x)"]).1);
        assert_eq!(
            through(&["<|act|>"], &["ok <|a", "ct|>lookup(x)"]),
            ("ok ".to_owned(), true)
        );
    }

    #[test]
    fn markers_from_a_synthetic_template() {
        let t = "{%- for message in messages %}{%- if message.tool_calls %}\
                 {%- for tool_call in message.tool_calls %}\
                 {%- if tool_call.function is defined %}{%- set tool_call = tool_call.function %}{%- endif %}\
                 {{- '\\n<tool_call>\\n<function=' + tool_call.name + '>\\n' }}\
                 {%- for k, v in tool_call.arguments.items() %}{{- '<parameter=' + k + '>\\n' + v + '\\n</parameter>\\n' }}{%- endfor %}\
                 {{- '</function>\\n</tool_call>' }}{%- endfor %}{%- endif %}{%- endfor %}";
        assert_eq!(tool_call_markers(t), ["<tool_call>"]);
        let before = "{%- if message.tool_calls %}{{- '[CALLS] [' }}{%- for c in message.tool_calls %}{{- c | tojson }}{%- endfor %}{{- ']' }}{%- endif %}";
        assert_eq!(tool_call_markers(before), ["[CALLS]"]);
        // A bare JSON call gives no marker; a template with no calls gives none.
        let json = "{%- for c in message.tool_calls %}{{- '{\"name\": \"' + c.name + '\"}' }}{%- endfor %}";
        assert!(tool_call_markers(json).is_empty());
        assert!(tool_call_markers("{{ messages[0].content }}").is_empty());
        assert!(has_call(
            "x\n<tool_call>\n{\"name\": \"lookup\", \"arguments\": {}}",
            &tool_call_markers(t)
        ));
        assert!(!has_call("x\n```\n<tool_call>\n```", &tool_call_markers(t)));
    }

    /// noevia-rs#981 item 1: a marker named in prose is no call; a marker followed by a call still is.
    #[test]
    fn a_marker_in_prose_is_no_call() {
        let m = &["<tool_call>", "[TOOL_CALLS]"];
        for prose in [
            "The <tool_call> tag wraps each call the model makes.",
            "Wrap it in <tool_call> and close it.",
            "Models write [TOOL_CALLS] before their calls.",
        ] {
            let pieces: Vec<String> = prose.chars().map(String::from).collect();
            let refs: Vec<&str> = pieces.iter().map(String::as_str).collect();
            assert_eq!(through(m, &refs), (prose.to_owned(), false), "{prose}");
        }
        assert_eq!(
            through(
                m,
                &[
                    "Now:\n<tool_",
                    "call>\n{\"name\": \"search\", \"arguments\": {}}"
                ]
            ),
            ("Now:\n".to_owned(), true)
        );
        assert_eq!(
            through(
                m,
                &["ok [TOOL_CALLS] [", "{\"name\": \"s\", \"arguments\": {}}]"]
            ),
            ("ok ".to_owned(), true)
        );
        assert_eq!(
            through(m, &["ok <tool_call>lookup(", "x)"]),
            ("ok ".to_owned(), true)
        );
    }

    /// noevia-rs#981 item 2: a bare `<word=letter` in prose or maths is no call; one at a line's start, or closed by
    /// its `>`, still is.
    #[test]
    fn a_bare_tag_in_prose_is_no_call() {
        for prose in ["a<b=c", "if 0<x=y then", "so a<b=c,\nand d<e=f"] {
            let pieces: Vec<String> = prose.chars().map(String::from).collect();
            let refs: Vec<&str> = pieces.iter().map(String::as_str).collect();
            assert_eq!(through(&[], &refs), (prose.to_owned(), false), "{prose}");
            assert!(!has_call(prose, &[]), "{prose}");
        }
        assert_eq!(
            through(&[], &["Checking.\n  <func", "tion=web_fetch\n"]),
            ("Checking.\n  ".to_owned(), true)
        );
        assert_eq!(
            through(&[], &["Checking <function=web", "_fetch> now"]),
            ("Checking ".to_owned(), true)
        );
    }
}
