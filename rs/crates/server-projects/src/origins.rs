//! Who wrote a project's file, as far as anybody can say. The Code import takes a project's files to a coding assistant
//! that may run elsewhere, so what a chat wrote after it had read the Diary must never go in, and nothing in the
//! project list says which files those are.
//!
//! One small file per project, `project-origins/<sha256 of the id>.json`, only for noevia:
//! `{version, files: {<name>: {by, diary}}, diary: [<sha256 of a text>], full}`. Beside the list and not in it, so that
//! no page, export or older version meets it; an older version ignores it, and what it writes meanwhile has no origin.
//!
//! - An upload is the person's (`person`).
//! - A tool's file is `tool`, and `diary` unless the caller has shown that the chat never touched the Diary. The text's
//!   hash is kept too, so the same text under another name, or coming back from the storage, is still known.
//! - A tool that adds to a file takes over what was there: Diary stays Diary, unknown stays unknown.
//!
//! Whatever can't be read or doesn't fit counts as Diary.
use js_json::{wtf16, JValue};
use std::path::{Path, PathBuf};

const VERSION: f64 = 1.0;
/// Hashes kept a project. Past that every file counts as the Diary's ([`Origin::Diary`]).
const MAX_HASHES: usize = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Uploaded by the person.
    Person,
    /// Copied from a linked storage folder; whether that is the Diary's is `diary_folder`'s question.
    Folder,
    /// Written by a chat that never touched the Diary.
    Tool,
    /// From before origins were kept, or added to such a file.
    Unknown,
    /// Written by a chat that used the Diary, or that can't be shown not to have.
    Diary,
}

/// Who writes a file now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Writer {
    Person,
    /// `clean`: the chat is known not to have touched the Diary. `adds`: some of the old text is still in the new one.
    Tool { clean: bool, adds: bool },
}

pub fn path(dir: &Path, project: &str) -> PathBuf {
    let name = format!("{}.json", crate::uploads_ingest::sha_hex(project.as_bytes()));
    dir.join("project-origins").join(name)
}

/// `Ok(None)`: none was ever kept.
fn read(dir: &Path, project: &str) -> Result<Option<JValue>, ()> {
    match crate::store::read_json(&path(dir, project)) {
        Ok(None) => Ok(None),
        Ok(Some(v)) if v.get("version").as_num() == Some(VERSION) && v.get("files").is_object() => {
            Ok(Some(v))
        }
        Ok(Some(_)) | Err(_) => Err(()),
    }
}

fn hash(text: &str) -> String {
    crate::uploads_ingest::sha_hex(text.as_bytes())
}

fn hashes(ledger: &JValue) -> &[JValue] {
    match ledger.get("diary") {
        JValue::Arr(h) => h,
        _ => &[],
    }
}

/// Of a file of the project's list with this text.
pub fn of(dir: &Path, project: &str, file: &JValue, text: &str) -> Origin {
    let Ok(ledger) = read(dir, project) else {
        return Origin::Diary;
    };
    let plain = if file.get("source").truthy() {
        Origin::Folder
    } else {
        Origin::Unknown
    };
    let Some(ledger) = ledger else { return plain };
    let known = hash(text);
    if ledger.get("full").truthy() || hashes(&ledger).iter().any(|h| h.as_str() == Some(&known)) {
        return Origin::Diary;
    }
    let entry = ledger
        .get("files")
        .get(file.get("name").as_str().unwrap_or(""));
    match (entry.get("by").as_str(), entry.get("diary").as_bool()) {
        (_, Some(true)) => Origin::Diary,
        (Some("person"), _) => Origin::Person,
        (Some("tool"), Some(false)) => Origin::Tool,
        (Some(_), _) => Origin::Unknown,
        (None, _) => plain,
    }
}

/// Keeps who wrote `name` with this text, before the project list says so. `was` is the file it takes the place of or adds
/// to, with its text. `Err`: it couldn't be kept.
pub fn note(
    dir: &Path,
    project: &str,
    name: &str,
    text: &str,
    writer: Writer,
    was: Option<(&JValue, &str)>,
) -> Result<(), ()> {
    let before = match (writer, was) {
        (Writer::Tool { adds: true, .. }, Some((file, old))) => Some(of(dir, project, file, old)),
        _ => None,
    };
    let (by, diary) = match (writer, before) {
        (Writer::Person, _) => ("person", false),
        (Writer::Tool { clean: false, .. }, _) | (_, Some(Origin::Diary)) => ("tool", true),
        (_, Some(Origin::Unknown)) => ("unknown", false),
        _ => ("tool", false),
    };
    let mut ledger = read(dir, project)?.unwrap_or_else(|| {
        JValue::obj([
            ("version", JValue::Num(VERSION)),
            ("files", JValue::Obj(Vec::new())),
            ("diary", JValue::Arr(Vec::new())),
        ])
    });
    let entry = JValue::obj([("by", JValue::from(by)), ("diary", JValue::Bool(diary))]);
    let mut files = ledger.get("files").clone();
    crate::store::set(&mut files, name, entry);
    crate::store::set(&mut ledger, "files", files);
    if diary {
        let mut kept = hashes(&ledger).to_vec();
        let new = hash(text);
        if !kept.iter().any(|h| h.as_str() == Some(&new)) {
            if kept.len() >= MAX_HASHES {
                crate::store::set(&mut ledger, "full", JValue::Bool(true));
            } else {
                kept.push(JValue::Str(new));
            }
        }
        crate::store::set(&mut ledger, "diary", JValue::Arr(kept));
    }
    let file = path(dir, project);
    let parent = file.parent().ok_or(())?;
    crate::store::create_dirs_below(dir, parent).map_err(|_| ())?;
    let body = wtf16::stringify(&ledger).ok_or(())?;
    crate::transcript::write_atomic(&file, &body).map_err(|_| ())
}

