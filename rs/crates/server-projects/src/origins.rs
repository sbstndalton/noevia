//! Who wrote a project's file, as far as anybody can say. The Code import takes a project's files to a coding assistant,
//! and what a chat wrote may hold what it had read in the Diary; nothing in the project list says which files those are.
//!
//! Every way that writes a file passes one of two doors (tests/origins_doors.rs in noevia-server lists them all):
//!
//! - [`tool`] and [`call`], BEFORE the bytes go anywhere: `project-origins/written`, one list for the account, a line a mark:
//!   the hash of the text, of its bytes, of its name in the project and of its path in the storage. Lines are only ever
//!   added. Can't be kept: the caller must not write. Nobody asks what the chat had read: a tool's file is a tool's.
//! - [`person`], after an upload in the browser: `project-origins/<sha256 of the project's id>.json`,
//!   `{version, files: {<name>: {bytes, text}}}`. It says that this content under this name is his, not that the name is.
//!
//! So an answer can only get worse: a mark stays, a yes ends with its content. Beside the project list and not in it, so
//! that no page, export or older version meets either. Whatever can't be read, or is full, counts as a tool's.
use crate::uploads_ingest::sha_hex;
use js_json::{wtf16, JValue};
use std::collections::{BTreeSet, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

const VERSION: f64 = 2.0;
const DIR: &str = "project-origins";
const WRITTEN: &str = "written";
const HEAD: &str = "noevia-written-1";
/// Half a million marks. Past that no more are kept, and every file counts as a tool's.
const MAX_WRITTEN: u64 = 32 * 1024 * 1024;
/// Marks one tool call may leave; one that would need more is not run.
const MAX_MARKS: usize = 4000;
/// Longer than any path in a storage.
const MAX_PATH: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Uploaded by the person, and still what they uploaded.
    Person,
    /// Has a storage folder as its source, and no tool is known to have written it there. Whether the folder is the Diary's
    /// is `diary_folder`'s question, and whether noevia writes there itself `code_import`'s.
    Folder,
    /// No record of it; or a linked file, once a tool wrote somewhere nobody can name.
    Unknown,
    /// A tool of noevia's wrote it, or that can't be ruled out.
    Tool,
}

/// Who wrote a file could not be kept, so it must not be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotKept;

/// What a tool's caller says when a write isn't made for that.
pub const NOT_KEPT: &str =
    "noevia could not note who wrote this file, so nothing was written. Try again shortly.";

fn path(dir: &Path, project: &str) -> PathBuf {
    dir.join(DIR)
        .join(format!("{}.json", sha_hex(project.as_bytes())))
}

fn written_path(dir: &Path) -> PathBuf {
    dir.join(DIR).join(WRITTEN)
}

// ── marks ───────────────────────────────────────────────────────────────────────────────────

/// The same text after a storage or an editor changed its line ends or its last line.
fn text_mark(text: &str) -> String {
    let plain = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    sha_hex(format!("text\0{}", plain.trim_end()).as_bytes())
}

/// Of the whole file, as `attachment.id` and `document.byteHash` name it.
fn bytes_mark(sha: &str) -> String {
    sha_hex(format!("bytes\0{sha}").as_bytes())
}

/// As a storage that doesn't tell capitals apart sees it.
fn folded(path: &str) -> String {
    let parts = path.split('/').filter(|p| !matches!(*p, "" | "."));
    let path = parts.collect::<Vec<_>>().join("/");
    path.nfc().collect::<String>().to_lowercase()
}

fn name_mark(project: &str, name: &str) -> String {
    sha_hex(format!("name\0{project}\0{}", folded(name)).as_bytes())
}

fn path_mark(path: &str) -> String {
    sha_hex(format!("path\0{}", folded(path)).as_bytes())
}

/// The project list keeps this much of a file's text (upload.rs, sync.rs).
const LISTED: usize = 200_000;

/// A tool wrote somewhere nobody can name: from now on every file of a linked folder may be the one.
fn anywhere_mark() -> String {
    sha_hex(b"anywhere")
}

