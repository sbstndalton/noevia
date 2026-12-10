//! Defence in depth for the account's private folders: a tool call on a turn that is not provably local is
//! refused when one of its path-like arguments is at or under the account's Noevia Brain folder
//! (`chat_graph::FOLDER` under the account's workspace directory) or names a Diary folder.
//!
//! No model-callable tool reads the local data directory today (the storage tools run over the person's
//! own storage, the project tools use the project's file list), so this is a default-deny net for tools
//! added later. It sits at the one place every MCP call passes (`mcp_call::execute`).
//!
//! A turn is local only when [`chat_graph::turn_may_read_brain`] says so (no provider row, no egress, the
//! frame says `localEngine`); the call carries that as `local_turn`, and a call that carries nothing is
//! not local. A local turn is never touched here. Nothing about the path or its content is logged.
use js_json::JValue;
use std::path::{Component, Path, PathBuf};

/// What the model gets for a refused call.
pub const REFUSAL: &str =
    "That folder is private to this account and is not available to this model.";

/// Folder names that are the Diary's, compared lowercased and whole-segment.
const DIARY_SEGMENTS: [&str; 2] = ["diary", "cowork-diary-extras"];

/// The refusal text when the call must not run, else `None`.
///
/// `local_turn`: `Some(true)` only for a turn that stays on the box; `None` and `Some(false)` are not local.
/// `user_dir`: the account's workspace directory, when known, so a path is also compared with the real
/// Brain root and a symlink into it is followed.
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
    visit(arguments, None, &mut |path| {
        found = found || is_private(path, user_dir);
    });
    found.then_some(REFUSAL)
}

/// Calls `f` for every string argument whose key looks like a path (any depth), and for the elements of
/// an array under such a key.
fn visit(value: &JValue, key: Option<&str>, f: &mut dyn FnMut(&str)) {
    match value {
        JValue::Str(s) if key.is_some_and(|k| path_key(k, s)) => f(s),
        JValue::Obj(items) => {
            for (k, v) in items {
                visit(v, Some(k.as_str()), f);
            }
        }
        JValue::Arr(items) => {
            for v in items {
                visit(v, key, f);
            }
        }
        _ => {}
    }
}

/// Whether `key` names a path, file, folder or address; for an address only a `file:` one counts.
fn path_key(key: &str, value: &str) -> bool {
    let k = key.to_ascii_lowercase();
    if k.contains("url") || k.contains("uri") {
        return value.is_empty() || value.trim_start().to_ascii_lowercase().starts_with("file:");
    }
    [
        "path", "file", "dir", "folder", "root", "src", "dest", "source", "target", "location",
    ]
    .iter()
    .any(|w| k.contains(w))
}

fn is_private(raw: &str, user_dir: Option<&Path>) -> bool {
    let text = clean(raw);
    if text.is_empty() {
        return false;
    }
    if private_segments(text.split('/')) {
        return true;
    }
    let Some(dir) = user_dir else {
        return false;
    };
    let candidate = PathBuf::from(&text);
    let absolute = if candidate.is_absolute() {
        candidate
    } else {
        dir.join(candidate)
    };
    let resolved = resolve(&absolute);
    // The real segments of what it is (a symlink into the Brain shows its target's names).
    if private_segments(resolved.components().filter_map(|c| match c {
        Component::Normal(n) => n.to_str(),
        _ => None,
    })) {
        return true;
    }
    let root = resolve(&dir.join(crate::chat_graph::FOLDER));
    lower(&resolved).starts_with(&format!("{}/", lower(&root).trim_end_matches('/')))
        || lower(&resolved) == lower(&root)
}

fn lower(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/").to_lowercase()
}

fn private_segments<'a>(segments: impl Iterator<Item = &'a str>) -> bool {
    segments.map(str::trim).any(|s| {
        let l = s.to_lowercase();
        l == crate::chat_graph::FOLDER.to_lowercase() || DIARY_SEGMENTS.contains(&l.as_str())
    })
}

/// The value as a plain `/` path: percent escapes decoded (up to three layers), a `file:` address reduced to
/// its path, backslashes turned into `/`.
fn clean(raw: &str) -> String {
    let mut text = raw.trim().to_owned();
    for _ in 0..3 {
        match decode(&text) {
            Some(next) if next != text => text = next,
            _ => break,
        }
    }
    let mut text = text.replace('\\', "/");
    if text.len() >= 5 && text[..5].eq_ignore_ascii_case("file:") {
        let rest = text[5..].trim_start_matches('/');
        // file://host/a/b: the first segment is the host, which is not part of the path; file:///a keeps `/a`.
        let had_authority = text[5..].starts_with("//") && !text[5..].starts_with("///");
        text = if had_authority {
            rest.split_once('/')
                .map_or(String::new(), |(_, p)| format!("/{p}"))
        } else {
            format!("/{rest}")
        };
    }
    text
}

