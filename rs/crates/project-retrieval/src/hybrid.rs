//! Pure-CPU hybrid lexical scoring (Okapi BM25 + exact-identifier / exact-phrase / filename
//! boosts) and deterministic Reciprocal Rank Fusion (RRF) for project search.
//!
//! Strictly gated behind `RAG_HYBRID_LEXICAL` (off by default, see [`crate::policy`]).
//! Mirrored 1:1 by `core/server/rag-hybrid.cjs` so Rust native retrieval and Node `rag.cjs`
//! produce identical rankings and scores.

use std::collections::{HashMap, HashSet};

use crate::hits::Hit;
use crate::search::round3;

/// Maximum query characters tokenized (guards against pathological huge queries).
pub const MAX_QUERY_CHARS: usize = 2_000;
/// Maximum raw tokens kept from a query before deduplication.
pub const MAX_RAW_QUERY_TOKENS: usize = 256;
/// Maximum unique query terms scored per search.
pub const MAX_QUERY_TOKENS: usize = 64;
/// Maximum characters kept in any single token.
pub const MAX_TOKEN_CHARS: usize = 64;
/// Maximum document characters scanned per chunk.
pub const MAX_DOC_CHARS: usize = 16_384;
/// Maximum tokens extracted per chunk.
pub const MAX_DOC_TOKENS: usize = 4_096;
/// Safe upper bound on rows scanned for lexical scoring per project search.
pub const MAX_LEXICAL_SCAN_ROWS: usize = 4_000;
/// Safe upper bound on cumulative UTF-8 body bytes scanned for lexical scoring.
pub const MAX_LEXICAL_SCAN_BYTES: usize = 8 * 1024 * 1024;

/// Okapi BM25 term-frequency saturation parameter.
pub const BM25_K1: f64 = 1.5;
/// Okapi BM25 length normalization parameter.
pub const BM25_B: f64 = 0.75;
/// Reciprocal Rank Fusion smoothing constant.
pub const RRF_K: f64 = 60.0;
/// Dense vector list weight in RRF.
pub const RRF_W_VEC: f64 = 1.0;
/// Base lexical BM25 list weight in RRF (for single-term plain lexical matches).
pub const RRF_W_LEX: f64 = 0.80;
/// Additional RRF weight for multi-term plain lexical matches (`matched_terms >= 2`).
pub const RRF_W_MULTI: f64 = 0.20;
/// Additional RRF weight for chunks matching an exact identifier token or exact phrase from the query.
pub const RRF_W_IDENT: f64 = 0.45;

#[cfg(test)]
const STOPWORDS: &[&str] = &[
    "a", "about", "after", "again", "all", "already", "also", "always", "an", "and", "any", "are",
    "as", "at", "be", "been", "before", "being", "between", "both", "by", "can", "could", "do",
    "does", "during", "each", "ever", "few", "for", "from", "had", "has", "have", "here", "how",
    "in", "into", "is", "it", "its", "just", "many", "may", "might", "more", "most", "much",
    "must", "never", "not", "of", "off", "on", "only", "or", "other", "out", "over", "same",
    "should", "some", "still", "such", "than", "that", "the", "their", "them", "then", "there",
    "these", "they", "this", "those", "through", "to", "under", "very", "was", "were", "what",
    "when", "where", "which", "while", "who", "why", "will", "with", "within", "without", "would",
];

fn is_stopword_bytes(bytes: &[u8]) -> bool {
    let Some(&first) = bytes.first() else {
        return false;
    };
    if bytes.len() > 7 || !first.is_ascii_lowercase() {
        return false;
    }
    match first {
        b'a' => matches!(
            bytes,
            b"a" | b"about"
                | b"after"
                | b"again"
                | b"all"
                | b"already"
                | b"also"
                | b"always"
                | b"an"
                | b"and"
                | b"any"
                | b"are"
                | b"as"
                | b"at"
        ),
        b'b' => matches!(
            bytes,
            b"be" | b"been" | b"before" | b"being" | b"between" | b"both" | b"by"
        ),
        b'c' => matches!(bytes, b"can" | b"could"),
        b'd' => matches!(bytes, b"do" | b"does" | b"during"),
        b'e' => matches!(bytes, b"each" | b"ever"),
        b'f' => matches!(bytes, b"few" | b"for" | b"from"),
        b'h' => matches!(bytes, b"had" | b"has" | b"have" | b"here" | b"how"),
        b'i' => matches!(bytes, b"in" | b"into" | b"is" | b"it" | b"its"),
        b'j' => matches!(bytes, b"just"),
        b'm' => matches!(
            bytes,
            b"many" | b"may" | b"might" | b"more" | b"most" | b"much" | b"must"
        ),
        b'n' => matches!(bytes, b"never" | b"not"),
        b'o' => matches!(
            bytes,
            b"of" | b"off" | b"on" | b"only" | b"or" | b"other" | b"out" | b"over"
        ),
        b's' => matches!(bytes, b"same" | b"should" | b"some" | b"still" | b"such"),
        b't' => matches!(
            bytes,
            b"than"
                | b"that"
                | b"the"
                | b"their"
                | b"them"
                | b"then"
                | b"there"
                | b"these"
                | b"they"
                | b"this"
                | b"those"
                | b"through"
                | b"to"
        ),
        b'u' => matches!(bytes, b"under"),
        b'v' => matches!(bytes, b"very"),
        b'w' => matches!(
            bytes,
            b"was"
                | b"were"
                | b"what"
                | b"when"
                | b"where"
                | b"which"
                | b"while"
                | b"who"
                | b"why"
                | b"will"
                | b"with"
                | b"within"
                | b"without"
                | b"would"
        ),
        _ => false,
    }
}

#[cfg(test)]
fn is_stopword(token: &str) -> bool {
    is_stopword_bytes(token.as_bytes())
}

