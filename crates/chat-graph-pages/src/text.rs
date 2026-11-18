//! Message text inside one outline block.
//!
//! Every line after the first is indented two spaces so it stays inside its block. A line that
//! could start a block (`- `, `* `, `+ `, `#`) or a property (`key::`) is defanged with a
//! backslash that markdown renders away, so a message can never forge blocks or properties.

/// Longest message text kept; the rest is cut on a character boundary and marked.
pub const MAX_MESSAGE_BYTES: usize = 32 * 1024;
pub(crate) const TRUNCATED_MARK: &str = "  *[message truncated]*";

fn defang(line: &str) -> String {
    let body = line.trim_start();
    let lead = &line[..line.len() - body.len()];
    let first = body.split_whitespace().next().unwrap_or("");
    let block_like = matches!(body.as_bytes().first(), Some(b'#'))
        || body == "-"
        || body == "*"
        || body == "+"
        || body.starts_with("- ")
        || body.starts_with("* ")
        || body.starts_with("+ ");
    if block_like {
        return format!("{lead}\\{body}");
    }
    if first.contains("::") {
        // `key:: v` -> `key:\: v`: no longer a property, same text once rendered.
        return format!("{lead}{}", body.replacen("::", ":\\:", 1));
    }
    line.to_string()
}

/// Normalise newlines, drop control characters (tab kept) and cut to the cap.
fn clean(text: &str) -> (String, bool) {
    let mut out = String::with_capacity(text.len().min(MAX_MESSAGE_BYTES + 4));
    let mut chars = text.chars().peekable();
    let mut cut = false;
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
        if out.len() + c.len_utf8() > MAX_MESSAGE_BYTES {
            cut = true;
            break;
        }
        out.push(c);
    }
    (out, cut)
}

/// The block for one message: `- **role**: text`, continuation lines indented.
pub(crate) fn message_block(role: &str, text: &str) -> String {
    let (text, cut) = clean(text);
    let mut out = format!("- **{role}**:");
    let mut fences = 0usize;
    for (i, line) in text.split('\n').enumerate() {
        if line.trim_start().starts_with("```") {
            fences += 1;
        }
        let line = defang(line.trim_end());
        if i == 0 {
            if !line.is_empty() {
                out.push(' ');
                out.push_str(&line);
            }
        } else {
            out.push('\n');
            if !line.is_empty() {
                out.push_str("  ");
                out.push_str(&line);
            }
        }
    }
    if fences % 2 == 1 {
        // An unclosed fence would swallow every later block.
        out.push_str("\n  ```");
    }
    if cut {
        out.push('\n');
        out.push_str(TRUNCATED_MARK);
    }
    out.push('\n');
    out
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
