//! Page names and their file stems.
//!
//! A page *name* is what `[[links]]` and `title::` carry. Its *file stem* follows the graph
//! format's triple-lowbar file-name convention, so the folder opened as a graph shows the same
//! names:
//!
//! - `/` becomes `___` (a namespace stays one file, never a directory);
//! - `%` becomes `%25`, and the characters illegal on common file systems (`: * ? " < > |`) are
//!   percent-encoded (`:` is `%3A`);
//! - `\`, NUL, control and invisible format characters are dropped, whitespace runs collapse to
//!   one space, `[` `]` become `(` `)` (a name can never close or forge a link), `..` collapses
//!   to `.`, leading dots and slashes and trailing dots and spaces are trimmed, and a
//!   Windows-reserved device name (`con`, `nul`, `com1`, ...) gets a trailing `_`.
//!
//! The stem is at most [`MAX_STEM_BYTES`] bytes, cut on a character boundary (an encoded `%XX`
//! or `___` is never split).

/// Longest file stem (the file name without `.md`).
pub const MAX_STEM_BYTES: usize = 120;
/// Room kept for a ` (0123456789abcdef)` disambiguation suffix.
pub(crate) const SUFFIX_RESERVE: usize = 20;

fn is_hidden_format(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

/// Clean raw text into a single-line, link-safe name (unbounded; may be empty).
pub fn clean(raw: &str) -> String {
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
            if !last_space {
                out.push(' ');
            }
            last_space = true;
            last_dot = false;
            continue;
        }
        if c == '.' {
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
    let keep = out.trim_end_matches(['.', ' ']).len();
    out.truncate(keep);
    out
}

fn reserved(name: &str) -> bool {
    let first = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_lowercase();
    if matches!(first.as_str(), "con" | "prn" | "aux" | "nul") {
        return true;
    }
    let b = first.as_bytes();
    b.len() == 4
        && (first.starts_with("com") || first.starts_with("lpt"))
        && matches!(b.get(3), Some(b'1'..=b'9'))
}

fn encode_char(c: char, out: &mut String) {
    match c {
        '/' => out.push_str("___"),
        '%' => out.push_str("%25"),
        ':' | '*' | '?' | '"' | '<' | '>' | '|' => out.push_str(&format!("%{:02X}", c as u32)),
        c => out.push(c),
    }
}

/// The file stem of an already cleaned name.
pub fn encode(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        encode_char(c, &mut out);
    }
    out
}

/// `(name, stem)` for `raw`, the stem cut to `limit` bytes. An empty result yields `fallback`
/// (which must itself be a clean, short name).
pub(crate) fn bounded(raw: &str, fallback: &str, limit: usize) -> (String, String) {
    let cleaned = clean(raw);
    let mut name = String::new();
    let mut stem = String::new();
    for c in cleaned.chars() {
        let mut piece = String::new();
        encode_char(c, &mut piece);
        if stem.len() + piece.len() > limit {
            break;
        }
        stem.push_str(&piece);
        name.push(c);
    }
    let keep = name.trim_end_matches(['.', ' ']).len();
    if keep != name.len() {
        name.truncate(keep);
        stem = encode(&name);
    }
    if name.is_empty() {
        return (fallback.to_string(), encode(fallback));
    }
    if reserved(&name) {
        name.push('_');
        stem.push('_');
    }
    (name, stem)
}

/// The name and stem a page called `raw` gets (no disambiguation suffix).
pub fn page_name(raw: &str, fallback: &str) -> (String, String) {
    bounded(raw, fallback, MAX_STEM_BYTES)
}

/// A stem the writer may use as a file name: what [`page_name`] can produce, nothing else.
pub fn valid_stem(stem: &str) -> bool {
    !stem.is_empty()
        && stem.len() <= MAX_STEM_BYTES + 1
        && stem != "."
        && !stem.starts_with('.')
        && !stem.contains("..")
        && !stem.ends_with([' ', '.'])
        && !stem.chars().any(|c| {
            matches!(
                c,
                '/' | '\\' | '\0' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
            ) || c.is_control()
                || is_hidden_format(c)
        })
}

/// FNV-1a 64, as 16 hex digits: stable across runs and platforms (unlike the std hasher).
pub(crate) fn hash_hex(s: &str) -> String {
    let h = s.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{h:016x}")
}

/// Names to try, in order, for the page of the object with stable `key_hash`: the plain name,
/// then the name with a short and a long hash suffix, then a name that is the hash alone.
pub(crate) fn candidates(raw: &str, fallback: &str, key_hash: &str) -> Vec<(String, String)> {
    let mut out = vec![page_name(raw, fallback)];
    let (base, _) = bounded(raw, fallback, MAX_STEM_BYTES - SUFFIX_RESERVE);
    for suffix in [key_hash.get(..8).unwrap_or(key_hash), key_hash] {
        let name = format!("{base} ({suffix})");
        let stem = encode(&name);
        out.push((name, stem));
    }
    let name = format!("{fallback} {key_hash}");
    out.push((name.clone(), encode(&name)));
    out
}
