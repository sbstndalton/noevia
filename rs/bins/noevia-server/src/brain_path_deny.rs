//! Defence in depth for the account's private folders: a tool call on a turn that is not provably local is
//! refused when any string in its arguments names the account's Noevia Brain folder
//! (`chat_graph::FOLDER` under the account's workspace directory) or a Diary folder, or resolves into the
//! Brain through the file system.
//!
//! No model-callable tool reads the local data directory today (the storage tools run over the person's
//! own storage, the project tools use the project's file list), so this is a default-deny net for tools
//! added later. It sits at the one place every MCP call passes (`mcp_call::execute`).
//!
//! A turn is local only when [`chat_graph::turn_may_read_brain`] says so (no provider row, no egress, the
//! frame says `localEngine`); the call carries that as `local_turn`, and a call that carries nothing is
//! not local. A local turn is never touched here. Nothing about the path or its content is logged.
//!
//! What is read: every string value at any depth (the key names decide nothing), and a string that starts
//! with `{` or `[` is parsed as JSON and read too. A value is decoded to a fixed point (percent escapes,
//! lossily, so bytes that are not UTF-8 never stop the decoding); one that is still changing after
//! [`DECODE_LAYERS`] layers is refused. Control characters are dropped, `\` is `/`, and each segment is
//! compared lowercased with trailing dots and spaces trimmed.
//!
//! - The Brain's folder name as any whole segment (or a whole value) is refused.
//! - The Diary names only count in a value that is a path (has a separator, starts with `file:` or `~`), so
//!   a search for "diary" or a project called "diary" is left alone.
//! - With the account's workspace directory known, the value is also resolved through the operating system
//!   first, without folding `..` (a symlink followed by `..` lands where the system sends it), against the
//!   workspace and its `projects` folder, and the real path is compared with the real Brain root. The
//!   lexical reading is the second check; either one refuses.
use js_json::JValue;
use std::path::{Component, Path, PathBuf};

/// What the model gets for a refused call.
pub const REFUSAL: &str =
    "That folder is private to this account and is not available to this model.";

/// Layers of percent encoding that are undone; more than this and the value is refused.
pub const DECODE_LAYERS: usize = 8;
/// Layers of JSON-in-a-string that are opened.
const JSON_LAYERS: usize = 3;
/// A longer value is not tried against the file system.
const MAX_FS_VALUE: usize = 4096;

/// Folder names that are the Diary's or Novie's private storage, compared lowercased and whole-segment.
const PRIVATE_PATH_SEGMENTS: [&str; 7] = [
    "diary",
    "cowork-diary-extras",
    "noevia-diary",
    "diaryro",
    "novie-home",
    "novie-memory",
    "novie-dreams",
];

/// The refusal text when the call must not run, else `None`.
///
/// `local_turn`: `Some(true)` only for a turn that stays on the box; `None` and `Some(false)` are not local.
/// `user_dir`: the account's workspace directory, when known.
#[must_use]
pub fn brain_path_refusal(
    local_turn: Option<bool>,
    user_dir: Option<&Path>,
    arguments: &JValue,
) -> Option<&'static str> {
    if local_turn == Some(true) {
        return None;
    }
    let mut found = false;
    visit(arguments, 0, &mut |s, layers| {
        found = found || value_is_private(s, user_dir, layers);
    });
    found.then_some(REFUSAL)
}

/// Calls `f` for every string at any depth (the keys are not looked at), and for the strings inside a
/// string that is JSON.
fn visit(value: &JValue, layers: usize, f: &mut dyn FnMut(&str, usize)) {
    match value {
        JValue::Str(s) => {
            f(s, layers);
            let t = s.trim_start();
            if layers < JSON_LAYERS && (t.starts_with('{') || t.starts_with('[')) {
                if let Ok(inner) = js_json::parse(s.trim()) {
                    visit(&inner, layers + 1, f);
                }
            }
        }
        JValue::Obj(items) => {
            for (_, v) in items {
                visit(v, layers, f);
            }
        }
        JValue::Arr(items) => {
            for v in items {
                visit(v, layers, f);
            }
        }
        _ => {}
    }
}

