//! Page names and their file names.
//!
//! A page *name* is what `[[links]]` and `title::` carry; its *file stem* is the name encoded the
//! way the outliner's triple-lowbar file-name format does it, so opening the folder shows the
//! same names:
//!
//! - `/` becomes `___` (a namespace separator stays one file, never a directory);
//! - `%` becomes `%25` and the characters illegal on common file systems (`: * ? " < > |`) are
//!   percent-encoded (`:` is `%3A`);
//! - `\`, NUL, control and bidi/format characters are dropped, whitespace runs collapse to one
//!   space, `[` `]` become `(` `)` (a name can never close or forge a link), `..` collapses to
//!   `.`, leading dots/slashes and trailing dots/spaces are trimmed, and a Windows-reserved device name
//!   gets a trailing `_`.
//!
//! The encoded stem is at most [`MAX_STEM_BYTES`] bytes, cut on a character boundary (an
//! encoded `%XX` is never split). Names that map to the same lower-cased stem (the folder may sync
//! to a case-insensitive file system) get a stable suffix derived from an id.

use std::collections::{HashMap, HashSet};

pub const MAX_STEM_BYTES: usize = 120;
const SUFFIX_RESERVE: usize = 20;

pub(crate) fn is_hidden_format(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

/// Clean a raw title into a link-safe name (no length bound yet); may be empty.
pub(crate) fn clean(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(512));
    let mut last_space = true;
    let mut last_dot = false;
    for c in raw.chars() {
        let c = match c {
            '\\' | '\0' => continue,
            '/' if out.is_empty() => continue,
            '[' => '(',
            ']' => ')',
            c if c.is_whitespace() => ' ',
            c if c.is_control() || is_hidden_format(c) => continue,
            c => c,
        };
        if c == ' ' {
            if last_space {
                continue;
            }
            last_space = true;
            last_dot = false;
            out.push(' ');
            continue;
        }
        if c == '.' {
            // No leading dot, and `..` collapses to `.`.
            if out.is_empty() || last_dot {
                continue;
            }
            last_dot = true;
        } else {
            last_dot = false;
        }
        last_space = false;
        out.push(c);
    }
    let trimmed = out.trim_end_matches(['.', ' ']).len();
    out.truncate(trimmed);
    out
}

pub(crate) fn reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").to_ascii_lowercase();
    let stem = stem.trim_end();
    if matches!(stem, "con" | "prn" | "aux" | "nul") {
        return true;
    }
    let b = stem.as_bytes();
    b.len() == 4
        && (stem.starts_with("com") || stem.starts_with("lpt"))
        && matches!(b.get(3), Some(b'1'..=b'9'))
}

fn encode_char(c: char) -> String {
    match c {
        '/' => "___".into(),
        '%' => "%25".into(),
        ':' | '*' | '?' | '"' | '<' | '>' | '|' => format!("%{:02X}", c as u32),
        c => c.to_string(),
    }
}

/// `(name, stem)` of an already cleaned name, cut so the stem fits `limit` bytes. Empty input
/// yields `fallback`.
fn bounded(clean_name: &str, fallback: &str, limit: usize) -> (String, String) {
    let base = if clean_name.is_empty() {
        fallback
    } else {
        clean_name
    };
    let mut name = String::new();
    let mut stem = String::new();
    for c in base.chars() {
        let piece = encode_char(c);
        if stem.len() + piece.len() > limit {
            break;
        }
        stem.push_str(&piece);
        name.push(c);
    }
    let trimmed = name.trim_end_matches(['.', ' ']).len();
    if trimmed != name.len() {
        name.truncate(trimmed);
        stem = name.chars().map(encode_char).collect();
    }
    if name.is_empty() {
        return (fallback.to_string(), fallback.to_string());
    }
    if reserved(&name) {
        name.push('_');
        stem.push('_');
    }
    (name, stem)
}

/// FNV-1a 64: stable across runs and platforms (unlike the std hasher).
fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Allocates unique page names for one graph.
#[derive(Default)]
pub(crate) struct Names {
    taken: HashSet<String>,
    stems: HashMap<String, String>,
}

