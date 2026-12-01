//! The in-app MCP server's `project_search` tool (core `mcp-internal-tools.cjs` `project_search`,
//! run by `mcp-internal.cjs`'s `tools/call`), less the search itself: the caller runs the account's
//! search between [`begin`] and [`finish`] (the front's native search, `rag.cjs` `searchProject`).
//!
//! In core's order:
//! 1. `requireProject`: no project in the call, or none of that id, is the thrown
//!    "this chat is not in a project, so there are no project files" (an `ERROR: ` text, `isError`).
//! 2. `String(args.query || '').trim()`, empty: the thrown "a query is required".
//! 3. `ports.ragAvailable()`: the index support is loaded. Always so in the front (its index reader
//!    is compiled in); core's "Retrieval is not available ..." answer is a deployment whose
//!    better-sqlite3/sqlite-vec failed to load, which a front never is. Named difference.
//! 4. The search's hits, kept where `hit.file` is the name of one of the project's files as stored
//!    now (a stale index row outlives its file), after the word-for-word excerpts of the project's own
//!    texts ([`literal_matches`], noevia#3243: a small file is stored whole for direct injection and
//!    never embedded, so the vector search alone cannot find its text); a hit that only repeats an
//!    excerpt's file and contains the query is left out. None: `Nothing in this project matched
//!    "<query>".`; else `[from <file>] <body>` joined by a blank line, clipped to 8 000 UTF-16 units.
//!
//! With `NOEVIA_INAPP_CLIP_SAFE=1` (noevia#2853/#2854, off by default; core reads the same
//! switch) the cut never halves a surrogate pair and the no-match answer, which quotes the query,
//! is clipped as well ([`finish_with`]). Core then also reads the file list before it searches,
//! which [`begin`] does in both modes (a list it would throw on is core's before any search).
//!
//! [`Step::Core`] / `None` is every call whose answer core words from a JavaScript error the port
//! does not copy (a TypeError on a `files` that is not an array, or a file record that is `null`),
//! or that the front could not hand on as core's server would ([`crate::file_read`]'s rules: a lone
//! surrogate, the reply cap, a reserved character in the arguments). The caller then leaves the
//! call to core's server, so the answer stays core's.
use crate::file_read::{
    clip_safe, clip_with, content, deliverable, own_content, prefix_upto, reserved_in, slice,
    text_result, unit_count, units, NO_PROJECT, TOOL_RESULT_CAP,
};
use js_json::{number_to_string, JValue};
use std::path::Path;

/// mcp-internal-tools.cjs `LITERAL_FILES`: at most this many files give a word-for-word excerpt.
pub const LITERAL_FILES: usize = 5;
/// mcp-internal-tools.cjs `LITERAL_CONTEXT`: UTF-16 units kept on each side of a match.
pub const LITERAL_CONTEXT: usize = 300;

/// The tool this module answers.
pub const NAME: &str = "project_search";

/// mcp-internal-tools.cjs `project_search`'s own thrown message for an empty query, as
/// mcp-internal.cjs words a thrown error (`ERROR: ` + message, `isError`).
pub const NO_QUERY: &str = "ERROR: a query is required";

/// What [`begin`] decided.
#[derive(Debug, PartialEq)]
pub enum Step {
    /// The tool's result without a search (no project, no query).
    Answer(JValue),
    /// Search the project for `query` (already trimmed), then [`finish`].
    Search { query: String },
    /// Core's server answers this call.
    Core,
}

/// JS `String(v)` for a JSON value (no `undefined` here: [`truthy`] has taken it). Arrays are
/// `Array.prototype.join(',')`, whose `null` and `undefined` elements are empty; an object is
/// `[object Object]`. `None` where `String()` throws: an object with an own `toString` key (JSON
/// cannot make it callable, so ToPrimitive skips it, `valueOf` gives the object back, and core
/// answers "Cannot convert object to primitive value"), also inside an array.
fn js_string(v: &JValue) -> Option<String> {
    Some(match v {
        JValue::Undefined => "undefined".into(),
        JValue::Null => "null".into(),
        JValue::Bool(b) => b.to_string(),
        JValue::Num(n) => number_to_string(*n),
        JValue::Str(s) => s.clone(),
        JValue::Arr(items) => {
            let mut parts = Vec::with_capacity(items.len());
            for e in items {
                parts.push(match e {
                    JValue::Undefined | JValue::Null => String::new(),
                    other => js_string(other)?,
                });
            }
            parts.join(",")
        }
        JValue::Obj(pairs) if pairs.iter().any(|(k, _)| k == "toString") => return None,
        JValue::Obj(_) => "[object Object]".into(),
    })
}

