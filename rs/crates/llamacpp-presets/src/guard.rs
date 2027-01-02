//! A structural guard for a llama.cpp router `models.ini`, the same rules as `deploy/tools/check-models-ini.py`
//! (keep them in step): no duplicate section, no duplicate key inside a section (a key's aliases count as the same key:
//! `c`, `ctx-size`, `LLAMA_ARG_CTX_SIZE`), no malformed line, no key outside a section (one `version = <digits>` line before
//! the first section aside), no section name or key outside its character set, no control character. An empty value (`cache-ram =`, "inherit") is allowed.
//! Unknown keys are allowed (the router passes any llama.cpp flag through), and the writers' own value rules
//! ([`crate::valid`]) are not applied: real files use flag values those rules do not allow (`split-mode = tensor`).
//! Every writer checks the text it is about to write, and every reload checks the file it is about to make the router read.
use crate::FIELDS;

/// One problem: the 1-based line and what is wrong. Never carries a value from the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub line: usize,
    pub what: String,
}

fn section_ok(name: &str) -> bool {
    (1..=200).contains(&name.len())
        && name.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b':' | b'*' | b'-')
        })
}

fn key_ok(key: &str) -> bool {
    (1..=120).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// The canonical spelling of a key: the option's name when `key` is one of its aliases, else `key`.
fn fold(key: &str) -> &str {
    // `m` is the readers' short spelling of `model` (which the value allowlist does not list).
    if key == "m" {
        return "model";
    }
    FIELDS
        .iter()
        .find(|f| f.name == key || f.aliases.contains(&key))
        .map_or(key, |f| f.name)
}

/// Canonical name of a strictly forbidden disk-cache / slot-save key (`--cache-disk`, `-cdisk`,
/// `LLAMA_ARG_CACHE_DISK`, `--slot-save-path`, `LLAMA_ARG_SLOT_SAVE_PATH`, including `env.`
/// prefixed spellings, case-insensitive). These flags bypass `X-Noevia-No-Persist` and must never
/// appear in `models.ini`.
pub fn banned_disk_cache_key(key: &str) -> Option<&'static str> {
    let stripped = key.trim().trim_start_matches('-');
    let without_env = stripped
        .get(..4)
        .filter(|p| p.eq_ignore_ascii_case("env."))
        .and_then(|_| stripped.get(4..))
        .unwrap_or(stripped);
    let norm = without_env.trim_start_matches('-');
    if norm.eq_ignore_ascii_case("cache-disk")
        || norm.eq_ignore_ascii_case("cdisk")
        || norm.eq_ignore_ascii_case("llama_arg_cache_disk")
    {
        Some("cache-disk")
    } else if norm.eq_ignore_ascii_case("slot-save-path")
        || norm.eq_ignore_ascii_case("llama_arg_slot_save_path")
    {
        Some("slot-save-path")
    } else {
        None
    }
}

