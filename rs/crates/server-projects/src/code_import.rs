//! Which files of a chat project may become a folder of the Code tab, and under which names. A coding assistant reads them
//! afterwards, maybe one that runs elsewhere, so every guard that keeps the Diary and the account's memory to
//! themselves is asked here, in one place, for the preview, the import and every refresh alike:
//!
//! 1. the project: none the app keeps for itself, none whose id names the Diary (the caller asks too, before reading);
//! 2. where the file came from: the Diary's folder in the storage ([`Diary`]);
//! 3. its names, the stored one, its folder's and the new one (the caller's `private`: brain_path_deny.rs);
//! 4. who wrote it ([`origins`]): once anything of the account touched the Diary (`diary_used`), nothing a tool of
//!    noevia's wrote, and nothing without a record unless the person said of this very content that it is theirs (`mine`).
//!    A folder with one such file never leaves the house ([`Selection::stays_home`]).
//!
//! A doubt or an error is a no. What stays out is counted, and named only where a name gives nothing away. Only the
//! project's list of files is read, from four places on this server; chats, memories, goal and instructions never.
use crate::diary_folder::Diary;
use crate::originals::read_below_at_most;
use crate::origins::{Known, Origin};
use crate::uploads_ingest::{sha_hex, GROUPS};
use crate::{folder_import, lifecycle, sources, store};
use js_json::JValue;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use unicode_normalization::UnicodeNormalization;

/// One file.
pub const MAX_FILE: u64 = 25 * 1024 * 1024;
/// All files of a folder.
pub const MAX_BYTES: u64 = 100 * 1024 * 1024;
pub const MAX_FILES: usize = 1000;
/// Names given for one reason.
const MAX_NAMES: usize = 20;

/// Why a file stays out. The word is the page's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Why {
    /// The Diary's, the memory's, or not to be told from them.
    Protected,
    /// Without a record of who wrote it, in an account that touched the Diary: the person may say it is theirs.
    Origin,
    /// Written by a tool of noevia's, in an account that touched the Diary.
    Tool,
    Git,
    TooLarge,
    Name,
    Duplicate,
    Unreadable,
}

impl Why {
    pub fn word(self) -> &'static str {
        match self {
            Why::Protected => "protected",
            Why::Origin => "origin",
            Why::Tool => "tool",
            Why::Git => "git",
            Why::TooLarge => "too_large",
            Why::Name => "name",
            Why::Duplicate => "duplicate",
            Why::Unreadable => "unreadable",
        }
    }

    /// Whether the file's name may be told.
    fn names(self) -> bool {
        !matches!(self, Why::Protected | Why::Origin | Why::Tool)
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Left {
    pub count: usize,
    pub names: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Picked {
    /// Where it goes in the folder.
    pub path: String,
    /// Its name in the project's list.
    pub from: String,
    /// The linked folder it was copied from.
    pub source: Option<String>,
    pub sha256: String,
    pub bytes: Vec<u8>,
}

/// A file nothing says the origin of. Only the person's own page is told its name.
#[derive(Debug, PartialEq, Eq)]
pub struct Unsure {
    pub name: String,
    pub sha256: String,
    pub size: u64,
    /// The person said it is theirs, and it goes in.
    pub taken: bool,
}

/// Names and contents (sha256) the person said are theirs.
pub type Mine = BTreeSet<(String, String)>;

#[derive(Debug, Default)]
pub struct Selection {
    /// By path.
    pub files: Vec<Picked>,
    pub left: BTreeMap<Why, Left>,
    pub bytes: u64,
    /// At most [`MAX_FILES`].
    pub unsure: Vec<Unsure>,
    /// A file goes in on the person's word alone: the folder never leaves the house, whatever becomes of the file.
    pub stays_home: bool,
}

/// Why nothing at all goes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// No project Code may know: the caller answers as for one that isn't there.
    Gone,
    Empty,
    TooMany,
    TooLarge,
}

/// What the caller knows of the account.
pub struct Guards<'a> {
    pub diary: &'a Diary,
    /// Anything of the account touched the Diary, or that can't be ruled out.
    pub diary_used: bool,
    pub mine: &'a Mine,
    /// Whether a name is the Diary's or the memory's.
    pub private: &'a dyn Fn(&str) -> bool,
    /// Paths the coding assistants' own settings are written to.
    pub pins: &'a [String],
}