impl Names {
    /// The name and stem `raw` would get, without reserving it.
    pub(crate) fn peek(raw: &str, fallback: &str) -> (String, String) {
        bounded(&clean(raw), fallback, MAX_STEM_BYTES)
    }

    pub(crate) fn is_taken(&self, stem: &str) -> bool {
        self.taken.contains(&stem.to_lowercase())
    }

    pub(crate) fn reserve(&mut self, stem: &str) {
        self.taken.insert(stem.to_lowercase());
    }

    /// The stem allocated to `name`.
    pub(crate) fn stem_of(&self, name: &str) -> Option<&str> {
        self.stems.get(name).map(String::as_str)
    }

    fn done(&mut self, name: String, stem: String) -> (String, String) {
        self.reserve(&stem);
        self.stems.insert(name.clone(), stem.clone());
        (name, stem)
    }

    /// Reserve a unique `(name, stem)` for `raw`; a clash gets ` (<hash of key>)`, which is
    /// stable because `key` (the chat id, project name or topic) is. Every candidate, the last
    /// fallback included, is checked against the stems already taken, and every stem fits
    /// [`MAX_STEM_BYTES`] whatever its suffix (#3073).
    pub(crate) fn alloc(&mut self, raw: &str, fallback: &str, key: &str) -> (String, String) {
        let cleaned = clean(raw);
        let (name, stem) = bounded(&cleaned, fallback, MAX_STEM_BYTES);
        if !self.is_taken(&stem) {
            return self.done(name, stem);
        }
        let h = fnv(key);
        let (short, long) = (format!("{:08x}", h & 0xffff_ffff), format!("{h:016x}"));
        let mut tries = vec![short, long];
        tries.extend((2..64).map(|n| format!("{h:016x}-{n}")));
        for t in tries {
            // ` (` + suffix + `)`, all ASCII: the base is cut to leave exactly that room.
            let room = MAX_STEM_BYTES - (t.len() + 3);
            let (base, _) = bounded(
                &cleaned,
                fallback,
                room.min(MAX_STEM_BYTES - SUFFIX_RESERVE),
            );
            let name = format!("{base} ({t})");
            let stem: String = name.chars().map(encode_char).collect();
            if stem.len() <= MAX_STEM_BYTES && !self.is_taken(&stem) {
                return self.done(name, stem);
            }
        }
        // 64 distinct suffixes of one key all taken: fall back to the key's full hash alone, then
        // numbered forms of it. There are fewer taken stems than candidates tried, so one is free.
        let mut n = 0usize;
        loop {
            let name = if n == 0 {
                format!("page {h:016x}")
            } else {
                format!("page {h:016x}-{n}")
            };
            if !self.is_taken(&name) {
                return self.done(name.clone(), name);
            }
            n += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #3073: one key allocated over and over runs through every suffix and the fallback; every
    /// allocation stays unique, and every stem fits the byte limit even for a name at the limit.
    #[test]
    fn allocation_stays_unique_and_bounded_through_the_fallback() {
        for raw in [
            "Topic".to_owned(),
            "a".repeat(400),
            "é".repeat(200),
            "%".repeat(90),
        ] {
            let mut names = Names::default();
            let mut stems = HashSet::new();
            for _ in 0..80 {
                let (name, stem) = names.alloc(&raw, "fallback", "one key");
                assert!(stem.len() <= MAX_STEM_BYTES, "{} bytes: {stem}", stem.len());
                assert!(
                    stems.insert(stem.to_lowercase()),
                    "stem given twice: {stem}"
                );
                assert_eq!(names.stem_of(&name), Some(stem.as_str()));
            }
        }
    }

    /// #3073: the fallback is checked too: a page already holding it pushes the next one on.
    #[test]
    fn a_taken_fallback_is_not_reused() {
        let mut names = Names::default();
        let h = fnv("k");
        names.reserve(&format!("page {h:016x}"));
        names.reserve(&format!("page {h:016x}-1"));
        let mut stems = HashSet::new();
        for _ in 0..70 {
            let (_, stem) = names.alloc("x", "f", "k");
            assert!(stems.insert(stem.clone()), "{stem}");
        }
        assert!(stems.contains(&format!("page {h:016x}-2")));
        assert!(!stems.contains(&format!("page {h:016x}")));
    }
}