#[inline]
const fn is_ascii_connector(b: u8) -> bool {
    matches!(b, b'_' | b'-' | b'.')
}

#[inline]
fn is_connector(c: char) -> bool {
    matches!(c, '_' | '-' | '.')
}

/// Whether `token` looks like an exact identifier / code / SKU / version / numeric token
/// (contains an internal `_`, `-`, `.`, or any ASCII digit).
pub fn is_identifier_token(token: &str) -> bool {
    token.chars().any(|c| is_connector(c) || c.is_ascii_digit())
}

#[inline]
fn trim_ascii_connectors(mut slice: &[u8]) -> &[u8] {
    while let Some(&first) = slice.first() {
        if is_ascii_connector(first) {
            if let Some(rest) = slice.get(1..) {
                slice = rest;
            } else {
                return &[];
            }
        } else {
            break;
        }
    }
    while let Some(&last) = slice.last() {
        if is_ascii_connector(last) {
            let new_len = slice.len().saturating_sub(1);
            if let Some(rest) = slice.get(..new_len) {
                slice = rest;
            } else {
                return &[];
            }
        } else {
            break;
        }
    }
    slice
}

#[inline]
fn emit_ascii_span_fast<F: FnMut(&[u8])>(
    span: &[u8],
    has_upper: bool,
    has_conn: bool,
    emitted: &mut usize,
    max_tokens: usize,
    had_long_span: &mut bool,
    on_token: &mut F,
) {
    if *emitted >= max_tokens {
        return;
    }
    if !has_upper && !has_conn {
        let tok = if span.len() > MAX_TOKEN_CHARS {
            *had_long_span = true;
            span.get(..MAX_TOKEN_CHARS).unwrap_or(span)
        } else {
            span
        };
        if tok.len() >= 2 && !is_stopword_bytes(tok) {
            on_token(tok);
            *emitted += 1;
        }
        return;
    }
    let trimmed = trim_ascii_connectors(span);
    if trimmed.is_empty() {
        return;
    }
    if trimmed.len() > MAX_TOKEN_CHARS {
        *had_long_span = true;
    }
    let mut stack_buf = [0u8; MAX_TOKEN_CHARS];
    let mut len = 0usize;
    let mut lowered_has_conn = false;
    for (&b, dst) in trimmed.iter().zip(stack_buf.iter_mut()) {
        let lb = b.to_ascii_lowercase();
        if is_ascii_connector(lb) {
            lowered_has_conn = true;
        }
        *dst = lb;
        len += 1;
    }
    let Some(filled) = stack_buf.get(..len) else {
        return;
    };
    let lowered = if lowered_has_conn {
        trim_ascii_connectors(filled)
    } else {
        filled
    };
    if lowered.is_empty() {
        return;
    }
    if !lowered_has_conn || !lowered.iter().copied().any(is_ascii_connector) {
        if lowered.len() >= 2 && !is_stopword_bytes(lowered) {
            on_token(lowered);
            *emitted += 1;
        }
        return;
    }
    if lowered.len() >= 2 && !is_stopword_bytes(lowered) {
        on_token(lowered);
        *emitted += 1;
    }
    for part in lowered.split(|&b| is_ascii_connector(b)) {
        if *emitted >= max_tokens {
            break;
        }
        if part.len() >= 2 && !is_stopword_bytes(part) {
            on_token(part);
            *emitted += 1;
        }
    }
}

const ASCII_CLASS: [u8; 256] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 4, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0,
    0, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 0, 0, 0, 0, 4,
    0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0,
    8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8,
    8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8,
    8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8,
    8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8,
];

#[inline]
fn ascii_class(b: u8) -> u8 {
    ASCII_CLASS.get(b as usize).copied().unwrap_or(8)
}

