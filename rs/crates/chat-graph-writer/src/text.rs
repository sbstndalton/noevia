//! Noevia-owned block text.
//!
//! Every owned block is `- <first line>`, then `  noevia-owned:: <key>`, then the remaining lines
//! indented two spaces. A text line that could start a block (`- `, `* `, `+ `, `#`) or read as a
//! property (`key::`) gets a backslash that markdown renders away, so message text can never
//! forge a block, a child block, a property or an ownership mark.

use crate::doc::OWNED_PROP;

/// Longest message text kept; the rest is cut on a character boundary and marked.
pub const MAX_MESSAGE_BYTES: usize = 32 * 1024;
const TRUNCATED_MARK: &str = "*[message truncated]*";

fn defang(line: &str) -> String {
    let body = line.trim_start();
    let lead = line.get(..line.len() - body.len()).unwrap_or("");
    let block_like = body.starts_with('#')
        || matches!(body, "-" | "*" | "+")
        || body.starts_with("- ")
        || body.starts_with("* ")
        || body.starts_with("+ ");
    if block_like {
        return format!("{lead}\\{body}");
    }
    if body.contains("::") {
        return format!("{lead}{}", body.replace("::", ":\\:"));
    }
    line.to_string()
}

/// Normalise newlines, drop control characters (tab kept) and cut to `max` bytes.
fn clean(text: &str, max: usize) -> (String, bool) {
    let mut out = String::with_capacity(text.len().min(max + 4));
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let c = match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    continue;
                }
                '\n'
            }
            '\n' | '\t' => c,
            c if c.is_control() => continue,
            c => c,
        };
        if out.len() + c.len_utf8() > max {
            return (out, true);
        }
        out.push(c);
    }
    (out, false)
}

/// An owned block: `head` (already safe) followed by `body` text lines.
fn owned_block(key: &str, head: &str, body: &str, body_cut: bool) -> String {
    let mut fences = 0usize;
    let mut lines = body.split('\n').peekable();
    let mut out = format!("- {head}");
    // The first body line shares the head line (unless it opens a code fence, which must start
    // its own line); the ownership mark follows the head line directly.
    if let Some(first) = lines.next_if(|f| !f.trim_start().starts_with("```")) {
        let first = defang(first.trim_end());
        if !first.is_empty() {
            out.push(' ');
            out.push_str(&first);
        }
    }
    out.push_str(&format!("\n  {OWNED_PROP}:: {key}\n"));
    for line in lines {
        if line.trim_start().starts_with("```") {
            fences += 1;
        }
        let line = defang(line.trim_end());
        if line.is_empty() {
            out.push('\n');
        } else {
            out.push_str("  ");
            out.push_str(&line);
            out.push('\n');
        }
    }
    if fences % 2 == 1 {
        // An unclosed fence would swallow every later block.
        out.push_str("  ```\n");
    }
    if body_cut {
        out.push_str("  ");
        out.push_str(TRUNCATED_MARK);
        out.push('\n');
    }
    out
}

/// The block for one chat message: `- **role**: text`.
pub(crate) fn message_block(key: &str, role: &str, text: &str) -> String {
    let (text, cut) = clean(text, MAX_MESSAGE_BYTES);
    owned_block(key, &format!("**{}**:", role_label(role)), &text, cut)
}

/// A `- [[page]]` link block. `name` must already be a clean page name.
pub(crate) fn link_block(key: &str, name: &str) -> String {
    format!("- [[{name}]]\n  {OWNED_PROP}:: {key}\n")
}

/// The marker block that stands in for entries cut at the page size limit.
pub(crate) fn omitted_block(key: &str, n: usize) -> String {
    format!("- *[{n} further entries omitted: page size limit]*\n  {OWNED_PROP}:: {key}\n")
}

/// Role label: `[a-z0-9_-]`, at most 32 bytes, `message` when nothing is left.
pub(crate) fn role_label(role: &str) -> String {
    let r: String = role
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(32)
        .collect::<String>()
        .to_ascii_lowercase();
    if r.is_empty() {
        "message".into()
    } else {
        r
    }
}