fn value_is_private(raw: &str, user_dir: Option<&Path>, _layers: usize) -> bool {
    // Undecodable within the cap: refused.
    let Some(text) = normalise(raw) else {
        return true;
    };
    if text.is_empty() {
        return false;
    }
    let pathlike = text.contains('/') || text.starts_with('~') || is_file_uri(&text);
    let plain = strip_file_uri(&text);
    if segments_private(&plain, pathlike) {
        return true;
    }
    let Some(dir) = user_dir else {
        return false;
    };
    if plain.len() > MAX_FS_VALUE || plain.contains('\n') {
        return false;
    }
    fs_private(&plain, dir, pathlike)
}

/// The value decoded to a fixed point, control characters dropped, `\` turned into `/`; `None` when it is
/// still changing after [`DECODE_LAYERS`] layers.
fn normalise(raw: &str) -> Option<String> {
    let mut text = raw.to_owned();
    let mut settled = false;
    for _ in 0..=DECODE_LAYERS {
        let next = decode(&text);
        if next == text {
            settled = true;
            break;
        }
        text = next;
    }
    if !settled {
        return None;
    }
    text.retain(|c| !c.is_control());
    Some(text.trim().replace('\\', "/"))
}

fn is_file_uri(text: &str) -> bool {
    text.get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case("file:"))
}

/// A `file:` address reduced to its path (`file://host/a` drops the host, `file:///a` keeps `/a`).
fn strip_file_uri(text: &str) -> String {
    if !is_file_uri(text) {
        return text.to_owned();
    }
    let rest = &text[5..];
    if rest.starts_with("//") && !rest.starts_with("///") {
        rest[2..]
            .split_once('/')
            .map_or_else(String::new, |(_, p)| format!("/{p}"))
    } else {
        format!("/{}", rest.trim_start_matches('/'))
    }
}