/// What of `project` may go in.
pub fn select(dir: &Path, project: &JValue, guards: &Guards<'_>) -> Result<Selection, Refused> {
    let id = project.get("id").as_str().unwrap_or("");
    if id.is_empty()
        || store::internal_project_id(id)
        || policy_leaves::diary_scope::is_diary_space(id)
    {
        return Err(Refused::Gone);
    }
    let files = match project.get("files") {
        JValue::Arr(files) => files.as_slice(),
        _ => &[],
    };
    let known = Known::read(dir, id);
    let mut out = Selection::default();
    let mut taken = Taken::default();
    for file in files {
        let picked = one(dir, project, file, guards, &known).and_then(|(picked, unsure)| {
            let said = unsure
                && guards
                    .mine
                    .contains(&(picked.from.clone(), picked.sha256.clone()));
            let goes = (said || !unsure) && taken.take(&picked.path);
            if unsure && out.unsure.len() < MAX_FILES {
                out.unsure.push(Unsure {
                    name: picked.from.clone(),
                    sha256: picked.sha256.clone(),
                    size: picked.bytes.len() as u64,
                    taken: goes,
                });
            }
            match (goes, unsure && !said) {
                (true, _) => {
                    out.stays_home |= unsure;
                    Ok(picked)
                }
                (false, true) => Err(Why::Origin),
                (false, false) => Err(Why::Duplicate),
            }
        });
        match picked {
            Ok(picked) => {
                out.bytes += picked.bytes.len() as u64;
                if out.bytes > MAX_BYTES {
                    return Err(Refused::TooLarge);
                }
                out.files.push(picked);
                if out.files.len() > MAX_FILES {
                    return Err(Refused::TooMany);
                }
            }
            Err(why) => {
                let left = out.left.entry(why).or_default();
                left.count += 1;
                if let (true, true, Some(name)) = (
                    why.names(),
                    left.names.len() < MAX_NAMES,
                    file.get("name").as_str(),
                ) {
                    left.names.push(name.to_owned());
                }
            }
        }
    }
    // With something to ask about, the caller says that nothing goes in as yet.
    if out.files.is_empty() && out.unsure.is_empty() {
        return Err(Refused::Empty);
    }
    out.files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// The file as it would go in, and whether only the person can say that it may.
fn one(
    dir: &Path,
    project: &JValue,
    file: &JValue,
    guards: &Guards<'_>,
    known: &Known,
) -> Result<(Picked, bool), Why> {
    let id = project.get("id").as_str().unwrap_or("");
    let name = file.get("name").as_str().ok_or(Why::Protected)?;
    let source = file.get("source").as_str().unwrap_or("");
    if guards.diary.hides(file)
        || in_diary(guards.diary, project, file, name)
        || (guards.private)(name)
        || (!source.is_empty() && (guards.private)(source))
    {
        return Err(Why::Protected);
    }
    // A document whose text is still being read, or was read badly, has a list entry all the same.
    let text = text_of(dir, id, file);
    let said = text.as_deref().unwrap_or("");
    let origin = match known.of(file, said) {
        // Noevia's own folders in the storage hold what its tools wrote.
        Origin::Folder if ours(project, name) || ours(project, source) => Origin::Unknown,
        other => other,
    };
    let unsure = match origin {
        Origin::Tool if guards.diary_used => return Err(Why::Tool),
        origin => origin == Origin::Unknown && guards.diary_used,
    };
    let path = path_in(project, name, source)?;
    if (guards.private)(&path) {
        return Err(Why::Protected);
    }
    if guards.pins.iter().any(|p| p.eq_ignore_ascii_case(&path)) {
        return Err(Why::Name);
    }
    let bytes = bytes_of(dir, id, file, text)?;
    let picked = Picked {
        path,
        from: name.to_owned(),
        source: Some(source).filter(|s| !s.is_empty()).map(str::to_owned),
        sha256: sha_hex(&bytes),
        bytes,
    };
    Ok((picked, unsure))
}

/// Whether the file's name is a path of the Diary's folder. Where the whole storage counts as the Diary's, the name of an
/// upload says nothing: it came from no storage.
fn in_diary(diary: &Diary, project: &JValue, file: &JValue, name: &str) -> bool {
    let upload = !file.get("source").truthy();
    !(upload && diary.everywhere()) && diary.leaves_out(project, name)
}

/// The mark in a Code folder that holds a file which has become the Diary's. Its history holds the text too, so the mark
/// is never taken back.
pub const CLOSED: &str = "closed";
const FOLDERS: &str = "code-folders";

/// Whether a file of a Code folder (`facts`: its `folder.json`) lies where the Diary is now, or may.
pub fn now_private(diary: &Diary, facts: &JValue) -> bool {
    // Its files are named as the project named them.
    let JValue::Arr(files) = facts.get("files") else {
        return true;
    };
    files.iter().any(|f| {
        f.get("name")
            .as_str()
            .is_none_or(|name| diary.hides(f) || in_diary(diary, facts, f, name))
    })
}

/// Closes the account's Code folders with a file that is the Diary's now. Called wherever copies of the Diary are taken out
/// of the projects. A folder that can't be read is closed as well. One that can't be closed doesn't hold up the others:
/// `Err` names it by its id, after all were tried.
pub fn close_folders(dir: &Path, diary: &Diary) -> Result<usize, String> {
    if *diary == Diary::Unknown {
        return Ok(0);
    }
    let entries = match std::fs::read_dir(dir.join(FOLDERS)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(format!("the Code folders can't be listed ({:?})", e.kind())),
        Ok(entries) => entries,
    };
    let mut closed = 0;
    let mut open = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                open.push(format!("one without a name ({:?})", e.kind()));
                continue;
            }
        };
        let id = entry.file_name().to_string_lossy().into_owned();
        if !id.starts_with("f_") {
            continue;
        }
        match close_one(&entry, diary) {
            Ok(true) => closed += 1,
            Ok(false) => {}
            Err(e) => open.push(format!("{id} ({:?})", e.kind())),
        }
    }
    if open.is_empty() {
        Ok(closed)
    } else {
        Err(format!("not closed: {}", open.join(", ")))
    }
}