/// The project is gone.
pub fn forget(dir: &Path, project: &str) {
    let _ = std::fs::remove_file(path(dir, project));
    let _ = std::fs::remove_dir(dir.join("project-origins"));
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn file(name: &str, source: Option<&str>) -> JValue {
        let mut f = JValue::obj([("name", JValue::from(name))]);
        if let Some(s) = source {
            crate::store::set(&mut f, "source", JValue::from(s));
        }
        f
    }

    const CLEAN: Writer = Writer::Tool { clean: true, adds: false };
    const DIRTY: Writer = Writer::Tool { clean: false, adds: false };
    const ADDS: Writer = Writer::Tool { clean: true, adds: true };

    #[test]
    fn each_writer_is_remembered_and_nothing_known_is_unknown() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let a = file("a.md", None);
        assert_eq!(of(dir, "p", &a, "x"), Origin::Unknown);
        assert_eq!(of(dir, "p", &file("a.md", Some("Docs")), "x"), Origin::Folder);
        note(dir, "p", "a.md", "x", Writer::Person, None).unwrap();
        note(dir, "p", "b.md", "y", CLEAN, None).unwrap();
        note(dir, "p", "c.md", "z", DIRTY, None).unwrap();
        assert_eq!(of(dir, "p", &a, "x"), Origin::Person);
        assert_eq!(of(dir, "p", &file("b.md", None), "y"), Origin::Tool);
        assert_eq!(of(dir, "p", &file("c.md", None), "z"), Origin::Diary);
        // Another project knows nothing of it.
        assert_eq!(of(dir, "q", &a, "x"), Origin::Unknown);
    }

    #[test]
    fn diary_text_is_known_under_any_name_and_wherever_it_comes_back_from() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        note(dir, "p", "c.md", "a day", DIRTY, None).unwrap();
        assert_eq!(of(dir, "p", &file("other.md", None), "a day"), Origin::Diary);
        let back = file("Docs/c2.md", Some("Docs"));
        assert_eq!(of(dir, "p", &back, "a day"), Origin::Diary);
        note(dir, "p", "mine.md", "a day", Writer::Person, None).unwrap();
        assert_eq!(of(dir, "p", &file("mine.md", None), "a day"), Origin::Diary);
        // The same name with another text of the person's own is theirs again.
        note(dir, "p", "c.md", "my own", Writer::Person, None).unwrap();
        assert_eq!(of(dir, "p", &file("c.md", None), "my own"), Origin::Person);
    }

    #[test]
    fn what_is_added_to_keeps_its_origin() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let (c, old) = (file("c.md", None), file("old.md", None));
        note(dir, "p", "c.md", "a day", DIRTY, None).unwrap();
        note(dir, "p", "c.md", "a day, more", ADDS, Some((&c, "a day"))).unwrap();
        assert_eq!(of(dir, "p", &c, "a day, more"), Origin::Diary);
        note(dir, "p", "old.md", "x, more", ADDS, Some((&old, "x"))).unwrap();
        assert_eq!(of(dir, "p", &old, "x, more"), Origin::Unknown);
    }

    #[test]
    fn a_list_that_cannot_be_read_or_is_full_lets_nothing_out() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        note(dir, "p", "a.md", "x", Writer::Person, None).unwrap();
        for bad in ["{ no", "[]", r#"{"version":2,"files":{}}"#, r#"{"version":1,"files":{},"diary":[],"full":true}"#] {
            std::fs::write(path(dir, "p"), bad).unwrap();
            assert_eq!(of(dir, "p", &file("a.md", None), "x"), Origin::Diary, "{bad}");
        }
        std::fs::write(path(dir, "p"), "{ no").unwrap();
        assert!(note(dir, "p", "a.md", "x", DIRTY, None).is_err());
        forget(dir, "p");
        assert!(!dir.join("project-origins").exists());
    }
}