/// The marks of a text a tool writes, whatever the file is called.
fn of_text(text: &str) -> Vec<String> {
    let mut marks = vec![text_mark(text), bytes_mark(&sha_hex(text.as_bytes()))];
    if text.len() > LISTED {
        marks.push(text_mark(&wtf16::slice(text, LISTED)));
    }
    marks
}

/// One writer at a time, so that two never repair the same end.
static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Adds the marks and waits until they are on the disk. What the list already holds is added again: looking would cost
/// more than the line.
fn keep(dir: &Path, marks: &BTreeSet<String>) -> Result<(), NotKept> {
    use std::os::unix::fs::OpenOptionsExt;
    let _one = ONE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let add = || -> std::io::Result<()> {
        crate::store::create_dirs_below(dir, &dir.join(DIR))?;
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .mode(0o600)
            .open(written_path(dir))?;
        let mut len = file.metadata()?.len();
        if len >= MAX_WRITTEN {
            // Read as full from now on, which says more than any mark.
            return Ok(());
        }
        // The end of a write that was cut off: its file was never written.
        if len > 0 {
            let tail = len.min(256);
            file.seek(SeekFrom::Start(len - tail))?;
            let mut end = Vec::new();
            file.read_to_end(&mut end)?;
            let whole = end.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
            if whole < end.len() {
                len -= (end.len() - whole) as u64;
                file.set_len(len)?;
            }
        }
        let mut lines = String::new();
        if len == 0 {
            lines.push_str(HEAD);
            lines.push('\n');
        }
        for mark in marks {
            lines.push_str(mark);
            lines.push('\n');
        }
        file.write_all(lines.as_bytes())?;
        file.sync_data()
    };
    add().map_err(|e| {
        eprintln!("[origins] who wrote a file could not be kept: {:?}", e.kind());
        NotKept
    })
}

// ── the two doors ───────────────────────────────────────────────────────────────────────────

/// A tool or a model is about to write `text` into the project as `name`; `None`: only the name wasn't known before.
/// `Err`: it must not.
pub fn tool(dir: &Path, project: &str, name: &str, text: Option<&str>) -> Result<(), NotKept> {
    let mut marks = BTreeSet::from([name_mark(project, name), path_mark(name)]);
    marks.extend(text.into_iter().flat_map(of_text));
    keep(dir, &marks)
}

/// A tool call that writes somewhere is about to be made with these arguments: the storage tools' or another server's.
/// Which argument is the text and which the path only that tool knows, so each counts as both. `named`: the caller knows
/// this tool, and that the arguments name the only file it writes. Any other may have written any file of the storage, so
/// that no linked file is known to be the person's afterwards. `Err`: it must not be made.
pub fn call(dir: &Path, arguments: &JValue, named: bool) -> Result<(), NotKept> {
    let mut texts = Vec::new();
    strings(arguments, 0, &mut texts)?;
    let mut marks = BTreeSet::new();
    if !named {
        marks.insert(anywhere_mark());
    }
    let mut names = Vec::new();
    for text in texts {
        marks.extend(of_text(text));
        // A file's bytes in base64.
        let packed = text.trim();
        if packed.len() >= 4 && packed.len() & 3 == 0 && packed.bytes().all(in_base64) {
            let bytes = crate::js::base64_loose(packed);
            marks.insert(bytes_mark(&sha_hex(&bytes)));
            if let Ok(inner) = std::str::from_utf8(&bytes) {
                marks.insert(text_mark(inner));
            }
        }
        if !text.is_empty() && text.len() <= MAX_PATH && !text.contains('\n') {
            // The tool's storage may begin further up than the connection: the ends of the path count as well.
            let mut rest = Some(text);
            for _ in 0..32 {
                let Some(path) = rest else { break };
                marks.insert(path_mark(path));
                rest = path.split_once('/').map(|(_, r)| r);
            }
            names.push(text);
        }
        if marks.len() > MAX_MARKS {
            return Err(NotKept);
        }
    }
    // A folder and a name in two arguments.
    if names.len() <= 16 {
        for folder in &names {
            marks.extend(names.iter().map(|n| path_mark(&format!("{folder}/{n}"))));
        }
    }
    if marks.is_empty() {
        return Ok(());
    }
    keep(dir, &marks)
}