/// JS truthiness of a JSON value.
fn truthy(v: &JValue) -> bool {
    match v {
        JValue::Undefined | JValue::Null => false,
        JValue::Bool(b) => *b,
        JValue::Num(n) => *n != 0.0 && !n.is_nan(),
        JValue::Str(s) => !s.is_empty(),
        JValue::Arr(_) | JValue::Obj(_) => true,
    }
}

/// `String(args.query || '').trim()`, or `None` where `String()` throws (core's TypeError). `args`
/// is what mcp-internal.cjs hands the handler: the call's `params.arguments` when it is a plain
/// object, else `{}`.
pub fn query_of(arguments: &JValue) -> Option<String> {
    let q = if arguments.is_object() {
        arguments.get("query")
    } else {
        &JValue::Undefined
    };
    if truthy(q) {
        Some(crate::js::trim(&js_string(q)?).to_string())
    } else {
        Some(String::new())
    }
}

/// The project's file names as `new Set((project.files || []).map((f) => f.name))` holds the string
/// ones, or `None` where that line throws (a truthy `files` that is not an array, or a `null` file):
/// core's TypeError text is core's.
fn present(project: &JValue) -> Option<Vec<&str>> {
    let files = project.get("files");
    if !truthy(files) {
        return Some(Vec::new());
    }
    let JValue::Arr(items) = files else {
        return None;
    };
    let mut names = Vec::with_capacity(items.len());
    for f in items {
        match f {
            JValue::Undefined | JValue::Null => return None,
            JValue::Obj(_) => {
                if let JValue::Str(n) = f.get("name") {
                    names.push(n.as_str());
                }
            }
            // A primitive's `.name` is undefined (strings and numbers have none of their own).
            _ => {}
        }
    }
    Some(names)
}

/// The steps before the search: `project` is the call's project as stored now (`None`: the call
/// has none, or no project of that id).
pub fn begin(project: Option<&JValue>, arguments: &JValue) -> Step {
    if reserved_in(arguments) {
        return Step::Core;
    }
    let Some(project) = project else {
        return Step::Answer(text_result(NO_PROJECT.into(), true));
    };
    // A project the filter would throw on is core's before anything is searched.
    if present(project).is_none() {
        return Step::Core;
    }
    let Some(query) = query_of(arguments) else {
        return Step::Core;
    };
    if query.is_empty() {
        return Step::Answer(text_result(NO_QUERY.into(), true));
    }
    Step::Search { query }
}

/// mcp-internal-tools.cjs `foldAscii`: A-Z to a-z and nothing else, so a position in the folded
/// units is the same position in the text.
fn fold_ascii(u: &[u16]) -> Vec<u16> {
    u.iter()
        .map(|&c| {
            if (0x41..=0x5A).contains(&c) {
                c + 0x20
            } else {
                c
            }
        })
        .collect()
}

/// Where `needle` first occurs in `hay` (UTF-16 units; `needle` is never empty).
fn find_units(hay: &[u16], needle: &[u16]) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

