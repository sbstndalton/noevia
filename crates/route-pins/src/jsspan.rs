//! Just enough of a JavaScript lexer to find statement spans in core's CommonJS files (council p17, pool item 8):
//! which characters are code (not inside a string, template text, comment or regular-expression literal), the
//! bracket depth at the start of each line, the top-level statements as line ranges, and the closing brace that
//! matches an opening one.
//!
//! It is a tokenizer, not a parser: `'…'`, `"…"`, template literals with nested `${…}`, `//` and `/* */` comments,
//! and regular-expression literals (a `/` where an operand is expected: after an operator or opening bracket, at the
//! start, or after `return`/`typeof`/…; `[…]` classes may hold a `/`) are skipped; `(`, `[`, `{` and their closers
//! count depth. An unterminated string, comment or template, or a closer without its opener, makes the text
//! [`Lexed::broken`]: callers then refuse to edit it (a manual plan, never a guessed span).
//!
//! No I/O, no production caller (inert): [`crate::train_fn`] uses it on trees read by `route-pins-train`.

/// Per byte of the text: code or not, and per line the bracket depth before its first byte.
#[derive(Debug, Clone)]
pub struct Lexed {
    /// `true` for bytes that are code (outside strings, template text, comments and regex literals).
    code: Vec<bool>,
    /// Bracket depth (`(`, `[`, `{`, and `${` inside templates; template text counts one) at the start of each line.
    pub line_depth: Vec<usize>,
    /// Byte offset of the start of each line.
    pub line_start: Vec<usize>,
    /// Bracket depth at the end of each line.
    pub line_end_depth: Vec<usize>,
    /// Set when the text does not lex cleanly (unterminated literal or comment, unbalanced closer).
    pub broken: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Frame {
    /// An ordinary bracket: `(`, `[` or `{`.
    Bracket(u8),
    /// `${` inside a template literal: its `}` resumes the template text.
    TemplateExpr,
}

const BEFORE_REGEX_WORDS: &[&str] = &[
    "return",
    "typeof",
    "instanceof",
    "in",
    "of",
    "new",
    "delete",
    "void",
    "throw",
    "case",
    "do",
    "else",
    "yield",
    "await",
];

fn closer(open: u8) -> u8 {
    match open {
        b'(' => b')',
        b'[' => b']',
        _ => b'}',
    }
}

/// Whether a `/` at this point starts a regular-expression literal, from the last significant code byte before it
/// (and the word ending there).
fn regex_allowed(bytes: &[u8], code: &[bool], at: usize) -> bool {
    let mut i = at;
    while i > 0 {
        i -= 1;
        let (Some(&b), Some(&c)) = (bytes.get(i), code.get(i)) else {
            return true;
        };
        if !c || b.is_ascii_whitespace() {
            continue;
        }
        if b.is_ascii_alphanumeric() || b == b'_' || b == b'$' {
            let end = i + 1;
            let mut start = i;
            while start > 0
                && bytes
                    .get(start - 1)
                    .is_some_and(|x| x.is_ascii_alphanumeric() || *x == b'_' || *x == b'$')
            {
                start -= 1;
            }
            let word = bytes.get(start..end).unwrap_or_default();
            return BEFORE_REGEX_WORDS.iter().any(|w| w.as_bytes() == word);
        }
        return !matches!(b, b')' | b']' | b'}' | b'"' | b'\'' | b'`');
    }
    true
}

/// Lexes `text` (see the module doc).
pub fn lex(text: &str) -> Lexed {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut code = vec![true; n];
    let mut stack: Vec<Frame> = Vec::new();
    let mut line_start = vec![0usize];
    let mut line_depth = vec![0usize];
    let mut line_end_depth = Vec::new();
    let mut broken: Option<String> = None;
    let mut i = 0usize;
    // Inside template text (not code) when `in_template` is set; the stack holds the `${` frames.
    let mut in_template = false;
    let mark = |code: &mut Vec<bool>, from: usize, to: usize| {
        for c in code.iter_mut().take(to.min(n)).skip(from) {
            *c = false;
        }
    };
    let mut newline =
        |at: usize, depth: usize, line_start: &mut Vec<usize>, line_depth: &mut Vec<usize>| {
            line_end_depth.push(depth);
            line_start.push(at + 1);
            line_depth.push(depth);
        };
    while i < n && broken.is_none() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if in_template {
            // Template text up to the closing backtick or `${`.
            match b {
                b'\\' => {
                    if bytes.get(i + 1) == Some(&b'\n') {
                        newline(i + 1, stack.len() + 1, &mut line_start, &mut line_depth);
                    }
                    mark(&mut code, i, i + 2);
                    i += 2;
                }
                b'`' => {
                    mark(&mut code, i, i + 1);
                    in_template = false;
                    i += 1;
                }
                b'$' if bytes.get(i + 1) == Some(&b'{') => {
                    mark(&mut code, i, i + 2);
                    stack.push(Frame::TemplateExpr);
                    in_template = false;
                    i += 2;
                }
                b'\n' => {
                    mark(&mut code, i, i + 1);
                    newline(i, stack.len() + 1, &mut line_start, &mut line_depth);
                    i += 1;
                }
                _ => {
                    mark(&mut code, i, i + 1);
                    i += 1;
                }
            }
            continue;
        }
        match b {
            b'\n' => {
                newline(i, stack.len(), &mut line_start, &mut line_depth);
                i += 1;
            }
            b'\'' | b'"' => {
                let start = i;
                i += 1;
                loop {
                    match bytes.get(i) {
                        None | Some(b'\n') => {
                            broken = Some(format!("unterminated string at byte {start}"));
                            break;
                        }
                        Some(b'\\') if bytes.get(i + 1) == Some(&b'\n') => {
                            broken =
                                Some(format!("line continuation in the string at byte {start}"));
                            break;
                        }
                        Some(b'\\') => i += 2,
                        Some(q) if *q == b => {
                            i += 1;
                            break;
                        }
                        Some(_) => i += 1,
                    }
                }
                mark(&mut code, start, i);
            }
            b'`' => {
                mark(&mut code, i, i + 1);
                in_template = true;
                i += 1;
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                let start = i;
                while i < n && bytes.get(i) != Some(&b'\n') {
                    i += 1;
                }
                mark(&mut code, start, i);
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let start = i;
                i += 2;
                loop {
                    match bytes.get(i) {
                        None => {
                            broken = Some(format!("unterminated comment at byte {start}"));
                            break;
                        }
                        Some(b'*') if bytes.get(i + 1) == Some(&b'/') => {
                            i += 2;
                            break;
                        }
                        Some(b'\n') => {
                            newline(i, stack.len(), &mut line_start, &mut line_depth);
                            i += 1;
                        }
                        Some(_) => i += 1,
                    }
                }
                mark(&mut code, start, i);
            }
            b'/' if regex_allowed(bytes, &code, i) => {
                let start = i;
                i += 1;
                let mut class = false;
                loop {
                    match bytes.get(i) {
                        None | Some(b'\n') => {
                            broken =
                                Some(format!("unterminated regular expression at byte {start}"));
                            break;
                        }
                        Some(b'\\') => i += 2,
                        Some(b'[') => {
                            class = true;
                            i += 1;
                        }
                        Some(b']') => {
                            class = false;
                            i += 1;
                        }
                        Some(b'/') if !class => {
                            i += 1;
                            break;
                        }
                        Some(_) => i += 1,
                    }
                }
                while bytes.get(i).is_some_and(|f| f.is_ascii_alphabetic()) {
                    i += 1;
                }
                mark(&mut code, start, i);
            }
            b'(' | b'[' | b'{' => {
                stack.push(Frame::Bracket(b));
                i += 1;
            }
            b')' | b']' | b'}' => {
                match stack.pop() {
                    Some(Frame::Bracket(open)) if closer(open) == b => {}
                    Some(Frame::TemplateExpr) if b == b'}' => {
                        mark(&mut code, i, i + 1);
                        in_template = true;
                    }
                    _ => broken = Some(format!("unbalanced `{}` at byte {i}", b as char)),
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    if broken.is_none() && in_template {
        broken = Some("unterminated template literal".to_string());
    }
    if broken.is_none() && !stack.is_empty() {
        broken = Some(format!("{} bracket(s) left open at the end", stack.len()));
    }
    line_end_depth.push(stack.len());
    // A text ending in a newline has no further line: drop the empty last line.
    if text.ends_with('\n') && line_start.len() > 1 {
        line_start.pop();
        line_depth.pop();
        line_end_depth.pop();
    }
    Lexed {
        code,
        line_depth,
        line_start,
        line_end_depth,
        broken,
    }
}

impl Lexed {
    /// Whether byte `at` is code.
    pub fn is_code(&self, at: usize) -> bool {
        self.code.get(at).copied().unwrap_or(false)
    }

    /// Number of lines.
    pub fn lines(&self) -> usize {
        self.line_start.len()
    }

    /// The 0-based line holding byte `at`.
    pub fn line_of(&self, at: usize) -> usize {
        match self.line_start.binary_search(&at) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        }
    }

    /// The byte of the bracket closing the code bracket at `open` (`(`, `[` or `{`), if the text has one.
    pub fn matching(&self, text: &str, open: usize) -> Option<usize> {
        let bytes = text.as_bytes();
        let first = *bytes.get(open)?;
        if !matches!(first, b'(' | b'[' | b'{') || !self.is_code(open) {
            return None;
        }
        let mut depth = 0usize;
        for (i, b) in bytes.iter().enumerate().skip(open) {
            if !self.is_code(i) {
                continue;
            }
            match b {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Whether `word` occurs as a whole identifier in code on 0-based line `line` (not in a string or comment, not
    /// part of a longer name, not a property after `.`).
    pub fn code_word_on_line(&self, text: &str, line: usize, word: &str) -> bool {
        let start = self.line_start.get(line).copied().unwrap_or(text.len());
        let end = self.line_start.get(line + 1).copied().unwrap_or(text.len());
        word_positions(text, start, end, word, false)
            .into_iter()
            .any(|p| self.is_code(p))
    }

    /// The top-level statements as 0-based inclusive line ranges: a statement starts on a line at depth 0 whose first
    /// non-blank byte is code, and ends on the first line after which the depth is 0 again.
    pub fn statements(&self, text: &str) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut l = 0usize;
        while l < self.lines() {
            let depth = self.line_depth.get(l).copied().unwrap_or(0);
            if depth != 0 || !self.starts_with_code(text, l) {
                l += 1;
                continue;
            }
            let mut end = l;
            while self.line_end_depth.get(end).copied().unwrap_or(0) != 0 && end + 1 < self.lines()
            {
                end += 1;
            }
            out.push((l, end));
            l = end + 1;
        }
        out
    }

    fn starts_with_code(&self, text: &str, line: usize) -> bool {
        let start = self.line_start.get(line).copied().unwrap_or(text.len());
        let bytes = text.as_bytes();
        let mut i = start;
        while let Some(b) = bytes.get(i) {
            if *b == b'\n' {
                return false;
            }
            if !b.is_ascii_whitespace() {
                // At depth 0 a quote that is not code opens a literal (template text counts as depth).
                return self.is_code(i) || matches!(b, b'\'' | b'"' | b'`');
            }
            i += 1;
        }
        false
    }
}

/// Byte offsets in `text[start..end]` where `word` is a whole identifier; with `allow_member` also after a `.`.
pub fn word_positions(
    text: &str,
    start: usize,
    end: usize,
    word: &str,
    allow_member: bool,
) -> Vec<usize> {
    let bytes = text.as_bytes();
    let ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'$';
    let mut out = Vec::new();
    let hay = text.get(start..end.min(text.len())).unwrap_or_default();
    let mut from = 0usize;
    while let Some(p) = hay.get(from..).and_then(|h| h.find(word)) {
        let at = start + from + p;
        let before = at.checked_sub(1).and_then(|i| bytes.get(i)).copied();
        let after = bytes.get(at + word.len()).copied();
        let left_ok = match before {
            None => true,
            Some(b'.') => allow_member,
            Some(b) => !ident(b),
        };
        if left_ok && !after.is_some_and(ident) {
            out.push(at);
        }
        from += p + word.len().max(1);
    }
    out
}

#[cfg(test)]
#[path = "jsspan_tests.rs"]
mod tests;