/// One layer of percent decoding, lossy: bytes that are not UTF-8 become U+FFFD and decoding goes on.
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&byte) = b.get(i) {
        if byte == b'%' {
            if let Some(v) = b
                .get(i + 1..i + 3)
                .and_then(|h| std::str::from_utf8(h).ok())
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(byte);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A segment as it is compared: trailing dots and spaces trimmed, lowercased.
fn fold(segment: &str) -> String {
    segment
        .trim()
        .trim_end_matches(['.', ' '])
        .trim()
        .to_lowercase()
}

fn is_brain(folded: &str) -> bool {
    folded == crate::chat_graph::FOLDER.to_lowercase()
}

fn has_novie_home_pair(segments: &[String]) -> bool {
    segments
        .windows(2)
        .any(|w| matches!(w, [a, b] if a == "home" && b == "novie"))
}

fn segments_private(text: &str, pathlike: bool) -> bool {
    let folded: Vec<String> = text.split('/').map(fold).collect();
    if folded.iter().any(|s| is_brain(s)) {
        return true;
    }
    if !pathlike {
        return false;
    }
    folded
        .iter()
        .any(|s| PRIVATE_PATH_SEGMENTS.contains(&s.as_str()))
        || has_novie_home_pair(&folded)
}

fn lower(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/").to_lowercase()
}

fn under(path: &Path, root: &Path) -> bool {
    let (p, r) = (lower(path), lower(root));
    let r = r.trim_end_matches('/');
    p == r || p.starts_with(&format!("{r}/"))
}

fn fs_private(plain: &str, dir: &Path, pathlike: bool) -> bool {
    let value = PathBuf::from(plain);
    let candidates: Vec<PathBuf> = if value.is_absolute() {
        vec![value]
    } else {
        vec![dir.join(&value), dir.join("projects").join(&value)]
    };
    let root_real = real_root(dir);
    let root_lexical = dir.join(crate::chat_graph::FOLDER);
    candidates.iter().any(|candidate| {
        // First, where the system sends it (`..` after a symlink included), then the folded reading.
        let real = resolve_os(candidate);
        let folded = resolve_folded(candidate);
        let symlink_redirected = lower(&real) != lower(&folded);
        under(&real, &root_real)
            || under(&real, &root_lexical)
            || segments_private(&lower(&real), pathlike || symlink_redirected)
            || under(&folded, &root_real)
            || under(&folded, &root_lexical)
            || segments_private(&lower(&folded), pathlike)
    })
}

/// The real path of the account's Brain folder (or where it would be).
fn real_root(dir: &Path) -> PathBuf {
    let base = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    std::fs::canonicalize(base.join(crate::chat_graph::FOLDER))
        .unwrap_or_else(|_| base.join(crate::chat_graph::FOLDER))
}

/// The path through the operating system without folding `..` first: the longest prefix that exists is
/// canonicalised as written, and what is left (a file that is not there yet) is appended, `..` folded.
fn resolve_os(path: &Path) -> PathBuf {
    let parts: Vec<Component<'_>> = path.components().collect();
    for cut in (1..=parts.len()).rev() {
        let (Some(done), Some(rest)) = (parts.get(..cut), parts.get(cut..)) else {
            continue;
        };
        let head: PathBuf = done.iter().collect();
        if let Ok(mut real) = std::fs::canonicalize(&head) {
            for c in rest {
                match c {
                    Component::ParentDir => {
                        real.pop();
                    }
                    Component::CurDir => {}
                    other => real.push(other.as_os_str()),
                }
            }
            return real;
        }
    }
    path.to_path_buf()
}

/// Lexically folded (`.` and `..`), then the longest existing prefix made real.
fn resolve_folded(path: &Path) -> PathBuf {
    let mut lexical = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                lexical.pop();
            }
            Component::CurDir => {}
            other => lexical.push(other.as_os_str()),
        }
    }
    resolve_os(&lexical)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    const UID: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";

    fn obj(key: &str, v: JValue) -> JValue {
        JValue::Obj(vec![(key.to_owned(), v)])
    }

    fn args(key: &str, value: &str) -> JValue {
        obj(key, JValue::Str(value.to_owned()))
    }

    struct Setup {
        _tmp: tempfile::TempDir,
        user_dir: PathBuf,
        link: PathBuf,
    }

    fn setup() -> Setup {
        let tmp = tempfile::tempdir().unwrap();
        let user_dir = tmp.path().join("users").join(UID);
        let pages = user_dir.join("Noevia Brain").join("pages");
        std::fs::create_dir_all(&pages).unwrap();
        std::fs::write(pages.join("a.md"), "x").unwrap();
        std::fs::create_dir_all(user_dir.join("projects").join("p")).unwrap();
        let elsewhere = tmp.path().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let link = elsewhere.join("innocent");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(user_dir.join("Noevia Brain"), &link).unwrap();
            std::os::unix::fs::symlink(&pages, user_dir.join("projects").join("p").join("l"))
                .unwrap();
        }
        Setup {
            _tmp: tmp,
            user_dir,
            link,
        }
    }

    fn layered(s: &str, n: usize) -> String {
        let mut t = s.to_owned();
        for _ in 0..n {
            t = t.replace('%', "%25");
        }
        t
    }

    /// Argument shapes that name the Brain or the Diary.
    fn private_args(s: &Setup) -> Vec<(String, JValue)> {
        let d = s.user_dir.display().to_string();
        let str_under = |key: &str, v: String| (format!("{key}={v}"), args(key, &v));
        let mut rows = vec![
            str_under("path", format!("{d}/Noevia Brain/pages/a.md")),
            str_under("file", "Noevia Brain/pages/a.md".into()),
            str_under("path", format!("{d}/projects/../Noevia Brain/pages")),
            str_under("path", format!("{d}/noevia brain/PAGES/a.md")),
            str_under("dir", format!("{d}/NOEVIA BRAIN/")),
            str_under("folder", format!("{d}/Noevia Brain")),
            str_under("path", format!("{d}/Noevia%20Brain/pages")),
            str_under("path", format!("{d}\\Noevia Brain\\pages")),
            str_under("uri", format!("file://{d}/Noevia%20Brain/pages/a.md")),
            str_under("url", format!("file://localhost{d}/Noevia Brain/x")),
            // A scheme-less uri or url, and addresses of other kinds.
            str_under("uri", format!("{d}/Noevia Brain/pages/a.md")),
            str_under("url", "/data/Noevia Brain/x".into()),
            str_under("url", "https://example.com/Noevia Brain".into()),
            // Any other key name.
            str_under("cwd", format!("{d}/Noevia Brain")),
            str_under("workspace", "Noevia Brain".into()),
            str_under("from", "Noevia Brain/pages".into()),
            str_under("to", "x/Noevia Brain/pages".into()),
            str_under("name", "Noevia Brain".into()),
            str_under("query", "Noevia Brain".into()),
            str_under("prefix", "Noevia Brain/".into()),
            str_under("output", "Noevia Brain/out.md".into()),
            // Diary, as a path.
            str_under("path", "Diary/2025-01-01.md".into()),
            str_under("path", "Documents/Diary/x.md".into()),
            str_under("folder", format!("{d}/diary/")),
            str_under("path", "../cowork-diary-extras/x.md".into()),
            str_under("uri", "file:///home/x/Diary/a.md".into()),
            str_under("path", "~/Diary".into()),
            // Decoding.
            str_under("path", "%ff/Noevia Brain/x".into()),
            str_under("path", "%ff%fe/Noevia%20Brain/x".into()),
            str_under("path", layered("Noevia%20Brain/x", 5)),
            str_under("path", layered("x/Noevia%20Brain", 8)),
            str_under("path", "a/Noevia%00 Brain/x".into()),
            str_under("path", "a/Noe\u{0}via Brain/x".into()),
            str_under("path", "a/Noevia Brain./x".into()),
            str_under("path", "a/Noevia Brain.. /x".into()),
            str_under("path", "a/Noevia Brain /x".into()),
            str_under("path", "a/Noevia Brain%2e/x".into()),
            // Past the decode cap: refused whatever it holds.
            str_under("path", layered("a%2Fb", DECODE_LAYERS + 1)),
            // Nested and listed.
            (
                "nested object".into(),
                obj(
                    "options",
                    obj("where", JValue::Str("Noevia Brain/x".into())),
                ),
            ),
            (
                "nested under a path key".into(),
                obj("path", obj("inner", JValue::Str("Noevia Brain/x".into()))),
            ),
            (
                "array of paths".into(),
                obj(
                    "paths",
                    JValue::Arr(vec![
                        JValue::Str("projects/p/a.md".into()),
                        JValue::Str("Noevia Brain/pages/a.md".into()),
                    ]),
                ),
            ),
            (
                "array of arrays".into(),
                obj(
                    "x",
                    JValue::Arr(vec![JValue::Arr(vec![JValue::Str(
                        "a/Noevia Brain".into(),
                    )])]),
                ),
            ),
            // JSON inside a string, once or twice.
            str_under("payload", r#"{"path":"Noevia Brain/x"}"#.into()),
            str_under("payload", r#"[{"deep":["a/Noevia Brain/x"]}]"#.into()),
            str_under(
                "payload",
                r#"{"inner":"{\"path\":\"Noevia Brain/x\"}"}"#.into(),
            ),
        ];
        #[cfg(unix)]
        {
            rows.push(str_under(
                "path",
                format!("{}/pages/a.md", s.link.display()),
            ));
            // A symlink inside a project, then `..`: the system sends it into the Brain.
            rows.push(str_under("path", "projects/p/l/../a.md".into()));
            rows.push(str_under("path", format!("{d}/projects/p/l/../a.md")));
            rows.push(str_under("uri", "projects/p/l/a.md".into()));
            rows.push(str_under("path", "p/l/../a.md".into()));
        }
        rows
    }

    fn plain_args(s: &Setup) -> Vec<(String, JValue)> {
        let d = s.user_dir.display().to_string();
        let row = |key: &str, v: String| (format!("{key}={v}"), args(key, &v));
        vec![
            row("path", format!("{d}/projects/p/notes.md")),
            row("file", "projects/p/readme.md".into()),
            row("dir", "/srv/data/reports/".into()),
            row("uri", format!("file://{d}/projects/p/x.txt")),
            row("url", "https://example.com/page".into()),
            row("query", "Noevia Brain notes".into()),
            row("path", "brain/notes.md".into()),
            // A plain word is not a Diary path.
            row("source", "diary".into()),
            row("query", "my diary entries".into()),
            row("project", "Diary".into()),
            row("path", "100%".into()),
            row("path", "a%zzb/c.md".into()),
            row("path", "projects/p/a.md".into()),
            (
                "array".into(),
                obj(
                    "paths",
                    JValue::Arr(vec![JValue::Str("a.md".into()), JValue::Num(3.0)]),
                ),
            ),
            (
                "json text".into(),
                args("payload", r#"{"path":"projects/p/a.md"}"#),
            ),
            ("number".into(), obj("limit", JValue::Num(5.0))),
        ]
    }

    #[test]
    fn a_cloud_turn_is_refused_every_shape_and_a_local_turn_is_not() {
        let s = setup();
        for (label, a) in private_args(&s) {
            for local in [None, Some(false)] {
                assert_eq!(
                    brain_path_refusal(local, Some(&s.user_dir), &a),
                    Some(REFUSAL),
                    "{label} local={local:?}"
                );
            }
            assert_eq!(
                brain_path_refusal(Some(true), Some(&s.user_dir), &a),
                None,
                "local turn: {label}"
            );
        }
    }

    #[test]
    fn the_names_alone_refuse_when_the_account_folder_is_not_known() {
        let s = setup();
        for (label, a) in private_args(&s) {
            let needs_fs = label.contains("innocent")
                || label.contains("projects/p/l")
                || label.contains("p/l/");
            if needs_fs {
                continue;
            }
            assert_eq!(brain_path_refusal(None, None, &a), Some(REFUSAL), "{label}");
        }
    }

    #[test]
    fn an_ordinary_argument_is_untouched_on_every_turn() {
        let s = setup();
        for (label, a) in plain_args(&s) {
            for local in [None, Some(false), Some(true)] {
                assert_eq!(
                    brain_path_refusal(local, Some(&s.user_dir), &a),
                    None,
                    "{label} local={local:?}"
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_then_dot_dot_goes_where_the_system_sends_it() {
        let s = setup();
        // Folded lexically, `projects/p/l/../a.md` is `projects/p/a.md`: not private. The system sends it into
        // the Brain's pages folder's parent.
        let a = args("path", "projects/p/l/../a.md");
        assert_eq!(
            brain_path_refusal(None, Some(&s.user_dir), &a),
            Some(REFUSAL)
        );
        // The same value for a project path that is a plain folder is fine.
        let b = args("path", "projects/p/../p/a.md");
        assert_eq!(brain_path_refusal(None, Some(&s.user_dir), &b), None);
    }

    #[test]
    fn the_diary_names_need_a_path() {
        let s = setup();
        let cloud = |v: &str| brain_path_refusal(None, Some(&s.user_dir), &args("source", v));
        assert_eq!(cloud("Documents/Diary/x.md"), Some(REFUSAL));
        assert_eq!(cloud("diary"), None);
        assert_eq!(cloud("Diary"), None);
        let local = brain_path_refusal(
            Some(true),
            Some(&s.user_dir),
            &args("path", "Documents/Diary/x.md"),
        );
        assert_eq!(local, None);
    }

    #[test]
    fn the_refusal_names_no_path() {
        assert!(!REFUSAL.contains('/'));
        assert!(!REFUSAL.to_lowercase().contains("brain"));
    }

    #[test]
    fn diary_and_novie_private_home_paths_are_refused() {
        let s = setup();
        let cloud = |v: &str| brain_path_refusal(None, Some(&s.user_dir), &args("path", v));
        assert_eq!(cloud("synthetic/noevia-diary/entries/2026.md"), Some(REFUSAL));
        assert_eq!(cloud("synthetic/diaryro/day.md"), Some(REFUSAL));
        assert_eq!(cloud("synthetic/home/novie/memory.md"), Some(REFUSAL));
        assert_eq!(cloud("~/novie-home/notes.md"), Some(REFUSAL));
        assert_eq!(cloud("../novie-dreams/entry.md"), Some(REFUSAL));
        // Plain non-path words remain allowed.
        assert_eq!(cloud("novie"), None);
    }
}