/// Whether the folder was closed now.
fn close_one(entry: &std::fs::DirEntry, diary: &Diary) -> std::io::Result<bool> {
    if !entry.file_type()?.is_dir() {
        return Ok(false);
    }
    let mark = entry.path().join(CLOSED);
    let facts = store::read_json(&entry.path().join("folder.json"))
        .ok()
        .flatten();
    let close = std::fs::symlink_metadata(&mark).is_err()
        && facts.is_none_or(|facts| now_private(diary, &facts));
    if close {
        std::fs::File::create(&mark)?.sync_all()?;
    }
    Ok(close)
}

fn text_of(dir: &Path, id: &str, file: &JValue) -> Option<String> {
    match file.get("content") {
        JValue::Str(text) => Some(text.clone()),
        // Without a stored text there is nothing to read; `sources::text` would say empty.
        _ if hex(file.get("textRef")).is_none() => None,
        _ => sources::text(dir, id, file).ok(),
    }
}

fn hex(v: &JValue) -> Option<&str> {
    v.as_str()
        .filter(|h| h.len() == 64 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// The original if it is kept here, else the text of a file that is one.
fn bytes_of(dir: &Path, id: &str, file: &JValue, text: Option<String>) -> Result<Vec<u8>, Why> {
    let own = sha_hex(id.as_bytes());
    let kept = |folder: &str, name: &str| {
        // One byte more, to tell too large from not there.
        read_below_at_most(dir, &[folder, &own, name], MAX_FILE + 1).ok()
    };
    let document = file.get("document");
    let bytes = if let Some(upload) = hex(file.get("attachment").get("id")) {
        kept("project-uploads", upload).filter(|b| sha_hex(b) == upload)
    } else if let Some(pdf) = hex(document.get("byteHash")) {
        kept("project-documents", &format!("{pdf}.pdf")).filter(|b| sha_hex(b) == pdf)
    } else {
        None
    };
    let bytes = match bytes {
        Some(b) => b,
        // Of a PDF or a Word file only the words are left: that is not the file.
        None if document.truthy() || file.get("attachment").truthy() => {
            return Err(Why::Unreadable)
        }
        None => text.ok_or(Why::Unreadable)?.into_bytes(),
    };
    if bytes.len() as u64 > MAX_FILE {
        return Err(Why::TooLarge);
    }
    Ok(bytes)
}

fn below<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    let folder = folder.trim_matches('/');
    if folder.is_empty() {
        return None;
    }
    path.trim_start_matches('/')
        .strip_prefix(folder)?
        .strip_prefix('/')
}

/// Whether a storage path is in a folder Noevia made and writes to.
fn ours(project: &JValue, path: &str) -> bool {
    let own = project.get("projectFolder").as_str().unwrap_or("");
    let folded = |s: &str| s.trim_matches('/').nfc().collect::<String>().to_lowercase();
    let path = folded(path);
    [own, &lifecycle::project_root_folder()].iter().any(|root| {
        let root = folded(root);
        !root.is_empty() && (path == root || below(&path, &root).is_some())
    })
}

/// Bytes of one name on the disk.
const MAX_PART: usize = 255;

/// The path in the Code folder: without the project's own folder and its group, a linked folder by its last name.
fn path_in(project: &JValue, name: &str, source: &str) -> Result<String, Why> {
    let own = project.get("projectFolder").as_str().unwrap_or("");
    let rel = if let Some(rest) = below(name, own) {
        let grouped = rest
            .split_once('/')
            .filter(|(g, _)| GROUPS.iter().any(|x| x.eq_ignore_ascii_case(g)));
        grouped.map_or(rest, |(_, r)| r).to_owned()
    } else if let Some(rest) = below(name, source) {
        let last = source.trim_matches('/').rsplit('/').next().unwrap_or("");
        format!("{last}/{rest}")
    } else {
        name.to_owned()
    };
    // Before the general rule, which only says that a name is odd.
    if rel.split(['/', '\\']).any(git_name) {
        return Err(Why::Git);
    }
    let rel = folder_import::relative_path(&JValue::Str(rel)).map_err(|_| Why::Name)?;
    for part in rel.split('/') {
        if git_name(part) {
            return Err(Why::Git);
        }
        // The shared rule counts letters; the disk counts bytes.
        if part.len() > MAX_PART || folder_import::skipped_name(part).is_some() || odd(part) {
            return Err(Why::Name);
        }
    }
    Ok(rel)
}

/// git's own files a project may have as its own: they say what not to keep, and nothing is run by them.
const HARMLESS: [&str; 2] = [".gitignore", ".gitkeep"];

/// Under which name each of these files of a repository may be handed to the person, or why not. Stricter than a disk, and
/// looser than the import: what a project may not bring in, like `.env`, may well be a task's result.
pub fn handed_out(paths: &[&str]) -> Vec<Result<String, Why>> {
    let mut taken = Taken::default();
    let mut one = |path: &str| -> Result<String, Why> {
        // git's names don't use these; a program that unpacks may read them as a folder or a drive.
        if path.contains(['\\', ':']) {
            return Err(Why::Name);
        }
        let parts = || path.split('/');
        if parts().any(|p| git_name(p) && !HARMLESS.contains(&p)) {
            return Err(Why::Git);
        }
        if parts().any(|p| p.is_empty() || p.len() > MAX_PART || odd(p)) {
            return Err(Why::Name);
        }
        let name = folder_import::relative_path(&JValue::from(path)).map_err(|_| Why::Name)?;
        if taken.take(&name) {
            Ok(name)
        } else {
            Err(Why::Duplicate)
        }
    };
    paths.iter().map(|p| one(p)).collect()
}

/// Whether some file system or git itself could take this name for `.git` or one of git's own files.
fn git_name(part: &str) -> bool {
    let plain: String = part
        .nfkc()
        .filter(|c| !invisible(*c))
        .flat_map(char::to_lowercase)
        .collect();
    // `name:stream` and trailing dots and spaces mean the name before them on Windows.
    let plain = plain.split(':').next().unwrap_or("");
    let plain = plain.trim_end_matches(['.', ' ']).trim_start();
    plain == ".git"
        || plain.starts_with(".git")
        || plain.starts_with("git~")
        || plain.starts_with("gi7")
}

/// Characters that show nothing or turn the reading direction round.
fn invisible(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180b}'..='\u{180f}'
        | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}'
        | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{e0000}'..='\u{e0fff}')
}