/// The problems of one `models.ini` text, in line order; empty when it passes.
pub fn check(text: &str) -> Vec<Problem> {
    let mut out = Vec::new();
    let mut sections: Vec<(String, usize)> = Vec::new();
    let mut keys: Vec<(String, usize)> = Vec::new();
    let mut in_section = false;
    let mut seen_version = false;
    for (i, raw) in text.split('\n').enumerate() {
        let n = i + 1;
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let mut p = |what: String| out.push(Problem { line: n, what });
        if line
            .chars()
            .any(|c| (c < ' ' && c != '\t') || ('\x7f'..='\u{9f}').contains(&c) || c == '\u{feff}')
        {
            p("control character".to_owned());
            continue;
        }
        let s = line.trim();
        if s.is_empty() || s.starts_with('#') || s.starts_with(';') {
            continue;
        }
        if let Some(rest) = s.strip_prefix('[') {
            // `[name]`, then optionally a `#`/`;` comment (the editors accept one).
            let Some((name, tail)) = rest.split_once(']') else {
                p("unterminated section header".to_owned());
                in_section = false;
                continue;
            };
            let tail = tail.trim();
            if !(tail.is_empty() || tail.starts_with('#') || tail.starts_with(';')) {
                p("unterminated section header".to_owned());
                in_section = false;
                continue;
            }
            let name = name.trim();
            keys.clear();
            in_section = true;
            if !section_ok(name) {
                // Not tracked: a name outside the charset is never echoed.
                p("bad section name".to_owned());
                continue;
            }
            if let Some((_, first)) = sections.iter().find(|(s, _)| s == name) {
                p(format!(
                    "duplicate section [{name}] (first at line {first})"
                ));
            } else {
                sections.push((name.to_owned(), n));
            }
            continue;
        }
        let Some((key, value)) = s.split_once('=') else {
            p("not a section header or key = value".to_owned());
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if !key_ok(key) {
            p("bad key".to_owned());
            continue;
        }
        if let Some(canonical) = banned_disk_cache_key(key) {
            p(format!("banned key {key} ({canonical} is forbidden)"));
            continue;
        }
        if !in_section {
            if key == "version"
                && !seen_version
                && (1..=6).contains(&value.len())
                && value.bytes().all(|b| b.is_ascii_digit())
            {
                seen_version = true;
            } else {
                p(format!("{key} outside a section"));
            }
            continue;
        }
        let k = fold(key);
        if let Some((_, first)) = keys.iter().find(|(s, _)| s == k) {
            let same = if k == key {
                String::new()
            } else {
                format!(" = {k}")
            };
            p(format!("duplicate key {key}{same} (first at line {first})"));
        } else {
            keys.push((k.to_owned(), n));
        }
    }
    out
}

/// The first few problems as one line for an error message (never a value from the file), or `None` when it passes.
pub fn summary(text: &str) -> Option<String> {
    let problems = check(text);
    if problems.is_empty() {
        return None;
    }
    let shown: Vec<String> = problems
        .iter()
        .take(3)
        .map(|p| format!("line {}: {}", p.line, p.what))
        .collect();
    let more = problems.len().saturating_sub(3);
    Some(if more > 0 {
        format!("{} (and {more} more)", shown.join("; "))
    } else {
        shown.join("; ")
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const GOOD: &str = "version = 1\n\n# note\n[*]\nsleep-idle-seconds = 1800\nthreads = 16\n\n[Qwen3.8-27B-UD-Q4_K_XL]\nmodel = /models/a.gguf\nctx-size = 81920\nsplit-mode = tensor\ntensor-split = 14255,14255\nenv.GGML_SYCL_ASYNC_H2D = 1\n";

    fn whats(text: &str) -> Vec<(usize, String)> {
        check(text).into_iter().map(|p| (p.line, p.what)).collect()
    }

    #[test]
    fn a_real_style_file_passes_and_unknown_keys_and_flag_values_are_allowed() {
        assert!(check(GOOD).is_empty());
        assert_eq!(summary(GOOD), None);
        assert!(check("").is_empty());
        assert!(check("[a]\r\nmodel = x\r\n").is_empty());
    }

    #[test]
    fn review_cases_m_alias_header_comment_bom_and_unechoed_names() {
        assert_eq!(
            whats("[a]\nmodel = x\nm = y\n"),
            vec![(3, "duplicate key m = model (first at line 2)".to_owned())]
        );
        assert!(whats("[a] # note\nmodel = x\n").is_empty());
        assert_eq!(
            whats("[a] junk\n"),
            vec![(1, "unterminated section header".to_owned())]
        );
        assert_eq!(
            whats("\u{feff}version = 1\n[a]\n"),
            vec![(1, "control character".to_owned())]
        );
        assert_eq!(
            whats("[a]\nmodel = x\r\r\n"),
            vec![(2, "control character".to_owned())]
        );
        let t = "[env.TOKEN = synthetic-secret]\n[env.TOKEN = synthetic-secret]\n";
        let s = summary(t).unwrap();
        assert!(!s.contains("synthetic-secret"), "{s}");
    }

    #[test]
    fn an_empty_second_spelling_still_counts_as_a_duplicate() {
        let w = whats("[a]\nctx-size = 1\nc =\n");
        assert!(w.contains(&(3, "duplicate key c = ctx-size (first at line 2)".to_owned())));
    }

    #[test]
    fn the_first_bracket_ends_the_name_and_c1_controls_are_refused() {
        assert!(whats("[a] # see [example]\nmodel = x\n").is_empty());
        assert_eq!(
            whats("[a]\nmodel=\u{85}\n"),
            vec![(2, "control character".to_owned())]
        );
    }

    #[test]
    fn a_duplicate_section_is_named_with_both_lines() {
        let t = "[a]\nmodel = x\n[b]\nmodel = y\n[a]\nmodel = z\n";
        assert_eq!(
            whats(t),
            vec![(5, "duplicate section [a] (first at line 1)".to_owned())]
        );
    }

    #[test]
    fn a_duplicate_key_counts_its_aliases_as_the_same_key() {
        let t = "[a]\nctx-size = 8192\nc = 4096\nLLAMA_ARG_CTX_SIZE = 1\nmodel = x\nmodel = y\n";
        assert_eq!(
            whats(t),
            vec![
                (3, "duplicate key c = ctx-size (first at line 2)".to_owned()),
                (
                    4,
                    "duplicate key LLAMA_ARG_CTX_SIZE = ctx-size (first at line 2)".to_owned()
                ),
                (6, "duplicate key model (first at line 5)".to_owned()),
            ]
        );
        // The same key in two sections is fine.
        assert!(check("[a]\nc = 1\n[b]\nc = 2\n").is_empty());
    }

    #[test]
    fn malformed_lines_keys_outside_a_section_and_bad_names_are_refused() {
        assert_eq!(
            whats("model = x\n"),
            vec![(1, "model outside a section".to_owned())]
        );
        assert_eq!(
            whats("version = 1\nversion = 2\n[a]\n"),
            vec![(2, "version outside a section".to_owned())]
        );
        assert_eq!(
            whats("[a]\nnot a line\n"),
            vec![(2, "not a section header or key = value".to_owned())]
        );
        assert_eq!(
            whats("[a\nmodel = x\n"),
            vec![
                (1, "unterminated section header".to_owned()),
                (2, "model outside a section".to_owned())
            ]
        );
        assert_eq!(whats("[a b]\n"), vec![(1, "bad section name".to_owned())]);
        assert_eq!(whats("[a]\nbad key = 1\n"), vec![(2, "bad key".to_owned())]);
        assert!(
            whats("[a]\nmodel =\n").is_empty(),
            "an empty value is the editors' inherit marker"
        );
        assert_eq!(
            whats("[a]\nmodel = x\u{1}y\n"),
            vec![(2, "control character".to_owned())]
        );
        assert_eq!(whats("[a]\n[]\n"), vec![(2, "bad section name".to_owned())]);
    }

    #[test]
    fn the_summary_names_three_problems_and_counts_the_rest_without_any_value() {
        let t = "[a]\nmodel = secret-value\n[a]\n[a]\n[a]\n[a]\n";
        let s = summary(t).unwrap();
        assert!(
            s.starts_with("line 3: duplicate section [a] (first at line 1); line 4:"),
            "{s}"
        );
        assert!(s.ends_with("(and 1 more)"), "{s}");
        assert!(!s.contains("secret-value"));
    }

    #[test]
    fn banned_disk_cache_and_slot_save_keys_are_refused() {
        for (line, canonical) in [
            ("cache-disk = /tmp/kv", "cache-disk"),
            ("--cache-disk = /tmp/kv", "cache-disk"),
            ("-cdisk = /tmp/kv", "cache-disk"),
            ("cdisk =", "cache-disk"),
            ("LLAMA_ARG_CACHE_DISK = /tmp/kv", "cache-disk"),
            ("env.LLAMA_ARG_CACHE_DISK = /tmp/kv", "cache-disk"),
            ("--env.LLAMA_ARG_CACHE_DISK = /tmp/kv", "cache-disk"),
            ("env.llama_arg_cache_disk = 1", "cache-disk"),
            ("slot-save-path = /tmp/slots", "slot-save-path"),
            ("--slot-save-path = /tmp/slots", "slot-save-path"),
            ("slot-save-path =", "slot-save-path"),
            ("LLAMA_ARG_SLOT_SAVE_PATH = /tmp/slots", "slot-save-path"),
            ("env.LLAMA_ARG_SLOT_SAVE_PATH = /tmp/slots", "slot-save-path"),
        ] {
            let text = format!("[a]\nmodel = /models/a.gguf\n{line}\n");
            let w = whats(&text);
            assert_eq!(w.len(), 1, "expected 1 problem for {line}: {w:?}");
            let (first_line, first_what) = w.first().unwrap();
            assert_eq!(*first_line, 3, "line for {line}");
            assert!(
                first_what.starts_with("banned key ") && first_what.contains(canonical),
                "unexpected message for {line}: {first_what:?}"
            );
            assert!(
                !first_what.contains("/tmp/"),
                "must not echo value for {line}: {first_what:?}"
            );
        }
        // Banned keys are also refused outside a section.
        let outside = whats("cache-disk = /tmp/kv\n[a]\nmodel = /models/a.gguf\n");
        assert_eq!(outside.len(), 1);
        assert!(outside.first().unwrap().1.starts_with("banned key "));
        // Safe RAM cache key continues to pass.
        assert!(check("[a]\nmodel = /models/a.gguf\ncache-ram = 8192\n").is_empty());
    }
}
