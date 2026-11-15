//! The subset of POSIX regular expressions that noevia's assembler and supervisor hand to `grep -E` / `grep` (council
//! p20, pool item 8), so the deletion train can answer their probes of core files without a shell or a new
//! dependency (`regex` would change Cargo.lock).
//!
//! Supported: literals, `.`, bracket expressions (ranges, `^` negation, a leading `]`, `[:alpha:]`-style classes),
//! `^`/`$` anchors, groups, alternation, `*` `+` `?` and `{m}` `{m,}` `{m,n}` intervals (ERE syntax; in BRE mode the
//! GNU spelling `\(` `\)` `\{` `\}` `\|` `\+` `\?`, with bare `( ) { } | + ?` literal), and GNU's `\w \W \s \S`.
//! Anything else (back-references, `\b`/`\<`/`\>` word boundaries, `[.` / `[=` collating items, an interval over 255)
//! is [`Error::Unsupported`]: the caller reports the probe as unchecked, it never guesses. Matching is a Thompson NFA
//! simulation over the line's characters (no backtracking blow-up); [`Regex::is_match`] answers grep's question: does
//! the pattern match anywhere in the line (with `whole_line`, the whole line, as `grep -x`).
//!
//! No I/O, no production caller (inert).

/// Why a pattern was not compiled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A construct this subset leaves out on purpose (the probe is reported as unchecked).
    Unsupported(String),
    /// The pattern is malformed (grep would fail with status 2).
    Invalid(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Class {
    /// Single characters and inclusive ranges.
    Items(Vec<(char, char)>, Vec<Named>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Named {
    Alpha,
    Digit,
    Alnum,
    Upper,
    Lower,
    Space,
    Blank,
    Punct,
    Xdigit,
    Print,
    Graph,
    Cntrl,
    Word,
}

impl Named {
    fn from_name(name: &str) -> Option<Named> {
        Some(match name {
            "alpha" => Named::Alpha,
            "digit" => Named::Digit,
            "alnum" => Named::Alnum,
            "upper" => Named::Upper,
            "lower" => Named::Lower,
            "space" => Named::Space,
            "blank" => Named::Blank,
            "punct" => Named::Punct,
            "xdigit" => Named::Xdigit,
            "print" => Named::Print,
            "graph" => Named::Graph,
            "cntrl" => Named::Cntrl,
            _ => return None,
        })
    }

    fn has(self, c: char) -> bool {
        match self {
            Named::Alpha => c.is_alphabetic(),
            Named::Digit => c.is_ascii_digit(),
            Named::Alnum => c.is_alphanumeric(),
            Named::Upper => c.is_uppercase(),
            Named::Lower => c.is_lowercase(),
            Named::Space => c.is_whitespace(),
            Named::Blank => c == ' ' || c == '\t',
            Named::Punct => c.is_ascii_punctuation(),
            Named::Xdigit => c.is_ascii_hexdigit(),
            Named::Print => !c.is_control(),
            Named::Graph => !c.is_control() && !c.is_whitespace(),
            Named::Cntrl => c.is_control(),
            Named::Word => c.is_alphanumeric() || c == '_',
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    Char(char),
    Any,
    Set { class: Class, negated: bool },
    Start,
    End,
    Group(Vec<Vec<Piece>>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Piece {
    node: Node,
    min: u32,
    max: Option<u32>,
}

const MAX_REPEAT: u32 = 255;
const MAX_PROGRAM: usize = 100_000;

struct Parser<'a> {
    chars: Vec<char>,
    at: usize,
    bre: bool,
    source: &'a str,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn peek2(&self) -> Option<char> {
        self.chars.get(self.at + 1).copied()
    }

    fn invalid(&self, why: &str) -> Error {
        Error::Invalid(format!("{why} in {:?}", self.source))
    }

    /// At an alternation bar (`|` in ERE, `\|` in BRE).
    fn at_bar(&self) -> bool {
        if self.bre {
            self.peek() == Some('\\') && self.peek2() == Some('|')
        } else {
            self.peek() == Some('|')
        }
    }

    /// At a group close (`)` in ERE, `\)` in BRE).
    fn at_close(&self) -> bool {
        if self.bre {
            self.peek() == Some('\\') && self.peek2() == Some(')')
        } else {
            self.peek() == Some(')')
        }
    }

    fn alternation(&mut self, depth: usize) -> Result<Vec<Vec<Piece>>, Error> {
        let mut alts = vec![self.sequence(depth)?];
        while self.at_bar() {
            self.at += if self.bre { 2 } else { 1 };
            alts.push(self.sequence(depth)?);
        }
        Ok(alts)
    }

    fn sequence(&mut self, depth: usize) -> Result<Vec<Piece>, Error> {
        let mut seq: Vec<Piece> = Vec::new();
        loop {
            if self.peek().is_none() || self.at_bar() || (depth > 0 && self.at_close()) {
                return Ok(seq);
            }
            if !self.bre && self.peek() == Some(')') && depth == 0 {
                // GNU ERE reads an unmatched `)` as a literal.
                self.at += 1;
                seq.push(Piece {
                    node: Node::Char(')'),
                    min: 1,
                    max: Some(1),
                });
                continue;
            }
            let first = seq.is_empty();
            let node = self.atom(depth, first)?;
            let mut piece = Piece {
                node,
                min: 1,
                max: Some(1),
            };
            while let Some((min, max)) = self.quantifier()? {
                if matches!(piece.node, Node::Start | Node::End) {
                    return Err(Error::Unsupported(format!(
                        "a repeated anchor in {:?}",
                        self.source
                    )));
                }
                piece = if piece.min == 1 && piece.max == Some(1) {
                    Piece {
                        node: piece.node,
                        min,
                        max,
                    }
                } else {
                    Piece {
                        node: Node::Group(vec![vec![piece]]),
                        min,
                        max,
                    }
                };
            }
            seq.push(piece);
        }
    }

    fn quantifier(&mut self) -> Result<Option<(u32, Option<u32>)>, Error> {
        let (c, escaped) = match (self.peek(), self.peek2()) {
            (Some('\\'), Some(c)) if self.bre => (c, true),
            (Some(c), _) => (c, false),
            (None, _) => return Ok(None),
        };
        let simple = match c {
            '*' if !escaped => Some((0, None)),
            '+' if escaped == self.bre => Some((1, None)),
            '?' if escaped == self.bre => Some((0, Some(1))),
            _ => None,
        };
        if let Some(q) = simple {
            self.at += if escaped { 2 } else { 1 };
            return Ok(Some(q));
        }
        if c == '{' && escaped == self.bre {
            let save = self.at;
            self.at += if escaped { 2 } else { 1 };
            if let Some(q) = self.interval()? {
                return Ok(Some(q));
            }
            // GNU ERE: a `{` that does not start an interval is a literal.
            self.at = save;
        }
        Ok(None)
    }

    fn number(&mut self) -> Option<u32> {
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        let digits: String = self
            .chars
            .get(start..self.at)
            .unwrap_or_default()
            .iter()
            .collect();
        digits.parse().ok()
    }

    fn interval(&mut self) -> Result<Option<(u32, Option<u32>)>, Error> {
        let min = match self.number() {
            Some(n) => Some(n),
            // GNU ERE: `{,n}` is `{0,n}`.
            None if !self.bre && self.peek() == Some(',') => Some(0),
            None => None,
        };
        let Some(min) = min else {
            if self.bre {
                return Err(self.invalid("an interval without a count"));
            }
            return Ok(None);
        };
        let max = if self.peek() == Some(',') {
            self.at += 1;
            self.number()
        } else {
            Some(min)
        };
        let closed = if self.bre {
            let ok = self.peek() == Some('\\') && self.peek2() == Some('}');
            if ok {
                self.at += 2;
            }
            ok
        } else {
            let ok = self.peek() == Some('}');
            if ok {
                self.at += 1;
            }
            ok
        };
        if !closed {
            if self.bre {
                return Err(self.invalid("an unclosed interval"));
            }
            return Ok(None);
        }
        if max.is_some_and(|m| m < min) {
            return Err(self.invalid("an interval whose maximum is below its minimum"));
        }
        if min > MAX_REPEAT || max.is_some_and(|m| m > MAX_REPEAT) {
            return Err(Error::Unsupported(format!(
                "an interval over {MAX_REPEAT} in {:?}",
                self.source
            )));
        }
        Ok(Some((min, max)))
    }

    fn atom(&mut self, depth: usize, first: bool) -> Result<Node, Error> {
        let Some(c) = self.peek() else {
            return Err(self.invalid("a missing atom"));
        };
        self.at += 1;
        match c {
            '.' => Ok(Node::Any),
            '[' => self.bracket(),
            '^' if !self.bre || first => Ok(Node::Start),
            '$' if !self.bre || self.peek().is_none() || self.at_close() || self.at_bar() => {
                Ok(Node::End)
            }
            // GNU: a quantifier with nothing before it is a literal (`*a`, and `+a`/`?a` in ERE).
            '*' | '+' | '?' if first => Ok(Node::Char(c)),
            '*' | '+' | '?' if !self.bre => Err(self.invalid("a quantifier without an atom")),
            '(' if !self.bre => self.group(depth),
            '\\' => self.escape(depth),
            other => Ok(Node::Char(other)),
        }
    }

    fn group(&mut self, depth: usize) -> Result<Node, Error> {
        let alts = self.alternation(depth + 1)?;
        if !self.at_close() {
            return Err(self.invalid("an unclosed group"));
        }
        self.at += if self.bre { 2 } else { 1 };
        Ok(Node::Group(alts))
    }

    fn escape(&mut self, depth: usize) -> Result<Node, Error> {
        let Some(c) = self.peek() else {
            return Err(self.invalid("a trailing backslash"));
        };
        self.at += 1;
        match c {
            '(' if self.bre => self.group(depth),
            ')' if self.bre => Err(self.invalid("an unmatched \\)")),
            'w' | 'W' | 's' | 'S' => {
                let named = if c.eq_ignore_ascii_case(&'w') {
                    Named::Word
                } else {
                    Named::Space
                };
                Ok(Node::Set {
                    class: Class::Items(Vec::new(), vec![named]),
                    negated: c.is_ascii_uppercase(),
                })
            }
            '1'..='9' => Err(Error::Unsupported(format!(
                "a back-reference in {:?}",
                self.source
            ))),
            'b' | 'B' | '<' | '>' | '`' | '\'' => Err(Error::Unsupported(format!(
                "a GNU anchor \\{c} in {:?}",
                self.source
            ))),
            c if c.is_ascii_alphanumeric() => Err(Error::Unsupported(format!(
                "an undefined escape \\{c} in {:?}",
                self.source
            ))),
            other => Ok(Node::Char(other)),
        }
    }

    fn bracket(&mut self) -> Result<Node, Error> {
        let negated = self.peek() == Some('^');
        if negated {
            self.at += 1;
        }
        let mut items: Vec<(char, char)> = Vec::new();
        let mut named: Vec<Named> = Vec::new();
        let mut first = true;
        loop {
            let Some(c) = self.peek() else {
                return Err(self.invalid("an unclosed bracket expression"));
            };
            if c == ']' && !first {
                self.at += 1;
                break;
            }
            first = false;
            if c == '[' {
                match self.peek2() {
                    Some(':') => {
                        let rest: String = self
                            .chars
                            .get(self.at + 2..)
                            .unwrap_or_default()
                            .iter()
                            .collect();
                        let Some(end) = rest.find(":]") else {
                            return Err(self.invalid("an unclosed character class"));
                        };
                        let name = rest.get(..end).unwrap_or_default();
                        let Some(n) = Named::from_name(name) else {
                            return Err(self.invalid("an unknown character class"));
                        };
                        named.push(n);
                        self.at += 2 + name.chars().count() + 2;
                        continue;
                    }
                    Some('.') | Some('=') => {
                        return Err(Error::Unsupported(format!(
                            "a collating item in {:?}",
                            self.source
                        )));
                    }
                    _ => {}
                }
            }
            self.at += 1;
            if self.peek() == Some('-') && self.peek2().is_some_and(|n| n != ']') {
                self.at += 1;
                let Some(hi) = self.peek() else {
                    return Err(self.invalid("an unclosed range"));
                };
                self.at += 1;
                if hi < c {
                    return Err(self.invalid("a reversed range"));
                }
                items.push((c, hi));
            } else {
                items.push((c, c));
            }
        }
        Ok(Node::Set {
            class: Class::Items(items, named),
            negated,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Inst {
    Char(char),
    Any,
    Set(usize),
    Start,
    End,
    Split(usize, usize),
    Jump(usize),
    Match,
}

/// A compiled pattern.
#[derive(Debug, Clone)]
pub struct Regex {
    prog: Vec<Inst>,
    sets: Vec<(Class, bool)>,
}

struct Compiler {
    prog: Vec<Inst>,
    sets: Vec<(Class, bool)>,
}

impl Compiler {
    fn push(&mut self, i: Inst) -> Result<usize, Error> {
        if self.prog.len() >= MAX_PROGRAM {
            return Err(Error::Unsupported("a pattern too large to compile".into()));
        }
        self.prog.push(i);
        Ok(self.prog.len() - 1)
    }

    fn patch(&mut self, at: usize, to: Inst) {
        if let Some(slot) = self.prog.get_mut(at) {
            *slot = to;
        }
    }

    fn alternation(&mut self, alts: &[Vec<Piece>]) -> Result<(), Error> {
        let Some((last, rest)) = alts.split_last() else {
            return Ok(());
        };
        let mut jumps = Vec::new();
        for seq in rest {
            let split = self.push(Inst::Split(0, 0))?;
            self.sequence(seq)?;
            jumps.push(self.push(Inst::Jump(0))?);
            let next = self.prog.len();
            self.patch(split, Inst::Split(split + 1, next));
        }
        self.sequence(last)?;
        let end = self.prog.len();
        for j in jumps {
            self.patch(j, Inst::Jump(end));
        }
        Ok(())
    }

    fn sequence(&mut self, seq: &[Piece]) -> Result<(), Error> {
        for p in seq {
            self.piece(p)?;
        }
        Ok(())
    }

    fn node(&mut self, node: &Node) -> Result<(), Error> {
        match node {
            Node::Char(c) => {
                self.push(Inst::Char(*c))?;
            }
            Node::Any => {
                self.push(Inst::Any)?;
            }
            Node::Set { class, negated } => {
                self.sets.push((class.clone(), *negated));
                self.push(Inst::Set(self.sets.len() - 1))?;
            }
            Node::Start => {
                self.push(Inst::Start)?;
            }
            Node::End => {
                self.push(Inst::End)?;
            }
            Node::Group(alts) => self.alternation(alts)?,
        }
        Ok(())
    }

    fn piece(&mut self, p: &Piece) -> Result<(), Error> {
        for _ in 0..p.min {
            self.node(&p.node)?;
        }
        match p.max {
            None => {
                // node*: L: split(body, out); body; jump L
                let split = self.push(Inst::Split(0, 0))?;
                self.node(&p.node)?;
                self.push(Inst::Jump(split))?;
                let out = self.prog.len();
                self.patch(split, Inst::Split(split + 1, out));
            }
            Some(max) => {
                let mut splits = Vec::new();
                for _ in p.min..max {
                    splits.push(self.push(Inst::Split(0, 0))?);
                    self.node(&p.node)?;
                }
                let out = self.prog.len();
                for s in splits {
                    self.patch(s, Inst::Split(s + 1, out));
                }
            }
        }
        Ok(())
    }
}

impl Regex {
    /// An extended regular expression (`grep -E`).
    pub fn ere(pattern: &str) -> Result<Regex, Error> {
        Regex::compile(pattern, false)
    }

    /// A basic regular expression (plain `grep`, GNU spelling).
    pub fn bre(pattern: &str) -> Result<Regex, Error> {
        Regex::compile(pattern, true)
    }

    fn compile(pattern: &str, bre: bool) -> Result<Regex, Error> {
        let mut p = Parser {
            chars: pattern.chars().collect(),
            at: 0,
            bre,
            source: pattern,
        };
        let alts = p.alternation(0)?;
        if p.peek().is_some() {
            return Err(p.invalid("an unmatched group close"));
        }
        let mut c = Compiler {
            prog: Vec::new(),
            sets: Vec::new(),
        };
        c.alternation(&alts)?;
        c.push(Inst::Match)?;
        Ok(Regex {
            prog: c.prog,
            sets: c.sets,
        })
    }

    fn set_has(&self, set: usize, ch: char) -> bool {
        let Some((Class::Items(items, named), negated)) = self.sets.get(set) else {
            return false;
        };
        let hit = items.iter().any(|(lo, hi)| (*lo..=*hi).contains(&ch))
            || named.iter().any(|n| n.has(ch));
        hit != *negated
    }

    /// Adds `pc` and everything reachable from it without reading a character (at position `pos` of `len`).
    fn add(&self, list: &mut Vec<usize>, seen: &mut [bool], pc: usize, pos: usize, len: usize) {
        let mut stack = vec![pc];
        while let Some(pc) = stack.pop() {
            match seen.get_mut(pc) {
                Some(s) if !*s => *s = true,
                _ => continue,
            }
            match self.prog.get(pc) {
                Some(Inst::Split(a, b)) => {
                    stack.push(*b);
                    stack.push(*a);
                }
                Some(Inst::Jump(a)) => stack.push(*a),
                Some(Inst::Start) => {
                    if pos == 0 {
                        stack.push(pc + 1);
                    }
                }
                Some(Inst::End) => {
                    if pos == len {
                        stack.push(pc + 1);
                    }
                }
                Some(_) => list.push(pc),
                None => {}
            }
        }
    }

    /// Whether the pattern matches somewhere in `line` (or, with `whole_line`, all of it: `grep -x`).
    pub fn is_match(&self, line: &str, whole_line: bool) -> bool {
        let chars: Vec<char> = line.chars().collect();
        let len = chars.len();
        let mut current: Vec<usize> = Vec::new();
        let mut seen = vec![false; self.prog.len()];
        self.add(&mut current, &mut seen, 0, 0, len);
        for pos in 0..=len {
            if current
                .iter()
                .any(|pc| matches!(self.prog.get(*pc), Some(Inst::Match)))
                && (!whole_line || pos == len)
            {
                return true;
            }
            let Some(ch) = chars.get(pos).copied() else {
                break;
            };
            let mut next: Vec<usize> = Vec::new();
            let mut seen = vec![false; self.prog.len()];
            for pc in &current {
                let step = match self.prog.get(*pc) {
                    Some(Inst::Char(c)) => *c == ch,
                    Some(Inst::Any) => true,
                    Some(Inst::Set(s)) => self.set_has(*s, ch),
                    _ => false,
                };
                if step {
                    self.add(&mut next, &mut seen, pc + 1, pos + 1, len);
                }
            }
            if !whole_line {
                // grep: a match may start at any position.
                self.add(&mut next, &mut seen, 0, pos + 1, len);
            }
            current = next;
        }
        false
    }

    /// The end of the longest match that starts at `chars[start]` (Some(start) for an empty one), None when no
    /// match starts there. Anchors read the whole line's positions: `^` holds only at 0, `$` only at the end.
    pub fn longest_at(&self, chars: &[char], start: usize) -> Option<usize> {
        let len = chars.len();
        let mut current: Vec<usize> = Vec::new();
        let mut seen = vec![false; self.prog.len()];
        self.add(&mut current, &mut seen, 0, start, len);
        let mut best = None;
        let mut pos = start;
        while !current.is_empty() {
            if current
                .iter()
                .any(|pc| matches!(self.prog.get(*pc), Some(Inst::Match)))
            {
                best = Some(pos);
            }
            let Some(ch) = chars.get(pos).copied() else {
                break;
            };
            let mut next: Vec<usize> = Vec::new();
            let mut seen = vec![false; self.prog.len()];
            for pc in &current {
                let step = match self.prog.get(*pc) {
                    Some(Inst::Char(c)) => *c == ch,
                    Some(Inst::Any) => true,
                    Some(Inst::Set(s)) => self.set_has(*s, ch),
                    _ => false,
                };
                if step {
                    self.add(&mut next, &mut seen, pc + 1, pos + 1, len);
                }
            }
            current = next;
            pos += 1;
        }
        best
    }
}

/// What `grep -o` prints for one line, given each pattern's longest match at a position (`longest(chars, at)`):
/// from the left, the leftmost position where some pattern matches, the longest of them there; an empty match
/// prints nothing and the search goes on one character later; after a match it goes on at its end (GNU grep).
pub fn only_parts(
    line: &str,
    longest: impl Fn(&[char], usize) -> Option<usize>,
) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut at = 0usize;
    while at <= chars.len() {
        match longest(&chars, at) {
            Some(end) if end > at => {
                out.push(chars.get(at..end).unwrap_or_default().iter().collect());
                at = end;
            }
            _ => at += 1,
        }
    }
    out
}

#[cfg(test)]
#[path = "ere_tests.rs"]
mod tests;