fn decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok()?;
            if let Ok(v) = u8::from_str_radix(hex, 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// Lexically normalised (`.` and `..` folded), then its real path when it exists. For a path that does not
/// exist, the longest existing parent is resolved so a symlinked folder above it is still followed.
fn resolve(path: &Path) -> PathBuf {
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
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut head = lexical.clone();
    loop {
        if let Ok(real) = std::fs::canonicalize(&head) {
            let mut out = real;
            for part in tail.iter().rev() {
                out.push(part);
            }
            return out;
        }
        match (head.file_name().map(ToOwned::to_owned), head.parent()) {
            (Some(name), Some(parent)) => {
                tail.push(name);
                head = parent.to_path_buf();
            }
            _ => return lexical,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    const UID: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";

    fn args(key: &str, value: &str) -> JValue {
        JValue::Obj(vec![(key.to_owned(), JValue::Str(value.to_owned()))])
    }

    struct Setup {
        _tmp: tempfile::TempDir,
        user_dir: PathBuf,
        link: PathBuf,
    }

    fn setup() -> Setup {
        let tmp = tempfile::tempdir().unwrap();
        let user_dir = tmp.path().join("users").join(UID);
        std::fs::create_dir_all(user_dir.join("Noevia Brain").join("pages")).unwrap();
        std::fs::write(
            user_dir.join("Noevia Brain").join("pages").join("a.md"),
            "x",
        )
        .unwrap();
        std::fs::create_dir_all(user_dir.join("projects").join("p")).unwrap();
        let elsewhere = tmp.path().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let link = elsewhere.join("innocent");
        #[cfg(unix)]
        std::os::unix::fs::symlink(user_dir.join("Noevia Brain"), &link).unwrap();
        Setup {
            _tmp: tmp,
            user_dir,
            link,
        }
    }

    /// Spellings that name the Brain or the Diary, each with the key it arrives under.
    fn private_spellings(s: &Setup) -> Vec<(&'static str, String)> {
        let d = s.user_dir.display().to_string();
        let mut rows = vec![
            ("path", format!("{d}/Noevia Brain/pages/a.md")),
            ("file", "Noevia Brain/pages/a.md".to_owned()),
            ("path", format!("{d}/projects/../Noevia Brain/pages")),
            ("path", format!("{d}/noevia brain/PAGES/a.md")),
            ("dir", format!("{d}/NOEVIA BRAIN/")),
            ("folder", format!("{d}/Noevia Brain")),
            ("path", format!("{d}/Noevia%20Brain/pages")),
            ("path", format!("{d}\\Noevia Brain\\pages")),
            ("uri", format!("file://{d}/Noevia%20Brain/pages/a.md")),
            ("url", format!("file://localhost{d}/Noevia Brain/x")),
            ("path", "Diary/2025-01-01.md".to_owned()),
            ("folder", format!("{d}/diary/")),
            ("path", "../cowork-diary-extras/x.md".to_owned()),
            ("path", "%252e%252e/Noevia%2520Brain/x".to_owned()),
        ];
        #[cfg(unix)]
        rows.push(("path", format!("{}/pages/a.md", s.link.display())));
        rows
    }

    fn plain_spellings(s: &Setup) -> Vec<(&'static str, String)> {
        let d = s.user_dir.display().to_string();
        vec![
            ("path", format!("{d}/projects/p/notes.md")),
            ("file", "projects/p/readme.md".to_owned()),
            ("dir", "/srv/data/reports/".to_owned()),
            ("uri", format!("file://{d}/projects/p/x.txt")),
            ("url", "https://example.com/Noevia Brain".to_owned()),
            ("query", "Noevia Brain".to_owned()),
            ("path", "brain/notes.md".to_owned()),
        ]
    }

    #[test]
    fn a_cloud_turn_is_refused_every_spelling_and_a_local_turn_is_not() {
        let s = setup();
        for (key, value) in private_spellings(&s) {
            let a = args(key, &value);
            for local in [None, Some(false)] {
                assert_eq!(
                    brain_path_refusal(local, Some(&s.user_dir), &a),
                    Some(REFUSAL),
                    "{key}={value} local={local:?}"
                );
                // Without the account's folder known, the names alone still refuse.
                if !value.contains("innocent") {
                    assert_eq!(
                        brain_path_refusal(local, None, &a),
                        Some(REFUSAL),
                        "{key}={value}"
                    );
                }
            }
            assert_eq!(
                brain_path_refusal(Some(true), Some(&s.user_dir), &a),
                None,
                "local turn {key}={value}"
            );
        }
    }

    #[test]
    fn an_ordinary_path_is_untouched_on_every_turn() {
        let s = setup();
        for (key, value) in plain_spellings(&s) {
            let a = args(key, &value);
            for local in [None, Some(false), Some(true)] {
                assert_eq!(
                    brain_path_refusal(local, Some(&s.user_dir), &a),
                    None,
                    "{key}={value} local={local:?}"
                );
            }
        }
    }

    #[test]
    fn nested_and_listed_arguments_are_checked_too() {
        let s = setup();
        let nested = js_json::parse(
            r#"{"options":{"paths":["projects/p/a.md","Noevia Brain/pages/a.md"]},"limit":3}"#,
        )
        .unwrap();
        assert_eq!(
            brain_path_refusal(None, Some(&s.user_dir), &nested),
            Some(REFUSAL)
        );
        let fine =
            js_json::parse(r#"{"options":{"paths":["projects/p/a.md"]},"limit":3}"#).unwrap();
        assert_eq!(brain_path_refusal(None, Some(&s.user_dir), &fine), None);
    }

    #[test]
    fn the_refusal_names_no_path() {
        assert!(!REFUSAL.contains('/'));
        assert!(!REFUSAL.to_lowercase().contains("brain"));
    }
}