/// mcp-internal-tools.cjs `literalMatches(project, query)` (noevia#3243): the first word-for-word
/// match of `query` (ASCII case folded) in each of the project's texts, at most [`LITERAL_FILES`]
/// files in the project's order, as `(file, excerpt)` with up to [`LITERAL_CONTEXT`] units on each
/// side (`…` where the text goes on) and never a halved surrogate pair at an edge. A text is a file's
/// own string `content`, or its text file (`textRef`, read as core's content accessor reads it);
/// `None` where that text is core's to read (see [`content`]). `dir` is the account's directory.
pub fn literal_matches(dir: &Path, project: &JValue, query: &str) -> Option<Vec<(String, String)>> {
    let needle = fold_ascii(&units(query));
    let project_id = project.get("id").as_str().unwrap_or("");
    let mut out = Vec::new();
    let JValue::Arr(files) = project.get("files") else {
        return Some(out);
    };
    for f in files {
        if out.len() >= LITERAL_FILES {
            break;
        }
        if !matches!(f, JValue::Obj(_)) {
            continue;
        }
        let JValue::Str(name) = f.get("name") else {
            continue;
        };
        let text = match own_content(f) {
            Some(JValue::Str(s)) => s.clone(),
            Some(_) => continue,
            None if f.get("textRef").truthy() => content(dir, project_id, f)?,
            None => continue,
        };
        if text.is_empty() {
            continue;
        }
        let u = units(&text);
        let Some(at) = find_units(&fold_ascii(&u), &needle) else {
            continue;
        };
        let high = |i: usize| u.get(i).is_some_and(|c| (0xD800..=0xDBFF).contains(c));
        let low = |i: usize| u.get(i).is_some_and(|c| (0xDC00..=0xDFFF).contains(c));
        let mut start = at.saturating_sub(LITERAL_CONTEXT);
        let mut end = u.len().min(at + needle.len() + LITERAL_CONTEXT);
        if start > 0 && low(start) && high(start - 1) {
            start -= 1;
        }
        if end < u.len() && high(end - 1) && low(end) {
            end += 1;
        }
        let mut body = String::new();
        if start > 0 {
            body.push('…');
        }
        body.push_str(&slice(&u, start, end));
        if end < u.len() {
            body.push('…');
        }
        out.push((name.clone(), body));
    }
    Some(out)
}

/// The tool's result for the search's hits (`(file, body)`, in the search's order), with the
/// project's word-for-word excerpts ([`literal_matches`], read from the account directory `dir`),
/// or `None` for core's server.
pub fn finish(
    dir: &Path,
    project: &JValue,
    query: &str,
    hits: &[(String, String)],
) -> Option<JValue> {
    // The file list is checked before any text is read: one core throws on is core's.
    present(project)?;
    let words = literal_matches(dir, project, query)?;
    finish_with(project, query, &words, hits, clip_safe())
}