fn odd(part: &str) -> bool {
    // js_json holds half a character as one of these.
    let lone = |c: char| js_json::wtf16::lone_unit(c).is_some();
    part.chars()
        .any(|c| c.is_control() || invisible(c) || lone(c))
}

/// The names that are gone, as a file system that doesn't tell capitals apart sees them.
#[derive(Default)]
struct Taken {
    files: BTreeSet<String>,
    folders: BTreeSet<String>,
}

impl Taken {
    fn take(&mut self, path: &str) -> bool {
        let folded = path.nfkc().collect::<String>().to_lowercase();
        let above: Vec<String> = folded
            .match_indices('/')
            .filter_map(|(i, _)| folded.get(..i).map(str::to_owned))
            .collect();
        if self.files.contains(&folded)
            || self.folders.contains(&folded)
            || above.iter().any(|f| self.files.contains(f))
        {
            return false;
        }
        self.folders.extend(above);
        self.files.insert(folded)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::origins::{person, tool};
    use js_json::wtf16;

    fn project(files: &str) -> JValue {
        wtf16::parse(&format!(r#"{{"id":"proj-qa","name":"Garden","projectFolder":"noevia projects/Garden","goal":"SECRET","memories":["SECRET"],"files":[{files}]}}"#)).unwrap()
    }

    fn text(name: &str, source: Option<&str>, body: &str) -> String {
        let source = source.map_or(String::new(), |s| format!(r#","source":"{s}""#));
        format!(r#"{{"name":"{name}","content":"{body}"{source}}}"#)
    }

    struct Rig {
        dir: tempfile::TempDir,
        diary: Diary,
        diary_used: bool,
        mine: Mine,
    }

    impl Rig {
        fn new(diary: Diary) -> Rig {
            Rig {
                dir: tempfile::tempdir().unwrap(),
                diary,
                diary_used: false,
                mine: Mine::new(),
            }
        }
        fn select(&self, p: &JValue) -> Result<Selection, Refused> {
            let private = |s: &str| {
                s.split('/')
                    .any(|x| x.eq_ignore_ascii_case("diary") || x == "Noevia Brain")
            };
            select(
                self.dir.path(),
                p,
                &Guards {
                    diary: &self.diary,
                    diary_used: self.diary_used,
                    mine: &self.mine,
                    private: &private,
                    pins: &["opencode.json".to_owned()],
                },
            )
        }
    }

    fn webdav() -> Diary {
        Diary::of("webdav", "Life/Journal")
    }

    fn paths(s: &Selection) -> Vec<&str> {
        s.files.iter().map(|f| f.path.as_str()).collect()
    }

    fn left(s: &Selection, why: Why) -> usize {
        s.left.get(&why).map_or(0, |l| l.count)
    }

    #[test]
    fn his_files_go_in_under_plain_names_and_nothing_else_of_the_project() {
        let r = Rig::new(webdav());
        let p = project(
            &[
                text(
                    "noevia projects/Garden/Text/plan.md",
                    Some("noevia projects/Garden"),
                    "beds",
                ),
                text("Work/Site/src/index.html", Some("Work/Site"), "page"),
                text("loose.md", None, "loose"),
            ]
            .join(","),
        );
        let s = r.select(&p).unwrap();
        assert_eq!(paths(&s), ["Site/src/index.html", "loose.md", "plan.md"]);
        assert_eq!(s.bytes, 13);
        assert!(s.left.is_empty());
        assert!(s
            .files
            .iter()
            .all(|f| !f.bytes.windows(6).any(|w| w == b"SECRET")));
    }

    #[test]
    fn the_diarys_folder_stays_out_in_every_kind_of_storage() {
        let own = text("mine.md", None, "mine");
        let of_diary = text("Life/Journal/2026.md", Some("Life"), "a day");
        let inside = text("Life/Journal/x.md", Some("Life/Journal"), "a day");
        let work = text("Work/a.md", Some("Work"), "a");
        let p = project(&[own, of_diary, inside, work].join(","));
        let s = Rig::new(webdav()).select(&p).unwrap();
        assert_eq!(
            (paths(&s), left(&s, Why::Protected)),
            (vec!["Work/a.md", "mine.md"], 2)
        );
        // No folder of its own, or no storage to ask: nothing from a linked folder.
        for diary in [
            Diary::of("s3", "x"),
            Diary::of("webdav", ""),
            Diary::Unknown,
        ] {
            let s = Rig::new(diary).select(&p).unwrap();
            assert_eq!((paths(&s), left(&s, Why::Protected)), (vec!["mine.md"], 3));
            assert!(s.left[&Why::Protected].names.is_empty(), "a name was told");
        }
    }

    /// `<name> <goes in>` of all that can be asked about.
    fn asked(s: &Selection) -> Vec<String> {
        s.unsure
            .iter()
            .map(|u| format!("{} {}", u.name, u.taken))
            .collect()
    }

    const OWN: &str = "noevia projects/Garden";

    #[test]
    fn what_a_tool_wrote_is_only_counted_once_the_diary_was_touched() {
        let mut r = Rig::new(webdav());
        let dir = r.dir.path().to_owned();
        tool(&dir, "proj-qa", "t.md", Some("a day")).unwrap();
        let p = project(
            &[
                text("t.md", None, "a day"),
                text("t.md", None, "a day, changed by hand"),
                text("renamed.md", None, "a day"),
                text("Work/c.md", Some("Work"), "a day"),
                text("Work/ok.md", Some("Work"), "ok"),
            ]
            .join(","),
        );
        assert!(r.select(&p).unwrap().unsure.is_empty());
        r.diary_used = true;
        // His word changes nothing: these are not asked about.
        for name in ["t.md", "renamed.md", "Work/c.md"] {
            for body in ["a day", "a day, changed by hand"] {
                r.mine.insert((name.into(), sha_hex(body.as_bytes())));
            }
        }
        let s = r.select(&p).unwrap();
        assert_eq!((paths(&s), left(&s, Why::Tool)), (vec!["Work/ok.md"], 4));
        assert!(s.left[&Why::Tool].names.is_empty() && s.unsure.is_empty() && !s.stays_home);
    }

    #[test]
    fn a_file_without_a_record_goes_in_on_his_word_for_that_content_alone() {
        let mut r = Rig::new(webdav());
        let dir = r.dir.path().to_owned();
        let up = wtf16::parse(&text("up.md", None, "u")).unwrap();
        person(&dir, "proj-qa", &up, Some("u")).unwrap();
        let old2 = format!("{OWN}/Text/old2.md");
        let files = |body: &str| {
            project(
                &[
                    text("up.md", None, "u"),
                    text("old.md", None, body),
                    text(&old2, Some(OWN), "o2"),
                    text("Work/w.md", Some("Work"), "w"),
                ]
                .join(","),
            )
        };
        assert_eq!(r.select(&files("o")).unwrap().files.len(), 4, "nothing touched the Diary");
        r.diary_used = true;
        let s = r.select(&files("o")).unwrap();
        assert_eq!((paths(&s), left(&s, Why::Origin)), (vec!["Work/w.md", "up.md"], 2));
        assert_eq!(asked(&s), ["old.md false".to_owned(), format!("{old2} false")]);
        assert!(s.left[&Why::Origin].names.is_empty() && !s.stays_home);
        assert_eq!((s.unsure[0].size, &s.unsure[0].sha256), (1, &sha_hex(b"o")));

        r.mine.insert(("old.md".into(), sha_hex(b"o")));
        let s = r.select(&files("o")).unwrap();
        assert_eq!(
            (paths(&s), left(&s, Why::Origin), s.stays_home),
            (vec!["Work/w.md", "old.md", "up.md"], 1, true)
        );
        assert_eq!(asked(&s), ["old.md true".to_owned(), format!("{old2} false")]);
        // Another content under the name: asked again. The same content under another name too.
        let s = r.select(&files("o, more")).unwrap();
        assert_eq!((asked(&s)[0].as_str(), s.stays_home), ("old.md false", false));
        r.mine = Mine::from([("up.md".into(), sha_hex(b"o"))]);
        assert!(!r.select(&files("o")).unwrap().stays_home);
    }

    /// What was read out of a document has no origin of its own and needs none: only the original goes in, and the record
    /// is of its bytes.
    #[test]
    fn a_documents_words_and_figures_never_go_in_and_it_stays_a_tools_whatever_was_read() {
        let mut r = Rig::new(webdav());
        r.diary_used = true;
        let (dir, own) = (r.dir.path().to_owned(), sha_hex(b"proj-qa"));
        tool(&dir, "proj-qa", "page.html", Some("<p>a day</p>")).unwrap();
        let kept = dir.join("project-documents").join(&own);
        std::fs::create_dir_all(&kept).unwrap();
        let document = |name: &str, bytes: &str| {
            let sha = sha_hex(bytes.as_bytes());
            std::fs::write(kept.join(format!("{sha}.pdf")), bytes).unwrap();
            std::fs::write(kept.join("v1.fig0.png"), "a figure").unwrap();
            format!(r#"{{"name":"{name}","source":"Work","content":"read later","document":{{"byteHash":"{sha}","figures":[{{"file":"v1.fig0.png","text":"a figure's words"}}]}}}}"#)
        };
        let p = project(&[document("Work/told.pdf", "<p>a day</p>"), document("Work/his.pdf", "his")].join(","));
        let s = r.select(&p).unwrap();
        assert_eq!((paths(&s), left(&s, Why::Tool)), (vec!["Work/his.pdf"], 1));
        assert_eq!(s.files[0].bytes, b"his");
    }

    #[test]
    fn after_a_write_nobody_can_place_linked_files_are_asked_about_too() {
        let mut r = Rig::new(webdav());
        r.diary_used = true;
        let p = project(&text("Notes/list.md", Some("Notes"), "old, and a day"));
        assert_eq!(paths(&r.select(&p).unwrap()), ["Notes/list.md"]);
        let ask = wtf16::parse(r#"{"title":"list","add":"a day"}"#).unwrap();
        crate::origins::call(r.dir.path(), &ask, false).unwrap();
        let s = r.select(&p).unwrap();
        assert_eq!((s.files.len(), asked(&s)), (0, vec!["Notes/list.md false".to_owned()]));
        r.mine.insert(("Notes/list.md".into(), sha_hex(b"old, and a day")));
        let s = r.select(&p).unwrap();
        assert_eq!((paths(&s), s.stays_home), (vec!["Notes/list.md"], true));
    }

    #[test]
    fn what_is_known_to_be_private_is_never_asked_about() {
        let mut r = Rig::new(webdav());
        r.diary_used = true;
        let dir = r.dir.path().to_owned();
        tool(&dir, "other", "x.md", Some("told")).unwrap();
        let all = [
            text("Life/Journal/a.md", Some("Life"), "x"),
            text("Life/Journal/b.md", Some("Life/Journal"), "x"),
            text("diary/c.md", None, "x"),
            text("Noevia Brain/d.md", None, "x"),
            text("e.md", None, "told"),
            text(&format!("{OWN}/Text/x.md"), Some(OWN), "told"),
            text(".git/config", None, "x"),
        ];
        for f in &all {
            let v = wtf16::parse(f).unwrap();
            let body = v.get("content").as_str().unwrap();
            r.mine.insert((v.get("name").as_str().unwrap().into(), sha_hex(body.as_bytes())));
        }
        assert_eq!(r.select(&project(&all.join(","))).unwrap_err(), Refused::Empty);
        // Nor anything when the records can't be read.
        std::fs::write(dir.join("project-origins/written"), "?\n").unwrap();
        let p = project(&text("old.md", None, "o"));
        assert_eq!(r.select(&p).unwrap_err(), Refused::Empty);
        std::fs::remove_file(dir.join("project-origins/written")).unwrap();
        assert_eq!(asked(&r.select(&p).unwrap()), ["old.md false"]);
        for id in ["cowork-diary-extras", "cowork-chat-context-qa", "diary-qa"] {
            let mut p = project(&text("old.md", None, "o"));
            store::set(&mut p, "id", JValue::from(id));
            assert_eq!(r.select(&p).unwrap_err(), Refused::Gone, "{id}");
        }
    }

    #[test]
    fn private_names_and_internal_projects_never_go_in() {
        let r = Rig::new(webdav());
        let p = project(
            &[
                text("diary/a.md", None, "x"),
                text("Noevia Brain/b.md", None, "x"),
                text("c.md", None, "c"),
            ]
            .join(","),
        );
        let s = r.select(&p).unwrap();
        assert_eq!((paths(&s), left(&s, Why::Protected)), (vec!["c.md"], 2));
        for id in [
            "cowork-diary-extras",
            "cowork-chat-context-qa",
            "specialist-qa",
            "diary-qa",
            "",
        ] {
            let mut p = project(&text("c.md", None, "c"));
            store::set(&mut p, "id", JValue::from(id));
            assert_eq!(r.select(&p).unwrap_err(), Refused::Gone, "{id}");
        }
    }

    #[test]
    fn gits_own_names_and_names_nobody_can_read_stay_out() {
        let r = Rig::new(webdav());
        let bad = [
            (".git/config", Why::Git),
            (".GIT/hooks/post-checkout", Why::Git),
            ("git~1/config", Why::Git),
            (".gitattributes", Why::Git),
            ("a/.gitmodules", Why::Git),
            (".g\u{200c}it/config", Why::Git),
            (".git. /config", Why::Git),
            (".git::$INDEX_ALLOCATION/x", Why::Git),
            ("../up.md", Why::Name),
            ("/abs.md", Why::Name),
            ("a\u{202e}b.md", Why::Name),
            (".env", Why::Name),
            ("node_modules/x.js", Why::Name),
            ("OpenCode.json", Why::Name),
        ];
        for (name, why) in bad {
            let p = project(&[text(name, None, "x"), text("ok.md", None, "ok")].join(","));
            let s = r.select(&p).unwrap();
            // A path the storage rule refuses counts as the Diary's: then it isn't even named.
            let odd = if why == Why::Name {
                left(&s, Why::Protected)
            } else {
                0
            };
            assert_eq!(
                (paths(&s), left(&s, why) + odd),
                (vec!["ok.md"], 1),
                "{name:?} {:?}",
                s.left
            );
        }
    }

    #[test]
    fn two_that_are_one_on_some_disks_go_in_once() {
        let r = Rig::new(webdav());
        for (a, b) in [
            ("Plan.md", "plan.MD"),
            ("a", "a/b.md"),
            ("a/b.md", "A"),
            ("\u{e9}.md", "e\u{301}.md"),
        ] {
            let p = project(&[text(a, None, "1"), text(b, None, "2")].join(","));
            let s = r.select(&p).unwrap();
            assert_eq!((s.files.len(), left(&s, Why::Duplicate)), (1, 1), "{a} {b}");
            assert_eq!(s.files[0].bytes, b"1");
        }
    }

    #[test]
    fn an_original_goes_in_as_it_is_and_words_of_a_document_do_not_stand_for_it() {
        let r = Rig::new(webdav());
        let (dir, own) = (r.dir.path(), sha_hex(b"proj-qa"));
        let picture = b"\x89PNG qa";
        let id = sha_hex(picture);
        std::fs::create_dir_all(dir.join("project-uploads").join(&own)).unwrap();
        std::fs::write(dir.join("project-uploads").join(&own).join(&id), picture).unwrap();
        let gone = "f".repeat(64);
        let p = project(&format!(
            r#"{{"name":"bed.png","attachment":{{"id":"{id}"}}}},{{"name":"lost.png","attachment":{{"id":"{gone}"}}}},{{"name":"r.pdf","content":"words","document":{{"byteHash":"{gone}"}}}},{{"name":"nothing.md","textRef":"{gone}"}}"#
        ));
        let s = r.select(&p).unwrap();
        assert_eq!(paths(&s), ["bed.png"]);
        assert_eq!(s.files[0].bytes, picture);
        assert_eq!(left(&s, Why::Unreadable), 3);
        // Another file in its place, or a link, is not it.
        std::fs::write(dir.join("project-uploads").join(&own).join(&id), "other").unwrap();
        assert_eq!(r.select(&p).unwrap_err(), Refused::Empty);
        std::fs::remove_file(dir.join("project-uploads").join(&own).join(&id)).unwrap();
        std::fs::write(dir.join("aside"), picture).unwrap();
        std::os::unix::fs::symlink(
            dir.join("aside"),
            dir.join("project-uploads").join(&own).join(&id),
        )
        .unwrap();
        assert_eq!(r.select(&p).unwrap_err(), Refused::Empty);
    }

    #[test]
    fn a_code_folder_closes_for_good_when_a_file_of_it_becomes_the_diarys() {
        let dir = tempfile::tempdir().unwrap();
        let put = |id: &str, facts: &str| {
            let at = dir.path().join(FOLDERS).join(id);
            std::fs::create_dir_all(&at).unwrap();
            std::fs::write(at.join("folder.json"), facts).unwrap();
        };
        let closed = |id: &str| dir.path().join(FOLDERS).join(id).join(CLOSED).exists();
        assert_eq!(
            close_folders(dir.path(), &webdav()).unwrap(),
            0,
            "no folders at all"
        );
        put(
            "f_work",
            r#"{"files":[{"name":"Work/a.md","source":"Work"},{"name":"up.md"}]}"#,
        );
        put(
            "f_life",
            r#"{"files":[{"name":"Life/Notes/a.md","source":"Life"}]}"#,
        );
        put("f_bad", "{");
        put(".new-f_x", "{");
        assert_eq!(close_folders(dir.path(), &Diary::Unknown).unwrap(), 0);
        assert_eq!(close_folders(dir.path(), &webdav()).unwrap(), 1);
        assert!(closed("f_bad") && !closed("f_work") && !closed("f_life") && !closed(".new-f_x"));
        assert_eq!(
            close_folders(dir.path(), &Diary::of("webdav", "life/notes")).unwrap(),
            1
        );
        assert!(closed("f_life") && !closed("f_work"));
        // The Diary moves on: what is in the history stays there.
        assert_eq!(close_folders(dir.path(), &webdav()).unwrap(), 0);
        assert!(closed("f_life"));
    }

    #[test]
    fn too_many_refuses_the_whole_and_never_takes_a_part() {
        let r = Rig::new(webdav());
        let many: Vec<String> = (0..=MAX_FILES)
            .map(|i| text(&format!("f{i}.md"), None, "x"))
            .collect();
        assert_eq!(
            r.select(&project(&many.join(","))).unwrap_err(),
            Refused::TooMany
        );
        assert_eq!(
            r.select(&project(&many[1..].join(",")))
                .unwrap()
                .files
                .len(),
            MAX_FILES
        );
        assert_eq!(r.select(&project("")).unwrap_err(), Refused::Empty);
    }

    #[test]
    fn a_name_the_disk_has_no_room_for_is_left_out_and_said() {
        let r = Rig::new(webdav());
        let long = format!("{}.md", "\u{6f22}".repeat(100));
        let fits = format!("{}.md", "\u{6f22}".repeat(84));
        assert_eq!(fits.len(), MAX_PART);
        let files = [
            text(&long, None, "x"),
            text(&format!("{long}/a.md"), None, "x"),
            text(&fits, None, "x"),
        ];
        let s = r.select(&project(&files.join(","))).unwrap();
        let paths: Vec<&str> = s.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, [fits.as_str()]);
        let left = &s.left[&Why::Name];
        assert_eq!((left.count, left.names.len()), (2, 2));
    }

    #[test]
    fn what_is_handed_out_has_a_plain_name_below_the_top() {
        let good = ["a.md", "d/e/f.txt", ".env", ".gitignore", "src/.gitkeep", "\u{6f22}/x"];
        for (path, got) in good.iter().zip(handed_out(&good)) {
            assert_eq!(got.as_deref(), Ok(*path));
        }
        for (path, why) in [
            ("/etc/passwd", Why::Name),
            ("../up", Why::Name),
            ("a/../../up", Why::Name),
            ("a/./b", Why::Name),
            ("a//b", Why::Name),
            ("", Why::Name),
            ("C:/x", Why::Name),
            ("a\\..\\b", Why::Name),
            ("a\u{202e}b", Why::Name),
            ("a\nb", Why::Name),
            ("a\u{fffd}:b", Why::Name),
            (".git/config", Why::Git),
            ("x/.GIT/hooks/post-checkout", Why::Git),
            (".g\u{200c}it/config", Why::Git),
            (".gitmodules", Why::Git),
            (".gitattributes", Why::Git),
            (".Gitignore", Why::Git),
        ] {
            assert_eq!(handed_out(&[path]), [Err(why)], "{path:?}");
        }
        assert_eq!(
            handed_out(&["A.md", "a.MD", "a.md/x"]),
            [Ok("A.md".into()), Err(Why::Duplicate), Err(Why::Duplicate)]
        );
    }
}