fn emit_non_ascii_span<F: FnMut(&[u8])>(
    span: &str,
    emitted: &mut usize,
    max_tokens: usize,
    lower_buf: &mut String,
    had_long_span: &mut bool,
    on_token: &mut F,
) {
    if *emitted >= max_tokens {
        return;
    }
    let trimmed = span.trim_matches(is_connector);
    if trimmed.is_empty() {
        return;
    }
    lower_buf.clear();
    let mut count = 0usize;
    let mut has_conn = false;
    let mut has_sigma = false;
    let mut truncated = false;
    for ch in trimmed.chars() {
        if ch == '\u{03A3}' {
            has_sigma = true;
            break;
        }
        if count >= MAX_TOKEN_CHARS {
            truncated = true;
            break;
        }
        if ch.is_ascii() {
            let lb = (ch as u8).to_ascii_lowercase();
            if is_ascii_connector(lb) {
                has_conn = true;
            }
            lower_buf.push(lb as char);
            count += 1;
        } else {
            for lc in ch.to_lowercase() {
                if count >= MAX_TOKEN_CHARS {
                    truncated = true;
                    break;
                }
                if is_connector(lc) {
                    has_conn = true;
                }
                lower_buf.push(lc);
                count += 1;
            }
            if truncated {
                break;
            }
        }
    }
    if has_sigma {
        lower_buf.clear();
        has_conn = false;
        let mut sigma_count = 0usize;
        // Context-sensitive Greek final sigma requires full-string lowercasing.
        let lowered_full = trimmed.to_lowercase();
        for ch in lowered_full.chars() {
            if sigma_count >= MAX_TOKEN_CHARS {
                *had_long_span = true;
                break;
            }
            if is_connector(ch) {
                has_conn = true;
            }
            lower_buf.push(ch);
            sigma_count += 1;
        }
    } else if truncated {
        *had_long_span = true;
    }

    let lowered = if has_conn {
        lower_buf.trim_matches(is_connector)
    } else {
        lower_buf.as_str()
    };
    if lowered.is_empty() {
        return;
    }
    let lowered_char_count = lowered.chars().count();
    if !has_conn || !lowered.chars().any(is_connector) {
        if lowered_char_count >= 2 && !is_stopword_bytes(lowered.as_bytes()) {
            on_token(lowered.as_bytes());
            *emitted += 1;
        }
        return;
    }
    if lowered_char_count >= 2
        && lowered.chars().any(char::is_alphanumeric)
        && !is_stopword_bytes(lowered.as_bytes())
    {
        on_token(lowered.as_bytes());
        *emitted += 1;
    }
    for part in lowered.split(is_connector) {
        if *emitted >= max_tokens {
            break;
        }
        if part.chars().count() >= 2 && !is_stopword_bytes(part.as_bytes()) {
            on_token(part.as_bytes());
            *emitted += 1;
        }
    }
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn flush_span<F: FnMut(&[u8])>(
    text: &str,
    bytes: &[u8],
    span_start: usize,
    span_end: usize,
    is_ascii_span: bool,
    has_upper: bool,
    has_conn: bool,
    emitted: &mut usize,
    max_tokens: usize,
    lower_buf: &mut String,
    had_long_span: &mut bool,
    on_token: &mut F,
) {
    if is_ascii_span {
        if let Some(span) = bytes.get(span_start..span_end) {
            emit_ascii_span_fast(
                span,
                has_upper,
                has_conn,
                emitted,
                max_tokens,
                had_long_span,
                on_token,
            );
        }
    } else if let Some(span) = text.get(span_start..span_end) {
        emit_non_ascii_span(
            span,
            emitted,
            max_tokens,
            lower_buf,
            had_long_span,
            on_token,
        );
    }
}

fn for_each_token_bytes_with_limit<F: FnMut(&[u8])>(
    text: &str,
    max_chars: usize,
    max_tokens: usize,
    lower_buf: &mut String,
    had_long_span: &mut bool,
    mut on_token: F,
) -> usize {
    if max_tokens == 0 {
        return 0;
    }
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut emitted = 0usize;
    let mut pos = 0usize;
    let mut chars_seen = 0usize;

    while pos < len && chars_seen < max_chars && emitted < max_tokens {
        let Some(&b) = bytes.get(pos) else {
            break;
        };
        let cls = ascii_class(b);
        if cls == 0 {
            pos += 1;
            chars_seen += 1;
            continue;
        }
        // Tight zero-branch fast path for plain lowercase ASCII words/numbers.
        if cls == 1 {
            let span_start = pos;
            pos += 1;
            chars_seen += 1;
            let mut slow = false;
            while pos < len && chars_seen < max_chars {
                let Some(&nb) = bytes.get(pos) else {
                    break;
                };
                let nc = ascii_class(nb);
                if nc == 1 {
                    pos += 1;
                    chars_seen += 1;
                } else if nc == 0 {
                    break;
                } else {
                    slow = true;
                    break;
                }
            }
            if !slow {
                if let Some(span) = bytes.get(span_start..pos) {
                    let tok = if span.len() > MAX_TOKEN_CHARS {
                        *had_long_span = true;
                        span.get(..MAX_TOKEN_CHARS).unwrap_or(span)
                    } else {
                        span
                    };
                    if tok.len() >= 2 && (tok.len() > 7 || !is_stopword_bytes(tok)) {
                        on_token(tok);
                        emitted += 1;
                    }
                }
                if pos < len && chars_seen < max_chars {
                    // Advance past the ASCII delimiter we already classified as 0.
                    pos += 1;
                    chars_seen += 1;
                }
                continue;
            }
            // Fall through into general span scanner starting from `span_start`..`pos`.
            let mut is_ascii_span = true;
            let mut has_upper = false;
            let mut has_conn = false;
            while pos < len && chars_seen < max_chars {
                let Some(&nb) = bytes.get(pos) else {
                    break;
                };
                let nc = ascii_class(nb);
                if nc == 1 {
                    pos += 1;
                    chars_seen += 1;
                } else if nc == 2 {
                    has_upper = true;
                    pos += 1;
                    chars_seen += 1;
                } else if nc == 4 {
                    has_conn = true;
                    pos += 1;
                    chars_seen += 1;
                } else if nc == 0 {
                    break;
                } else {
                    let Some(ch) = text.get(pos..).and_then(|s| s.chars().next()) else {
                        break;
                    };
                    if ch.is_alphanumeric() || is_connector(ch) {
                        is_ascii_span = false;
                        pos += ch.len_utf8();
                        chars_seen += 1;
                    } else {
                        break;
                    }
                }
            }
            flush_span(
                text,
                bytes,
                span_start,
                pos,
                is_ascii_span,
                has_upper,
                has_conn,
                &mut emitted,
                max_tokens,
                lower_buf,
                had_long_span,
                &mut on_token,
            );
            continue;
        }
        // General span starting with uppercase ASCII, connector, or non-ASCII UTF-8.
        let span_start = pos;
        let mut is_ascii_span = true;
        let mut has_upper = false;
        let mut has_conn = false;
        if cls == 2 {
            has_upper = true;
            pos += 1;
            chars_seen += 1;
        } else if cls == 4 {
            has_conn = true;
            pos += 1;
            chars_seen += 1;
        } else {
            let Some(ch) = text.get(pos..).and_then(|s| s.chars().next()) else {
                break;
            };
            pos += ch.len_utf8();
            chars_seen += 1;
            if !(ch.is_alphanumeric() || is_connector(ch)) {
                continue;
            }
            is_ascii_span = false;
        }
        while pos < len && chars_seen < max_chars {
            let Some(&nb) = bytes.get(pos) else {
                break;
            };
            let nc = ascii_class(nb);
            if nc == 1 {
                pos += 1;
                chars_seen += 1;
            } else if nc == 2 {
                has_upper = true;
                pos += 1;
                chars_seen += 1;
            } else if nc == 4 {
                has_conn = true;
                pos += 1;
                chars_seen += 1;
            } else if nc == 0 {
                break;
            } else {
                let Some(ch) = text.get(pos..).and_then(|s| s.chars().next()) else {
                    break;
                };
                if ch.is_alphanumeric() || is_connector(ch) {
                    is_ascii_span = false;
                    pos += ch.len_utf8();
                    chars_seen += 1;
                } else {
                    break;
                }
            }
        }
        flush_span(
            text,
            bytes,
            span_start,
            pos,
            is_ascii_span,
            has_upper,
            has_conn,
            &mut emitted,
            max_tokens,
            lower_buf,
            had_long_span,
            &mut on_token,
        );
    }
    emitted
}

fn for_each_filename_token_bytes<F: FnMut(&[u8])>(
    file: &str,
    lower_buf: &mut String,
    mut on_token: F,
) {
    let mut ignored = false;
    for_each_token_bytes_with_limit(file, 512, 128, lower_buf, &mut ignored, &mut on_token);
    if let Some(stem) = stem_of(file) {
        for_each_token_bytes_with_limit(stem, 512, 128, lower_buf, &mut ignored, &mut on_token);
    }
}

/// Linear-time, ReDoS-free tokenizer preserving compound code/ID tokens (`ERR_EPIPE_7741`,
/// `SKU-9942-B`, `v2.4.1`, `foo_bar`) alongside their sub-parts and normal lowercase words.
pub fn tokenize_with_limit(text: &str, max_chars: usize, max_tokens: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut lower_buf = String::new();
    let mut ignored = false;
    for_each_token_bytes_with_limit(
        text,
        max_chars,
        max_tokens,
        &mut lower_buf,
        &mut ignored,
        |tok| {
            if let Ok(s) = std::str::from_utf8(tok) {
                out.push(s.to_owned());
            }
        },
    );
    out
}

/// Tokenize arbitrary text with standard document limits.
pub fn tokenize(text: &str) -> Vec<String> {
    tokenize_with_limit(text, MAX_DOC_CHARS, MAX_DOC_TOKENS)
}

/// Strip a trailing file extension (`.md`, `.yaml`, `.rs`, etc.) when it is 1..=10 ASCII
/// alphanumerics and not purely numeric (so `release-v2.4.1` keeps `.1`).
fn stem_of(file: &str) -> Option<&str> {
    let base_start = file.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let base = file.get(base_start..)?;
    let dot_rel = base.rfind('.')?;
    if dot_rel == 0 {
        return None;
    }
    let ext = base.get(dot_rel + 1..)?;
    if (1..=10).contains(&ext.len())
        && ext.bytes().all(|b| b.is_ascii_alphanumeric())
        && !ext.bytes().all(|b| b.is_ascii_digit())
    {
        file.get(..base_start + dot_rel)
    } else {
        None
    }
}

/// Tokenize a project file name, including both the full path/name and its extensionless stem so
/// filenames like `SKU-9942-B.md` match exact identifier token `sku-9942-b`.
pub fn tokenize_filename(file: &str) -> HashSet<String> {
    let mut set: HashSet<String> = tokenize_with_limit(file, 512, 128).into_iter().collect();
    if let Some(stem) = stem_of(file) {
        for tok in tokenize_with_limit(stem, 512, 128) {
            set.insert(tok);
        }
    }
    set
}

/// Deduplicated query terms in first-seen order, capped at [`MAX_QUERY_TOKENS`].
pub fn query_terms(query: &str) -> Vec<String> {
    let raw = tokenize_with_limit(query, MAX_QUERY_CHARS, MAX_RAW_QUERY_TOKENS);
    let mut seen = HashSet::new();
    let mut unique = Vec::new();
    for tok in raw {
        if seen.insert(tok.clone()) {
            unique.push(tok);
            if unique.len() >= MAX_QUERY_TOKENS {
                break;
            }
        }
    }
    unique
}

fn normalize_ws_lower_into(text: &str, max_chars: usize, out: &mut String) {
    out.clear();
    if text.is_ascii() {
        let bytes = text.as_bytes();
        let limit = bytes.len().min(max_chars);
        let slice = bytes.get(..limit).unwrap_or(bytes);
        let mut prev_ws = true;
        for &b in slice {
            if b.is_ascii_whitespace() {
                if !prev_ws {
                    out.push(' ');
                    prev_ws = true;
                }
            } else {
                out.push(b.to_ascii_lowercase() as char);
                prev_ws = false;
            }
        }
        if out.ends_with(' ') {
            out.pop();
        }
        return;
    }
    let mut prev_ws = true;
    for ch in text.chars().take(max_chars) {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_ws = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
}

#[cfg(test)]
fn normalize_ws_lower(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    normalize_ws_lower_into(text, max_chars, &mut out);
    out
}

fn contains_whole_phrase(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let mut offset = 0usize;
    while let Some(rest) = haystack.get(offset..) {
        let Some(rel) = rest.find(needle) else {
            return false;
        };
        let start = offset + rel;
        let end = start + needle.len();
        let before_ok = haystack
            .get(..start)
            .and_then(|s| s.chars().next_back())
            .is_none_or(|c| !c.is_alphanumeric());
        let after_ok = haystack
            .get(end..)
            .and_then(|s| s.chars().next())
            .is_none_or(|c| !c.is_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        let step = rest
            .get(rel..)
            .and_then(|s| s.chars().next())
            .map_or(1, char::len_utf8);
        offset = start + step;
    }
    false
}

/// One live current-version text chunk fed into lexical scoring.
#[derive(Clone, Copy, Debug)]
pub struct Doc<'a> {
    pub id: i64,
    pub file: &'a str,
    pub body: &'a str,
}

/// One dense-vector hit entering RRF fusion.
#[derive(Clone, Debug, PartialEq)]
pub struct DenseHit {
    pub id: i64,
    pub file: String,
    pub body: String,
    pub score: f64,
}

/// One lexical hit entering RRF fusion (`score > 0.0` always).
#[derive(Clone, Debug, PartialEq)]
pub struct LexicalHit {
    pub id: i64,
    pub file: String,
    pub body: String,
    pub score: f64,
    pub exact_ident: bool,
    pub multi_term: bool,
}

#[inline]
fn lookup_q_term(
    tok: &[u8],
    q_first_byte: &[u64; 256],
    q_len_mask: u64,
    q_bytes: &[&[u8]; MAX_QUERY_TOKENS],
) -> Option<usize> {
    let first = *tok.first()?;
    let mut cand = *q_first_byte.get(first as usize)?;
    if cand == 0 {
        return None;
    }
    if (q_len_mask & (1u64 << tok.len().min(63))) == 0 {
        return None;
    }
    while cand != 0 {
        let idx = cand.trailing_zeros() as usize;
        if q_bytes.get(idx).is_some_and(|&qb| qb == tok) {
            return Some(idx);
        }
        cand &= cand - 1;
    }
    None
}

/// Score live current-version chunks with Okapi BM25 + exact-identifier + exact-phrase + filename
/// exact-token boosts. Returns at most `limit` chunks strictly having `score > 0.0`, ordered by
/// `score DESC, id ASC`.
struct DocMatch {
    doc_idx: usize,
    dl: u32,
    tf_start: u32,
    tf_len: u8,
    had_long_span: bool,
    body_mask: u64,
    file_mask: u64,
}

const _: () = assert!(MAX_QUERY_TOKENS <= 64);

pub fn score_lexical(query: &str, docs: &[Doc<'_>], limit: usize) -> Vec<LexicalHit> {
    if docs.is_empty() || limit == 0 {
        return Vec::new();
    }
    let mut q_lower_buf = String::with_capacity(MAX_TOKEN_CHARS);
    let mut q_had_long_span = false;
    let mut q_raw_count = 0usize;
    let mut q_terms: Vec<String> = Vec::new();
    let mut q_seen: HashSet<String> = HashSet::new();
    for_each_token_bytes_with_limit(
        query,
        MAX_QUERY_CHARS,
        MAX_RAW_QUERY_TOKENS,
        &mut q_lower_buf,
        &mut q_had_long_span,
        |tok| {
            q_raw_count += 1;
            if q_terms.len() < MAX_QUERY_TOKENS {
                if let Ok(s) = std::str::from_utf8(tok) {
                    if !q_seen.contains(s) {
                        let owned = s.to_owned();
                        q_seen.insert(owned.clone());
                        q_terms.push(owned);
                    }
                }
            }
        },
    );
    if q_terms.is_empty() {
        return Vec::new();
    }
    let q_count = q_terms.len();
    let mut q_bytes: [&[u8]; MAX_QUERY_TOKENS] = [&[]; MAX_QUERY_TOKENS];
    let mut q_first_byte = [0u64; 256];
    let mut q_len_mask = 0u64;
    let mut q_ident_mask = 0u64;
    let mut q_no_conn_mask = 0u64;
    for (idx, qt) in q_terms.iter().enumerate() {
        let qb = qt.as_bytes();
        if let Some(slot) = q_bytes.get_mut(idx) {
            *slot = qb;
        }
        if let Some(&first) = qb.first() {
            if let Some(mask) = q_first_byte.get_mut(first as usize) {
                *mask |= 1u64 << idx;
            }
        }
        q_len_mask |= 1u64 << qb.len().min(63);
        if is_identifier_token(qt) {
            q_ident_mask |= 1u64 << idx;
        }
        if !qt.chars().any(is_connector) {
            q_no_conn_mask |= 1u64 << idx;
        }
    }
    let mut q_phrase = String::new();
    normalize_ws_lower_into(query, MAX_QUERY_CHARS, &mut q_phrase);
    let phrase_active = q_count >= 2 && q_phrase.contains(' ') && q_phrase.chars().count() >= 4;
    let phrase_req_mask = if phrase_active
        && q_raw_count < MAX_RAW_QUERY_TOKENS
        && q_count < MAX_QUERY_TOKENS
        && !q_had_long_span
    {
        q_no_conn_mask
    } else {
        0u64
    };

    let mut lower_buf = String::with_capacity(MAX_TOKEN_CHARS);
    let mut doc_tf = [0u32; MAX_QUERY_TOKENS];
    let mut df = [0usize; MAX_QUERY_TOKENS];
    let mut tf_arena: Vec<(u8, u32)> = Vec::new();
    let mut matches: Vec<DocMatch> = Vec::new();
    let mut total_dl: usize = 0;

    for (doc_idx, doc) in docs.iter().enumerate() {
        let mut body_mask = 0u64;
        let mut had_long_span = false;
        let dl = for_each_token_bytes_with_limit(
            doc.body,
            MAX_DOC_CHARS,
            MAX_DOC_TOKENS,
            &mut lower_buf,
            &mut had_long_span,
            |tok| {
                if let Some(idx) = lookup_q_term(tok, &q_first_byte, q_len_mask, &q_bytes) {
                    body_mask |= 1u64 << idx;
                    if let Some(c) = doc_tf.get_mut(idx) {
                        *c += 1;
                    }
                }
            },
        );
        total_dl = total_dl.saturating_add(dl);

        let mut file_mask = 0u64;
        for_each_filename_token_bytes(doc.file, &mut lower_buf, |tok| {
            if let Some(idx) = lookup_q_term(tok, &q_first_byte, q_len_mask, &q_bytes) {
                file_mask |= 1u64 << idx;
            }
        });

        let mut any_mask = body_mask | file_mask;
        if any_mask == 0 {
            continue;
        }
        while any_mask != 0 {
            let idx = any_mask.trailing_zeros() as usize;
            if let Some(c) = df.get_mut(idx) {
                *c += 1;
            }
            any_mask &= any_mask - 1;
        }

        let tf_start = tf_arena.len() as u32;
        let mut tf_len = 0u8;
        let mut bm = body_mask;
        while bm != 0 {
            let idx = bm.trailing_zeros() as usize;
            let Some(slot) = doc_tf.get_mut(idx) else {
                bm &= bm - 1;
                continue;
            };
            let tf = *slot;
            *slot = 0;
            tf_arena.push((idx as u8, tf));
            tf_len += 1;
            bm &= bm - 1;
        }

        matches.push(DocMatch {
            doc_idx,
            dl: dl as u32,
            tf_start,
            tf_len,
            had_long_span,
            body_mask,
            file_mask,
        });
    }

    if matches.is_empty() {
        return Vec::new();
    }

    let n = docs.len() as f64;
    let avg_dl = (total_dl as f64 / n).max(1.0);
    let mut idf_by_term = [0.0_f64; MAX_QUERY_TOKENS];
    for (idf, &doc_freq) in idf_by_term.iter_mut().zip(df.iter()).take(q_count) {
        let df_f = doc_freq as f64;
        *idf = ((n - df_f + 0.5) / (df_f + 0.5) + 1.0).ln();
    }

    let mut norm_buf = String::new();
    let mut ranked: Vec<(f64, i64, usize, bool, bool)> = Vec::with_capacity(matches.len());
    for m in &matches {
        let Some(doc) = docs.get(m.doc_idx) else {
            continue;
        };
        let tf_start = m.tf_start as usize;
        let Some(tf_slice) = tf_arena.get(tf_start..tf_start + m.tf_len as usize) else {
            continue;
        };
        for &(idx, tf) in tf_slice {
            if let Some(slot) = doc_tf.get_mut(idx as usize) {
                *slot = tf;
            }
        }

        let dl_f = m.dl as f64;
        let denom_base = BM25_K1 * (1.0 - BM25_B + BM25_B * dl_f / avg_dl);
        let mut bm25_body = 0.0_f64;
        let mut file_boost = 0.0_f64;
        let mut ident_boost = 0.0_f64;
        let mut exact_ident = false;
        let mut matched_terms: usize = 0;

        for (idx, (&idf, &tf_u32)) in idf_by_term
            .iter()
            .zip(doc_tf.iter())
            .take(q_count)
            .enumerate()
        {
            let bit = 1u64 << idx;
            let tf = tf_u32 as f64;
            let in_file = (m.file_mask & bit) != 0;
            let is_ident = (q_ident_mask & bit) != 0;
            if tf > 0.0 || in_file {
                matched_terms += 1;
            }
            if tf > 0.0 {
                bm25_body += idf * ((tf * (BM25_K1 + 1.0)) / (tf + denom_base));
            }
            if in_file {
                file_boost += idf * if is_ident { 1.5 } else { 0.8 };
            }
            if is_ident && (tf > 0.0 || in_file) {
                ident_boost += 2.0 * idf;
                exact_ident = true;
            }
        }

        for &(idx, _) in tf_slice {
            if let Some(slot) = doc_tf.get_mut(idx as usize) {
                *slot = 0;
            }
        }

        let exact_phrase = if phrase_active {
            let can_skip = phrase_req_mask != 0
                && (m.dl as usize) < MAX_DOC_TOKENS
                && !m.had_long_span
                && (m.body_mask & phrase_req_mask) != phrase_req_mask;
            if can_skip {
                false
            } else {
                normalize_ws_lower_into(doc.body, MAX_DOC_CHARS, &mut norm_buf);
                contains_whole_phrase(&norm_buf, &q_phrase)
            }
        } else {
            false
        };
        let phrase_boost = if exact_phrase { 2.0 } else { 0.0 };

        let total = bm25_body + file_boost + ident_boost + phrase_boost;
        if total.is_finite() && total > 0.0 {
            ranked.push((
                total,
                doc.id,
                m.doc_idx,
                exact_ident || exact_phrase,
                matched_terms >= 2,
            ));
        }
    }

    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    ranked.truncate(limit);
    let mut scored = Vec::with_capacity(ranked.len());
    for (score, id, doc_idx, exact_ident, multi_term) in ranked {
        if let Some(doc) = docs.get(doc_idx) {
            scored.push(LexicalHit {
                id,
                file: doc.file.to_owned(),
                body: doc.body.to_owned(),
                score,
                exact_ident,
                multi_term,
            });
        }
    }
    scored
}

struct FusedEntry {
    id: i64,
    file: String,
    body: String,
    rrf_raw: f64,
    exact_ident: bool,
    vec_rank: usize,
    lex_rank: usize,
}

/// Deterministic Reciprocal Rank Fusion (`k = 60`) over a dense vector list and a lexical BM25
/// list, returning up to `pool` hits with scores normalized into `(0.0, 1.0]` and rounded to 3
/// decimals.
pub fn fuse_rrf(dense: &[DenseHit], lexical: &[LexicalHit], pool: usize) -> Vec<Hit> {
    if pool == 0 || (dense.is_empty() && lexical.is_empty()) {
        return Vec::new();
    }
    let mut entries: HashMap<i64, FusedEntry> =
        HashMap::with_capacity(dense.len().saturating_add(lexical.len()));

    for (idx, h) in dense.iter().enumerate() {
        let rank = idx + 1;
        let contrib = RRF_W_VEC / (RRF_K + rank as f64);
        entries
            .entry(h.id)
            .and_modify(|e| {
                if e.vec_rank == usize::MAX {
                    e.vec_rank = rank;
                    e.rrf_raw += contrib;
                }
            })
            .or_insert_with(|| FusedEntry {
                id: h.id,
                file: h.file.clone(),
                body: h.body.clone(),
                rrf_raw: contrib,
                exact_ident: false,
                vec_rank: rank,
                lex_rank: usize::MAX,
            });
    }

    for (idx, h) in lexical.iter().enumerate() {
        let rank = idx + 1;
        let lex_weight = if h.exact_ident {
            RRF_W_LEX + RRF_W_IDENT
        } else if h.multi_term {
            RRF_W_LEX + RRF_W_MULTI
        } else {
            RRF_W_LEX
        };
        let contrib = lex_weight / (RRF_K + rank as f64);
        entries
            .entry(h.id)
            .and_modify(|e| {
                if e.lex_rank == usize::MAX {
                    e.lex_rank = rank;
                    e.rrf_raw += contrib;
                    e.exact_ident = e.exact_ident || h.exact_ident;
                }
            })
            .or_insert_with(|| FusedEntry {
                id: h.id,
                file: h.file.clone(),
                body: h.body.clone(),
                rrf_raw: contrib,
                exact_ident: h.exact_ident,
                vec_rank: usize::MAX,
                lex_rank: rank,
            });
    }

    let mut ranked: Vec<FusedEntry> = entries.into_values().collect();
    ranked.sort_by(|a, b| {
        b.rrf_raw
            .total_cmp(&a.rrf_raw)
            .then_with(|| b.exact_ident.cmp(&a.exact_ident))
            .then_with(|| a.vec_rank.cmp(&b.vec_rank))
            .then_with(|| a.lex_rank.cmp(&b.lex_rank))
            .then_with(|| a.id.cmp(&b.id))
    });
    ranked.truncate(pool);

    let rrf_max = (RRF_W_VEC + RRF_W_LEX + RRF_W_IDENT) / (RRF_K + 1.0);
    ranked
        .into_iter()
        .map(|e| {
            let norm = (e.rrf_raw / rrf_max).clamp(0.0, 1.0);
            Hit {
                file: e.file,
                body: e.body,
                score: round3(norm),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizer_preserves_identifiers_and_parts() {
        assert_eq!(
            tokenize("Check ERR_EPIPE_7741 and SKU-9942-B on v2.4.1"),
            vec![
                "check",
                "err_epipe_7741",
                "err",
                "epipe",
                "7741",
                "sku-9942-b",
                "sku",
                "9942",
                "v2.4.1",
                "v2"
            ]
        );
        assert_eq!(tokenize("foo_bar"), vec!["foo_bar", "foo", "bar"]);
        assert!(tokenize("!!! --- ___ ...   ").is_empty());
        assert!(tokenize("the and or of in on").is_empty());
        assert_eq!(tokenize("café über"), vec!["café", "über"]);
    }

    #[test]
    fn filename_tokenization_includes_stem() {
        let toks = tokenize_filename("specs/SKU-9942-B.md");
        assert!(toks.contains("sku-9942-b.md"));
        assert!(toks.contains("sku-9942-b"));
        assert!(toks.contains("sku"));
        assert!(toks.contains("9942"));
        assert!(toks.contains("specs"));
        // Numeric suffix is not stripped as an extension.
        let ver = tokenize_filename("release-v2.4.1");
        assert!(ver.contains("release-v2.4.1"));
        assert!(!ver.contains("release-v2.4"));
    }

    #[test]
    fn degenerate_queries_are_safe_and_empty() {
        let docs = [Doc {
            id: 1,
            file: "a.md",
            body: "hello world ERR_EPIPE_7741",
        }];
        for q in ["", "   \n\t ", "!!!???...", "the and is of"] {
            assert!(score_lexical(q, &docs, 10).is_empty(), "query {q:?}");
        }
        let huge = "?!@# ".repeat(50_000);
        assert!(score_lexical(&huge, &docs, 10).is_empty());
    }

    #[test]
    fn rrf_rescues_exact_identifier_and_preserves_semantic_order() {
        let dense = vec![
            DenseHit {
                id: 10,
                file: "distractor.md".into(),
                body: "generic networking notes".into(),
                score: 0.72,
            },
            DenseHit {
                id: 11,
                file: "other.md".into(),
                body: "another generic doc".into(),
                score: 0.51,
            },
        ];
        let lexical = vec![LexicalHit {
            id: 20,
            file: "errors.md".into(),
            body: "Error ERR_EPIPE_7741 occurs when pipe closes".into(),
            score: 8.5,
            exact_ident: true,
            multi_term: false,
        }];
        let fused = fuse_rrf(&dense, &lexical, 6);
        assert_eq!(fused.first().map(|h| h.file.as_str()), Some("errors.md"));
        assert!(fused.iter().all(|h| h.score > 0.0 && h.score <= 1.0));
    }

    #[test]
    fn stopwords_list_is_strictly_sorted_for_binary_search() {
        assert!(
            STOPWORDS.windows(2).all(|w| matches!(w, [a, b] if a < b)),
            "STOPWORDS must be strictly sorted without duplicates"
        );
        for w in ["after", "under", "without", "would", "already", "never"] {
            assert!(is_stopword(w), "expected {w:?} to be a stopword");
        }
    }

    #[test]
    fn unicode_char_classes_preserve_indic_marks_and_match_white_space() {
        // Devanagari U+093E (Other_Alphabetic) stays joined inside the word.
        assert_eq!(tokenize("काम"), vec!["काम"]);
        // Circled letters (Other_Alphabetic) stay intact and lowercase cleanly.
        assert_eq!(tokenize("ⒶⒷ"), vec!["ⓐⓑ"]);
        // U+0085 (NEL) is Unicode White_Space, U+FEFF (BOM) is not.
        assert_eq!(normalize_ws_lower("foo\u{0085}bar", 64), "foo bar");
        assert_eq!(normalize_ws_lower("foo\u{FEFF}bar", 64), "foo\u{FEFF}bar");
        assert!(contains_whole_phrase(
            &normalize_ws_lower("\u{FEFF}silent\u{0085}fallback to legacy cipher", 64),
            "silent fallback to legacy cipher"
        ));
        assert!(!contains_whole_phrase(
            &normalize_ws_lower("silent\u{FEFF}fallback to legacy cipher", 64),
            "silent fallback to legacy cipher"
        ));
    }

    #[test]
    fn single_incidental_word_never_outranks_dense_top6() {
        let dense: Vec<DenseHit> = (1..=6)
            .map(|i| DenseHit {
                id: i,
                file: format!("dense-{i}.md"),
                body: format!("semantic topic match {i}"),
                score: 0.90 - (i as f64) * 0.02,
            })
            .collect();
        let lexical = vec![LexicalHit {
            id: 99,
            file: "incidental.md".into(),
            body: "unrelated doc mentioning load once".into(),
            score: 3.2,
            exact_ident: false,
            multi_term: false,
        }];
        let fused = fuse_rrf(&dense, &lexical, 6);
        assert_eq!(
            fused.iter().map(|h| h.file.as_str()).collect::<Vec<_>>(),
            vec![
                "dense-1.md",
                "dense-2.md",
                "dense-3.md",
                "dense-4.md",
                "dense-5.md",
                "dense-6.md"
            ]
        );
    }

    #[test]
    fn is_stopword_fast_matches_binary_search() {
        for &w in STOPWORDS {
            assert_eq!(
                is_stopword(w),
                STOPWORDS.binary_search(&w).is_ok(),
                "stopword mismatch for {w:?}"
            );
            assert!(is_stopword(w), "expected {w:?} to match");
        }
        for edge in [
            "",
            "aa",
            "ab",
            "alreadyx",
            "THE",
            "thee",
            "withoutx",
            "withheld",
            "betweenness",
            "z",
            "123",
            "café",
            "a_b",
        ] {
            assert_eq!(
                is_stopword(edge),
                STOPWORDS.binary_search(&edge).is_ok(),
                "edge mismatch for {edge:?}"
            );
        }
    }

    #[test]
    fn phrase_req_mask_preserves_connector_edge_case() {
        // Query "a_b foo" has terms ["a_b", "foo"]; only "foo" is connector-free.
        // Doc "x_a_b foo" does not contain token "a_b" (it emits "x_a_b" and "foo"),
        // yet contains the exact whole phrase "a_b foo" because '_' is non-alphanumeric.
        let docs = [Doc {
            id: 1,
            file: "note.md",
            body: "x_a_b foo",
        }];
        let hits = score_lexical("a_b foo", &docs, 5);
        assert_eq!(hits.len(), 1);
        assert!(
            hits.first().is_some_and(|h| h.exact_ident),
            "expected exact_phrase to set exact_ident=true for x_a_b foo matching a_b foo"
        );
        // Verify phrase_boost (+2.0) was actually applied (BM25 + phrase_boost > 2.0).
        assert!(hits.first().is_some_and(|h| h.score > 2.0));
    }

    #[test]
    fn phrase_req_mask_skips_safely_when_long_connector_span_truncates_term() {
        let body = format!("{}_foo bar", "x".repeat(62));
        let docs = [Doc {
            id: 1,
            file: "long.md",
            body: &body,
        }];
        let hits = score_lexical("foo bar", &docs, 5);
        assert_eq!(hits.len(), 1);
        assert!(
            hits.first().is_some_and(|h| h.exact_ident),
            "long connector span must disable phrase skip so exact_phrase still matches"
        );
        assert!(hits.first().is_some_and(|h| h.score > 2.0));
    }

    #[test]
    fn non_ascii_truncated_connector_trim_single_char_not_emitted() {
        let s = format!("é{}b", "_".repeat(63));
        let tokens = tokenize_with_limit(&s, MAX_DOC_CHARS, MAX_DOC_TOKENS);
        assert!(
            tokens.is_empty(),
            "expected empty token list after truncating and trimming connectors, got {tokens:?}"
        );
    }

    #[test]
    fn non_ascii_sigma_plus_expanding_casefold_marks_long_span() {
        // 1 Σ + 33 İ = 34 input chars (<= 64), lowercased to 67 chars (> 64).
        let span = format!("Σ{}", "İ".repeat(33));
        assert!(span.chars().count() <= MAX_TOKEN_CHARS);
        assert!(span.to_lowercase().chars().count() > MAX_TOKEN_CHARS);
        let mut emitted = 0usize;
        let mut lower_buf = String::new();
        let mut had_long_span = false;
        let mut out = Vec::new();
        emit_non_ascii_span(
            &span,
            &mut emitted,
            MAX_DOC_TOKENS,
            &mut lower_buf,
            &mut had_long_span,
            &mut |tok| out.push(tok.to_vec()),
        );
        assert!(
            had_long_span,
            "expanding Unicode casefold with final sigma must mark had_long_span=true"
        );
        assert_eq!(out.len(), 1);

        let body = format!("{span}_foo bar");
        let docs = [Doc {
            id: 1,
            file: "sigma-expand.md",
            body: &body,
        }];
        let hits = score_lexical("foo bar", &docs, 5);
        assert_eq!(hits.len(), 1);
        assert!(
            hits.first().is_some_and(|h| h.exact_ident),
            "long sigma+expanding casefold span must disable phrase skip so exact_phrase still matches"
        );
        assert!(hits.first().is_some_and(|h| h.score > 2.0));
    }
}