/// [`finish`] with the excerpts and the clip switch given (`safe`: `NOEVIA_INAPP_CLIP_SAFE=1`).
pub fn finish_with(
    project: &JValue,
    query: &str,
    words: &[(String, String)],
    hits: &[(String, String)],
    safe: bool,
) -> Option<JValue> {
    let names = present(project)?;
    let needle = fold_ascii(&units(query));
    let repeats = |file: &str, body: &str| {
        words.iter().any(|(f, _)| f == file)
            && find_units(&fold_ascii(&units(body)), &needle).is_some()
    };
    let usable = words.iter().chain(
        hits.iter()
            .filter(|(file, body)| names.contains(&file.as_str()) && !repeats(file, body)),
    );
    // noevia#2990: the parts are joined only until the clip's cap is passed (what follows would be cut off), and a part
    // longer than the cap is copied only as far as the cap, so a very large hit is not copied whole.
    let mut joined = String::new();
    let mut count = 0usize;
    let mut any = false;
    for (file, body) in usable {
        if any {
            joined.push_str("\n\n");
            count += 2;
        }
        any = true;
        let part = format!("[from {file}] {}", prefix_upto(body, TOOL_RESULT_CAP + 1));
        count += unit_count(&part);
        joined.push_str(&part);
        if count > TOOL_RESULT_CAP {
            break;
        }
    }
    let text = if !any {
        let none = format!("Nothing in this project matched \"{query}\".");
        if safe {
            clip_with(&none, true)
        } else {
            none
        }
    } else {
        clip_with(&joined, safe)
    };
    deliverable(text_result(text, false))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    /// noevia#3243: text present in a small (never embedded) file is found word for word, with the
    /// search's own hits after it; a hit that repeats an excerpt's file and holds the query is dropped.
    #[test]
    fn present_text_is_found_word_for_word() {
        let dir = Path::new("/qa-nonexistent");
        let long = format!("{}The Budget line{}", "a".repeat(400), "b".repeat(400));
        let p = project(&format!(
            r#"[{{"name":"QA-small.md","content":"Our quarterly BUDGET is 12k."}},{{"name":"QA-long.md","content":"{long}"}},{{"name":"QA-other.md","content":"nothing here"}},{{"name":"QA-num.md","content":7}}]"#
        ));
        let words = literal_matches(dir, &p, "budget").unwrap();
        assert_eq!(
            words,
            pairs(&[
                ("QA-small.md", "Our quarterly BUDGET is 12k."),
                (
                    "QA-long.md",
                    &format!("…{}The Budget line{}…", "a".repeat(296), "b".repeat(295))
                ),
            ])
        );
        let hits = pairs(&[
            ("QA-small.md", "Our quarterly BUDGET is 12k."),
            ("QA-other.md", "nothing here"),
            ("QA-long.md", "aaaa without the word"),
        ]);
        let (t, e) = text(&finish(dir, &p, "budget", &hits).unwrap());
        assert!(!e);
        assert_eq!(
            t,
            format!(
                "[from QA-small.md] {}\n\n[from QA-long.md] {}\n\n[from QA-other.md] nothing here\n\n[from QA-long.md] aaaa without the word",
                words[0].1, words[1].1
            )
        );
        // Not there at all: still the no-match answer.
        let (t, _) = text(&finish(dir, &p, "absent phrase", &[]).unwrap());
        assert_eq!(t, "Nothing in this project matched \"absent phrase\".");
        // Non-ASCII letters are not folded.
        assert!(literal_matches(
            dir,
            &project(r#"[{"name":"QA.md","content":"Élan"}]"#),
            "élan"
        )
        .unwrap()
        .is_empty());
    }

    #[test]
    fn literal_excerpts_keep_surrogate_pairs_whole_and_stop_at_five_files() {
        let dir = Path::new("/qa-nonexistent");
        // A pair straddling both edges of the window: both edges move outward by one.
        let text = format!(
            "{}\u{1F600}{}needle{}\u{1F600}{}",
            "a".repeat(5),
            "b".repeat(299),
            "c".repeat(299),
            "d".repeat(5)
        );
        let p = JValue::obj([
            ("id", JValue::Str("qa-proj".into())),
            (
                "files",
                JValue::Arr(vec![JValue::obj([
                    ("name", JValue::Str("QA.md".into())),
                    ("content", JValue::Str(text)),
                ])]),
            ),
        ]);
        let words = literal_matches(dir, &p, "NEEDLE").unwrap();
        assert_eq!(
            words[0].1,
            format!(
                "…\u{1F600}{}needle{}\u{1F600}…",
                "b".repeat(299),
                "c".repeat(299)
            )
        );
        let many: Vec<String> = (0..7)
            .map(|i| format!(r#"{{"name":"QA-{i}.md","content":"qa {i}"}}"#))
            .collect();
        let words = literal_matches(dir, &project(&format!("[{}]", many.join(","))), "QA").unwrap();
        assert_eq!(words.len(), LITERAL_FILES);
        assert_eq!(words[4], ("QA-4.md".to_string(), "qa 4".to_string()));
    }

    fn args(json: &str) -> JValue {
        js_json::parse(json).unwrap()
    }

    fn project(files: &str) -> JValue {
        args(&format!(
            r#"{{"id":"qa-proj","name":"QA","files":{files}}}"#
        ))
    }

    fn text(v: &JValue) -> (String, bool) {
        let t = match v.get("content") {
            JValue::Arr(items) => items[0].get("text").as_str().unwrap().to_string(),
            _ => panic!("no content"),
        };
        (t, matches!(v.get("isError"), JValue::Bool(true)))
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
            .collect()
    }

    #[test]
    fn query_follows_js_string_coercion_and_trim() {
        assert_eq!(
            query_of(&args(r#"{"query":"  qa budget \n"}"#)).as_deref(),
            Some("qa budget")
        );
        assert_eq!(
            query_of(&args(r#"{"query":"\ufeffqa\u00a0"}"#)).as_deref(),
            Some("qa")
        );
        // NEL is not JS white space.
        assert_eq!(
            query_of(&args(r#"{"query":"\u0085qa"}"#)).as_deref(),
            Some("\u{85}qa")
        );
        assert_eq!(query_of(&args(r#"{"query":0}"#)).as_deref(), Some(""));
        assert_eq!(query_of(&args(r#"{"query":false}"#)).as_deref(), Some(""));
        assert_eq!(query_of(&args(r#"{"query":null}"#)).as_deref(), Some(""));
        assert_eq!(query_of(&args(r#"{}"#)).as_deref(), Some(""));
        assert_eq!(
            query_of(&args(r#"{"query":12.5}"#)).as_deref(),
            Some("12.5")
        );
        assert_eq!(
            query_of(&args(r#"{"query":1e21}"#)).as_deref(),
            Some("1e+21")
        );
        assert_eq!(
            query_of(&args(r#"{"query":true}"#)).as_deref(),
            Some("true")
        );
        assert_eq!(
            query_of(&args(r#"{"query":{"a":1}}"#)).as_deref(),
            Some("[object Object]")
        );
        assert_eq!(
            query_of(&args(r#"{"query":[" a",null,[1,[2]],{},"b "]}"#)).as_deref(),
            Some("a,,1,2,[object Object],b")
        );
        assert_eq!(query_of(&args(r#"{"query":[]}"#)).as_deref(), Some(""));
        // An own toString key: String() throws in JS (core's TypeError text), also inside an array.
        assert_eq!(query_of(&args(r#"{"query":{"toString":1}}"#)), None);
        assert_eq!(query_of(&args(r#"{"query":["a",{"toString":"x"}]}"#)), None);
        assert_eq!(
            query_of(&args(r#"{"query":{"valueOf":1}}"#)).as_deref(),
            Some("[object Object]")
        );
        // Not a plain object: mcp-internal.cjs hands the handler `{}`.
        assert_eq!(query_of(&args(r#"["qa"]"#)).as_deref(), Some(""));
        assert_eq!(query_of(&args(r#""qa""#)).as_deref(), Some(""));
    }

    #[test]
    fn begin_answers_what_core_throws_before_the_search() {
        let p = project(r#"[{"name":"QA-notes.md","content":"x"}]"#);
        let (t, e) = match begin(None, &args(r#"{"query":"qa"}"#)) {
            Step::Answer(v) => text(&v),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            t,
            "ERROR: this chat is not in a project, so there are no project files"
        );
        assert!(e);
        // The project is checked first: no project and no query is still the project error.
        assert!(matches!(begin(None, &args("{}")), Step::Answer(_)));
        for empty in [r#"{}"#, r#"{"query":"   "}"#, r#"{"query":0}"#, r#"[]"#] {
            match begin(Some(&p), &args(empty)) {
                Step::Answer(v) => assert_eq!(text(&v), (NO_QUERY.to_string(), true)),
                other => panic!("{empty}: {other:?}"),
            }
        }
        assert_eq!(
            begin(Some(&p), &args(r#"{"query":" qa "}"#)),
            Step::Search { query: "qa".into() }
        );
        // A reserved character in the arguments, a files value the filter throws on: core's.
        assert_eq!(begin(Some(&p), &args(r#"{"query":"􏠀"}"#)), Step::Core);
        assert_eq!(
            begin(
                Some(&project(r#""QA-notes.md""#)),
                &args(r#"{"query":"qa"}"#)
            ),
            Step::Core
        );
        assert_eq!(
            begin(Some(&project(r#"{"a":1}"#)), &args(r#"{"query":"qa"}"#)),
            Step::Core
        );
        assert_eq!(
            begin(Some(&project(r#"[null]"#)), &args(r#"{"query":"qa"}"#)),
            Step::Core
        );
        assert_eq!(
            begin(Some(&p), &args(r#"{"query":{"toString":1}}"#)),
            Step::Core
        );
        // Falsy files: `[]`, so the search runs and finds nothing usable.
        for files in ["null", "0", "\"\"", "false", "[]"] {
            assert_eq!(
                begin(Some(&project(files)), &args(r#"{"query":"qa"}"#)),
                Step::Search { query: "qa".into() },
                "{files}"
            );
        }
    }

    #[test]
    fn finish_keeps_hits_of_present_files_in_search_order() {
        let p = project(
            r#"[{"name":"QA-a.md"},{"name":"QA-b.md"},{"name":7},"QA-c.md",{"title":"QA-d.md"}]"#,
        );
        let hits = pairs(&[
            ("QA-b.md", "second file"),
            ("QA-gone.md", "a stale row"),
            ("QA-a.md", "first file"),
            ("7", "numeric name never matches"),
            ("QA-c.md", "a string file has no name"),
            ("QA-d.md", "no name key"),
            ("QA-b.md", "again"),
        ]);
        let (t, e) = text(&finish(Path::new("/qa-nonexistent"), &p, "qa", &hits).unwrap());
        assert_eq!(
            t,
            "[from QA-b.md] second file\n\n[from QA-a.md] first file\n\n[from QA-b.md] again"
        );
        assert!(!e);
        let (t, e) = text(
            &finish(
                Path::new("/qa-nonexistent"),
                &p,
                "qa \"x\"",
                &pairs(&[("QA-gone.md", "x")]),
            )
            .unwrap(),
        );
        assert_eq!(t, "Nothing in this project matched \"qa \"x\"\".");
        assert!(!e);
        let (t, _) = text(
            &finish(
                Path::new("/qa-nonexistent"),
                &project("null"),
                "qa",
                &pairs(&[("QA-a.md", "x")]),
            )
            .unwrap(),
        );
        assert_eq!(t, "Nothing in this project matched \"qa\".");
        assert_eq!(
            finish(Path::new("/qa-nonexistent"), &project("[null]"), "qa", &[]),
            None
        );
    }

    #[test]
    fn finish_clips_in_utf16_units_and_leaves_a_cut_surrogate_to_core() {
        let p = project(r#"[{"name":"QA.md"}]"#);
        // "[from QA.md] " is 13 units; 7 987 more fill the cap exactly.
        let exact = "a".repeat(8000 - 13);
        let (t, _) = text(
            &finish(
                Path::new("/qa-nonexistent"),
                &p,
                "qa",
                &pairs(&[("QA.md", &exact)]),
            )
            .unwrap(),
        );
        assert_eq!(t.encode_utf16().count(), 8000);
        assert!(!t.ends_with("[truncated]"));
        let over = "a".repeat(8000);
        let (t, _) = text(
            &finish(
                Path::new("/qa-nonexistent"),
                &p,
                "qa",
                &pairs(&[("QA.md", &over)]),
            )
            .unwrap(),
        );
        assert!(t.ends_with("\n…[truncated]"));
        assert_eq!(
            t.encode_utf16().count(),
            8000 + "\n…[truncated]".encode_utf16().count()
        );
        // An astral character counted as two units, cut whole when it ends before the cap.
        let astral = format!("{}{}", "a".repeat(8000 - 13 - 2), "\u{1F600}");
        let (t, _) = text(
            &finish(
                Path::new("/qa-nonexistent"),
                &p,
                "qa",
                &pairs(&[("QA.md", &astral)]),
            )
            .unwrap(),
        );
        assert!(t.ends_with('\u{1F600}'));
        // The cap through the middle of one: JS leaves a lone surrogate, which core's server sends
        // and the front's client refuses: core's.
        let cut = format!("{}{}b", "a".repeat(8000 - 13 - 1), "\u{1F600}");
        assert_eq!(
            finish_with(&p, "qa", &[], &pairs(&[("QA.md", &cut)]), false),
            None
        );
    }

    // Core mcp-internal-clip-2853-2854.test.cjs, the same cases.
    #[test]
    fn the_safe_clip_keeps_pairs_whole_and_clips_the_no_match_answer() {
        const MARK: &str = "\n…[truncated]";
        let p = project(r#"[{"name":"QA.md"}]"#);
        let cut = format!("{}{}b", "a".repeat(8000 - 13 - 1), "\u{1F600}");
        let (t, e) = text(&finish_with(&p, "qa", &[], &pairs(&[("QA.md", &cut)]), true).unwrap());
        assert_eq!(
            t,
            format!("[from QA.md] {}{MARK}", "a".repeat(8000 - 13 - 1))
        );
        assert!(!e);
        // A pair ending exactly at the cap stays whole; an exact fit is not marked.
        let whole = format!("{}{}", "a".repeat(8000 - 13 - 2), "\u{1F600}");
        let (t, _) = text(&finish_with(&p, "qa", &[], &pairs(&[("QA.md", &whole)]), true).unwrap());
        assert_eq!(t, format!("[from QA.md] {whole}"));
        let over = format!("{whole}c");
        let (t, _) = text(&finish_with(&p, "qa", &[], &pairs(&[("QA.md", &over)]), true).unwrap());
        assert_eq!(t, format!("[from QA.md] {whole}{MARK}"));
        // The no-match answer: short ones as before, long ones clipped (#2853 item 1).
        let (t, _) = text(&finish_with(&p, "qa \"x\"", &[], &[], true).unwrap());
        assert_eq!(t, "Nothing in this project matched \"qa \"x\"\".");
        let long = "q".repeat(9000);
        let full = format!("Nothing in this project matched \"{long}\".");
        let (t, _) = text(&finish_with(&p, &long, &[], &[], true).unwrap());
        assert_eq!(t, format!("{}{MARK}", &full[..8000]));
        // Off: today's unclipped echo.
        let (t, _) = text(&finish_with(&p, &long, &[], &[], false).unwrap());
        assert_eq!(t, full);
        // A query whose clip would halve a pair: the safe cut ends before it.
        let astral = format!("{}{}", "q".repeat(8000 - 33 - 1), "\u{1F600}");
        let (t, _) = text(&finish_with(&p, &astral, &[], &[], true).unwrap());
        assert_eq!(
            t,
            format!(
                "Nothing in this project matched \"{}{MARK}",
                "q".repeat(8000 - 33 - 1)
            )
        );
        // A lone surrogate already in a hit (not made by the cut) stays core's with the switch on.
        let lone = format!("x{}", js_json::wtf16::lone_char(0xD83D).unwrap());
        assert_eq!(
            finish_with(&p, "qa", &[], &pairs(&[("QA.md", &lone)]), true),
            None
        );
    }

    #[test]
    fn the_clip_switch_is_exactly_one() {
        use crate::file_read::clip_safe_from;
        assert!(clip_safe_from(Some("1")));
        for off in [
            None,
            Some(""),
            Some("0"),
            Some("true"),
            Some("on"),
            Some(" 1"),
            Some("1 "),
        ] {
            assert!(!clip_safe_from(off), "{off:?}");
        }
    }
    /// noevia#2990: joining only until the cap is passed gives the text the whole join gave.
    #[test]
    fn the_bounded_join_matches_the_whole_join() {
        let p = project(r#"[{"name":"QA-a.md"},{"name":"QA-b.md"},{"name":"QA-c.md"}]"#);
        let pair = "\u{1F600}";
        for (a, b, c) in [
            (10, 20, 30),
            (7990, 5, 5),
            (8000, 1, 1),
            (3990, 4000, 100),
            (9000, 9000, 9000),
            (7995, 0, 3),
        ] {
            let body = |n: usize, ch: &str| format!("{}{}", ch.repeat(n), "z");
            let hits = pairs(&[
                ("QA-a.md", &body(a, "a")),
                ("QA-b.md", &body(b, pair)),
                ("QA-c.md", &body(c, "c")),
            ]);
            for safe in [false, true] {
                let whole: Vec<String> = hits
                    .iter()
                    .map(|(f, b)| format!("[from {f}] {b}"))
                    .collect();
                let want = clip_with(&whole.join("\n\n"), safe);
                let got = finish_with(&p, "needle", &[], &hits, safe);
                // A cut through a pair (not safe) leaves a lone half, which is core's to answer: nothing from here.
                if want
                    .chars()
                    .any(|c| u32::from(c) >= js_json::wtf16::LONE_BASE)
                {
                    assert!(got.is_none(), "{a} {b} {c} {safe}");
                    continue;
                }
                let got = got.unwrap();
                let JValue::Arr(items) = got.get("content") else {
                    panic!("content is a list")
                };
                assert_eq!(
                    items[0].get("text").as_str(),
                    Some(want.as_str()),
                    "{a} {b} {c} {safe}"
                );
            }
        }
    }
}