fn in_base64(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=')
}

fn strings<'a>(v: &'a JValue, depth: usize, out: &mut Vec<&'a str>) -> Result<(), NotKept> {
    if depth > 64 || out.len() > MAX_MARKS {
        return Err(NotKept);
    }
    match v {
        JValue::Str(s) => out.push(s),
        JValue::Arr(all) => {
            for v in all {
                strings(v, depth + 1, out)?;
            }
        }
        JValue::Obj(all) => {
            for (_, v) in all {
                strings(v, depth + 1, out)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// The person uploaded `file`, as it is in the project's list now. `text`: its own, if it has one already.
pub fn person(
    dir: &Path,
    project: &str,
    file: &JValue,
    text: Option<&str>,
) -> Result<(), NotKept> {
    let at = path(dir, project);
    let mut ledger = read(&at)?.unwrap_or_else(|| {
        JValue::obj([
            ("version", JValue::Num(VERSION)),
            ("files", JValue::Obj(Vec::new())),
        ])
    });
    let or_null = |v: Option<String>| v.map_or(JValue::Null, JValue::Str);
    let entry = JValue::obj([
        ("bytes", or_null(whole(file).map(str::to_owned))),
        ("text", or_null(text.map(|t| sha_hex(t.as_bytes())))),
    ]);
    let name = file.get("name").as_str().ok_or(NotKept)?;
    let mut files = ledger.get("files").clone();
    crate::store::set(&mut files, name, entry);
    crate::store::set(&mut ledger, "files", files);
    crate::store::create_dirs_below(dir, &dir.join(DIR)).map_err(|_| NotKept)?;
    let body = wtf16::stringify(&ledger).ok_or(NotKept)?;
    crate::transcript::write_atomic(&at, &body).map_err(|_| NotKept)
}

/// `Ok(None)`: none was ever kept.
fn read(file: &Path) -> Result<Option<JValue>, NotKept> {
    match crate::store::read_json_strict(file) {
        Ok(None) => Ok(None),
        Ok(Some(v))
            if v.get("version").as_num() == Some(VERSION)
                && matches!(v.get("files"), JValue::Obj(_)) =>
        {
            Ok(Some(v))
        }
        Ok(Some(_)) | Err(_) => Err(NotKept),
    }
}

/// The hash of the original that is kept of this file, in the order `code_import` takes it.
fn whole(file: &JValue) -> Option<&str> {
    let of = |v: &JValue| v.as_str().map(str::len) == Some(64);
    let (upload, document) = (
        file.get("attachment").get("id"),
        file.get("document").get("byteHash"),
    );
    [upload, document]
        .into_iter()
        .find(|v| of(v))
        .and_then(JValue::as_str)
}

// ── the question ────────────────────────────────────────────────────────────────────────────

/// All that is known, read once for a look at a whole project.
pub struct Known {
    project: String,
    his: JValue,
    /// `None`: can't be read, or is full.
    written: Option<HashSet<String>>,
}

impl Known {
    pub fn read(dir: &Path, project: &str) -> Known {
        let his = read(&path(dir, project));
        let written = written(&written_path(dir)).ok().filter(|_| his.is_ok());
        Known {
            project: project.to_owned(),
            his: his.ok().flatten().unwrap_or(JValue::Null),
            written,
        }
    }

    /// Of a file of the project's list with this text.
    pub fn of(&self, file: &JValue, text: &str) -> Origin {
        let Some(written) = &self.written else {
            return Origin::Tool;
        };
        let name = file.get("name").as_str().unwrap_or("");
        let whole = whole(file);
        // What a tool wrote stays a tool's under any name, whoever brings it.
        if written.contains(&text_mark(text)) && !text.trim().is_empty()
            || whole.is_some_and(|sha| written.contains(&bytes_mark(sha)))
        {
            return Origin::Tool;
        }
        let his = self.his.get("files").get(name);
        // What would be copied: the original, if there is one.
        let same = match whole {
            Some(sha) => his.get("bytes").as_str() == Some(sha),
            None => his.get("text").as_str() == Some(&sha_hex(text.as_bytes())),
        };
        if same {
            return Origin::Person;
        }
        let linked = file.get("source").truthy();
        // What a tool wrote here may have been changed since; it doesn't become anybody else's by that.
        if written.contains(&name_mark(&self.project, name))
            || linked && written.contains(&path_mark(name))
        {
            return Origin::Tool;
        }
        if linked && !written.contains(&anywhere_mark()) {
            Origin::Folder
        } else {
            Origin::Unknown
        }
    }
}

fn written(file: &Path) -> Result<HashSet<String>, NotKept> {
    match std::fs::metadata(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(HashSet::new()),
        Ok(m) if m.is_file() && m.len() < MAX_WRITTEN => {}
        _ => return Err(NotKept),
    }
    let all = std::fs::read_to_string(file).map_err(|_| NotKept)?;
    // Without a line end it was cut off, and its file never written.
    let Some((whole, _)) = all.rsplit_once('\n') else {
        return Ok(HashSet::new());
    };
    let mut lines = whole.split('\n');
    if lines.next() != Some(HEAD) {
        return Err(NotKept);
    }
    let hex = |l: &str| l.len() == 64 && l.bytes().all(|b| b.is_ascii_hexdigit());
    lines
        .map(|l| hex(l).then(|| l.to_owned()).ok_or(NotKept))
        .collect()
}

/// The project is gone. The account's list of what tools wrote stays: a copy may be in another project.
pub fn forget(dir: &Path, project: &str) {
    let _ = std::fs::remove_file(path(dir, project));
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn file(name: &str, source: Option<&str>) -> JValue {
        let mut f = JValue::obj([("name", JValue::from(name))]);
        if let Some(s) = source {
            crate::store::set(&mut f, "source", JValue::from(s));
        }
        f
    }

    fn of(dir: &Path, f: &JValue, text: &str) -> Origin {
        Known::read(dir, "p").of(f, text)
    }

    fn args(text: &str) -> JValue {
        js_json::parse(text).unwrap()
    }

    #[test]
    fn nothing_known_is_unknown_and_an_upload_is_his_as_long_as_it_is_that_upload() {
        let d = tempfile::tempdir().unwrap();
        let a = file("a.md", None);
        assert_eq!(of(d.path(), &a, "x"), Origin::Unknown);
        assert_eq!(of(d.path(), &file("a.md", Some("Docs")), "x"), Origin::Folder);
        person(d.path(), "p", &a, Some("x")).unwrap();
        assert_eq!(of(d.path(), &a, "x"), Origin::Person);
        // Another content under his name, his content under another name, another project.
        assert_eq!(of(d.path(), &a, "y"), Origin::Unknown);
        assert_eq!(of(d.path(), &file("b.md", None), "x"), Origin::Unknown);
        assert_eq!(Known::read(d.path(), "q").of(&a, "x"), Origin::Unknown);
    }

    #[test]
    fn an_original_counts_by_its_bytes_not_by_its_words() {
        let d = tempfile::tempdir().unwrap();
        let with = |sha: &str| {
            let mut f = file("r.pdf", None);
            let doc = JValue::obj([("byteHash", JValue::from(sha))]);
            crate::store::set(&mut f, "document", doc);
            f
        };
        let (one, two) = ("1".repeat(64), "2".repeat(64));
        person(d.path(), "p", &with(&one), None).unwrap();
        assert_eq!(of(d.path(), &with(&one), "read later"), Origin::Person);
        assert_eq!(of(d.path(), &with(&two), "read later"), Origin::Unknown);
        assert_eq!(of(d.path(), &file("r.pdf", None), ""), Origin::Unknown);
    }

    #[test]
    fn what_a_tool_wrote_stays_a_tools() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let a = file("a.md", None);
        person(dir, "p", &a, Some("his")).unwrap();
        // Noted, but the write came to nothing: his file is still his.
        tool(dir, "p", "a.md", Some("a day")).unwrap();
        assert_eq!(of(dir, &a, "his"), Origin::Person);
        // An edit, a full rewrite, a new file under another name, a copy in a linked folder, another project.
        for (name, source) in [("a.md", None), ("new.md", None), ("Docs/c.md", Some("Docs"))] {
            assert_eq!(of(dir, &file(name, source), "a day"), Origin::Tool, "{name}");
        }
        assert_eq!(Known::read(dir, "q").of(&a, "a day"), Origin::Tool);
        // The same text with other line ends, or uploaded by him.
        assert_eq!(of(dir, &file("n.md", None), "\u{feff}a day\r\n"), Origin::Tool);
        person(dir, "p", &file("n.md", None), Some("a day")).unwrap();
        assert_eq!(of(dir, &file("n.md", None), "a day"), Origin::Tool);
        // Changed by hand afterwards: its name still says it.
        assert_eq!(of(dir, &a, "a day, changed"), Origin::Tool);
        // Until he uploads another file under that name.
        person(dir, "p", &a, Some("quite another")).unwrap();
        assert_eq!(of(dir, &a, "quite another"), Origin::Person);
    }

    #[test]
    fn a_tool_calls_text_and_path_are_known_when_the_file_comes_back() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        call(dir, &args(r#"{"path":"/Docs//Day.md","content":"a day","mode":"create"}"#), true).unwrap();
        call(dir, &args(r#"{"to":{"folder":"Work","file":"w.md"},"add":["more"]}"#), true).unwrap();
        call(dir, &args(r#"{"path":"Pics/p.txt","data":"YSBwaWN0dXJl"}"#), true).unwrap();
        for (name, text) in [
            ("Docs/day.md", "changed since"),
            ("Docs/other.md", "a day"),
            ("Work/w.md", "old and more"),
            ("Pics/q.txt", "a picture"),
        ] {
            let source = name.split('/').next();
            assert_eq!(of(dir, &file(name, source), text), Origin::Tool, "{name}");
        }
        assert_eq!(of(dir, &file("Docs/his.md", Some("Docs")), "his"), Origin::Folder);
        // The path is the storage's; an upload of that name was never there.
        assert_eq!(of(dir, &file("Docs/day.md", None), "his"), Origin::Unknown);
        let deep = format!("{}1{}", "[".repeat(70), "]".repeat(70));
        assert_eq!(call(dir, &args(&deep), true), Err(NotKept));
        let many: Vec<String> = (0..5000).map(|i| format!("\"{i}\"")).collect();
        assert_eq!(call(dir, &args(&format!("[{}]", many.join(","))), true), Err(NotKept));
    }

    #[test]
    fn after_a_write_nobody_can_place_no_linked_file_is_known_to_be_his() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let linked = file("Notes/list.md", Some("Notes"));
        let mut his = file("Garden/Text/up.md", Some("Garden"));
        person(dir, "p", &his, Some("up")).unwrap();
        call(dir, &args(r#"{"path":"Cloud/Work/a.md","content":"x"}"#), true).unwrap();
        assert_eq!(of(dir, &linked, "old, and a day"), Origin::Folder);
        // The connection may begin below the tool's own root.
        assert_eq!(of(dir, &file("Work/a.md", Some("Work")), "y"), Origin::Tool);
        // A note is added to by its title: neither the path nor the whole text is in the call.
        call(dir, &args(r#"{"title":"list","add":"a day"}"#), false).unwrap();
        assert_eq!(of(dir, &linked, "old, and a day"), Origin::Unknown);
        assert_eq!(of(dir, &file("Else/b.md", Some("Else")), "b"), Origin::Unknown);
        // His upload is still that upload; what a tool is known to have written is still a tool's.
        assert_eq!(of(dir, &his, "up"), Origin::Person);
        assert_eq!(of(dir, &file("Work/a.md", Some("Work")), "y"), Origin::Tool);
        crate::store::set(&mut his, "name", JValue::from("Garden/Text/other.md"));
        assert_eq!(of(dir, &his, "up"), Origin::Unknown);
    }

    #[test]
    fn a_list_that_cannot_be_read_or_is_full_lets_nothing_out() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let a = file("a.md", None);
        person(dir, "p", &a, Some("x")).unwrap();
        for bad in ["{ no", "[]", r#"{"version":1,"files":{}}"#] {
            std::fs::write(path(dir, "p"), bad).unwrap();
            assert_eq!(of(dir, &a, "x"), Origin::Tool, "{bad}");
            assert_eq!(person(dir, "p", &a, Some("x")), Err(NotKept));
        }
        forget(dir, "p");
        person(dir, "p", &a, Some("x")).unwrap();
        assert_eq!(of(dir, &a, "x"), Origin::Person);
        for bad in ["other\n", "noevia-written-1\nshort\n"] {
            std::fs::write(written_path(dir), bad).unwrap();
            assert_eq!(of(dir, &a, "x"), Origin::Tool, "{bad}");
        }
        let full = std::fs::File::create(written_path(dir)).unwrap();
        full.set_len(MAX_WRITTEN).unwrap();
        assert_eq!(of(dir, &a, "x"), Origin::Tool);
        assert_eq!(tool(dir, "p", "b.md", Some("y")), Ok(()), "nothing more to say");
        std::fs::remove_file(written_path(dir)).unwrap();
        std::fs::create_dir(written_path(dir)).unwrap();
        assert_eq!(of(dir, &a, "x"), Origin::Tool);
        assert_eq!(tool(dir, "p", "b.md", Some("y")), Err(NotKept));
    }

    #[test]
    fn a_cut_off_line_is_forgotten_and_the_next_one_is_whole() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        tool(dir, "p", "a.md", Some("one")).unwrap();
        let mut all = std::fs::read_to_string(written_path(dir)).unwrap();
        all.push_str("0123");
        std::fs::write(written_path(dir), &all).unwrap();
        assert_eq!(of(dir, &file("b.md", None), "one"), Origin::Tool);
        assert_eq!(of(dir, &file("b.md", None), "none"), Origin::Unknown);
        tool(dir, "p", "c.md", Some("two")).unwrap();
        for text in ["one", "two"] {
            assert_eq!(of(dir, &file("b.md", None), text), Origin::Tool);
        }
        assert_eq!(of(dir, &file("b.md", None), "none"), Origin::Unknown);
    }

    /// Printed, not judged: `cargo test -p server-projects --release -- --ignored --nocapture what_a_note_costs`.
    #[test]
    #[ignore = "a measurement"]
    fn what_a_note_costs() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let time = |what: &str| {
            let mut ms: Vec<f64> = (0..200)
                .map(|i| {
                    let t = std::time::Instant::now();
                    tool(dir, "p", &format!("f{i}.md"), Some(&format!("{i}"))).unwrap();
                    t.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            ms.sort_by(f64::total_cmp);
            println!("{what}: a note, middle {:.2} ms, 95 of 100 below {:.2} ms", ms[100], ms[190]);
        };
        time("empty list");
        let mut all = format!("{HEAD}\n");
        for i in 0..490_000 {
            all.push_str(&sha_hex(format!("{i}").as_bytes()));
            all.push('\n');
        }
        std::fs::write(written_path(dir), all).unwrap();
        time("490,000 marks");
        let t = std::time::Instant::now();
        assert_eq!(of(dir, &file("n.md", None), "none"), Origin::Unknown);
        println!("read for an import: {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
    }
}
