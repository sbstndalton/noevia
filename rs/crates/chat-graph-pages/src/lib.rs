//! A user's chats and projects as an outliner graph, in the plain-markdown page/journal file
//! format (file format only: no outliner code, no server, nothing hosted).
//!
//! [`render`] is pure and deterministic: the same [`GraphInput`] gives the same
//! [`GraphOutput`], byte for byte. It does no inference (topic tags arrive already chosen) and no
//! I/O. [`write_graph`] hands the files to a caller-supplied [`GraphStore`], one at a time, and
//! never fails the whole graph for one bad file.
//!
//! # Output
//!
//! Every path is exactly `pages/<one file>.md` or `journals/<one file>.md` ([`valid_output_path`]);
//! the caller places them under its per-user graph root.
//!
//! - `pages/<chat>.md`: page properties (`title::`, `project::`, `created::`, `model::`,
//!   `tags::`), then one top-level block per message (see [`text`]).
//! - `pages/<project>.md`: properties and a `- [[chat]]` line per chat.
//! - `pages/<topic>.md`: a properties-only stub, flagged `only_if_absent` (backlinks do the rest);
//!   [`write_graph`] makes it with the store's atomic [`GraphStore::create_new`], so an existing
//!   page is never replaced.
//! - `journals/YYYY_MM_DD.md`: `- [[chat]]` for each chat created that UTC day.
//!
//! # Bounds
//!
//! Names: [`names`]. A message is cut at [`MAX_MESSAGE_BYTES`], a page at [`MAX_PAGE_BYTES`] (the
//! rest replaced by one marker line), tags at [`MAX_TAGS`] of [`MAX_TAG_CHARS`] each, the graph at
//! [`MAX_CHATS`] chats and [`MAX_PROJECTS`] projects (extra ones are counted in
//! [`GraphOutput::dropped_chats`], not rendered). Errors and reports carry counts only, never
//! titles, paths or message text.

mod date;
pub mod names;
pub mod text;

use std::collections::{BTreeMap, HashMap};

pub use names::MAX_STEM_BYTES;
pub use text::MAX_MESSAGE_BYTES;

pub const MAX_PAGE_BYTES: usize = 256 * 1024;
pub const MAX_TAGS: usize = 16;
pub const MAX_TAG_CHARS: usize = 64;
pub const MAX_CHATS: usize = 10_000;
pub const MAX_PROJECTS: usize = 2_000;
const MAX_MODEL_BYTES: usize = 128;
/// Room kept at the end of a page for its omission marker.
const OMIT_RESERVE: usize = 160;

#[derive(Debug, Clone)]
pub struct ChatMessage {
    pub role: String,
    pub text: String,
    /// Carried for callers; pages keep input order and show no per-message time (diff-stable).
    pub ts_ms: i64,
}

#[derive(Debug, Clone)]
pub struct Chat {
    pub id: String,
    pub title: String,
    pub project: Option<String>,
    pub created_ms: i64,
    pub model: String,
    pub messages: Vec<ChatMessage>,
    /// Topic tags already chosen upstream.
    pub topics: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Project {
    pub name: String,
    pub chat_ids: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct GraphInput {
    /// Scope marker: one graph per user. Never written into a path or page.
    pub user_id: String,
    pub chats: Vec<Chat>,
    pub projects: Vec<Project>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphFile {
    pub path: String,
    pub bytes: Vec<u8>,
    /// Write only when the store has no file at `path` (topic stubs).
    pub only_if_absent: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GraphOutput {
    /// Sorted by path.
    pub files: Vec<GraphFile>,
    pub dropped_chats: usize,
    pub dropped_projects: usize,
    /// Pages whose message list was cut at the page cap.
    pub truncated_pages: usize,
}

/// `pages/<one file>.md` or `journals/<one file>.md`, nothing else.
pub fn valid_output_path(path: &str) -> bool {
    let Some((dir, file)) = path.split_once('/') else {
        return false;
    };
    let Some(stem) = file.strip_suffix(".md") else {
        return false;
    };
    (dir == "pages" || dir == "journals")
        && !stem.is_empty()
        && file.len() <= MAX_STEM_BYTES + 3 + 32
        && !file.starts_with('.')
        && !file.contains("..")
        && !file.contains(['/', '\\', '\0'])
        && !file.chars().any(char::is_control)
}

fn cap_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

fn cap_bytes(s: &str, max: usize) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if out.len() + c.len_utf8() > max {
            break;
        }
        out.push(c);
    }
    out
}

/// Single-line property value: no newline, no link brackets.
fn prop_value(s: &str) -> String {
    names::clean(s)
}

fn page(
    title: &str,
    props: &[(&str, String)],
    total: usize,
    mut blocks: impl Iterator<Item = String>,
) -> (String, bool) {
    let mut out = format!("title:: {title}\n");
    for (k, v) in props {
        if !v.is_empty() {
            out.push_str(&format!("{k}:: {v}\n"));
        }
    }
    if total == 0 {
        return (out, false);
    }
    out.push('\n');
    // Lazy: a block is only formatted while the page still has room, so omitted
    // entries are never rendered.
    for i in 0..total {
        let Some(b) = blocks.next() else {
            break;
        };
        if out.len() + b.len() + OMIT_RESERVE > MAX_PAGE_BYTES {
            out.push_str(&format!(
                "- *[{} further entries omitted: page size limit]*\n",
                total - i
            ));
            return (out, true);
        }
        out.push_str(&b);
    }
    (out, false)
}

struct ChatRef<'a> {
    chat: &'a Chat,
    name: String,
}

/// Render the whole graph. Pure and deterministic.
pub fn render(input: &GraphInput) -> GraphOutput {
    let mut out = GraphOutput::default();
    let mut files: BTreeMap<String, GraphFile> = BTreeMap::new();

    // Stable order: oldest first, then id.
    let mut chats: Vec<&Chat> = input.chats.iter().collect();
    chats.sort_by(|a, b| (a.created_ms, &a.id).cmp(&(b.created_ms, &b.id)));
    chats.dedup_by(|b, a| a.id == b.id);
    if chats.len() > MAX_CHATS {
        out.dropped_chats = chats.len() - MAX_CHATS;
        chats.truncate(MAX_CHATS);
    }

    // Projects: declared ones plus any a chat names, deduplicated by trimmed name.
    let mut project_names: Vec<String> = Vec::new();
    let mut push_project = |n: &str| {
        let n = n.trim();
        if !n.is_empty() && !project_names.iter().any(|p| p == n) {
            project_names.push(n.to_string());
        }
    };
    for p in &input.projects {
        push_project(&p.name);
    }
    for c in &chats {
        if let Some(p) = &c.project {
            push_project(p);
        }
    }
    if project_names.len() > MAX_PROJECTS {
        out.dropped_projects = project_names.len() - MAX_PROJECTS;
        project_names.truncate(MAX_PROJECTS);
    }

    // Names: projects first, then topics, then chats (chats take the suffix on a clash).
    let mut names = names::Names::default();
    let mut project_page: HashMap<String, String> = HashMap::new();
    for p in &project_names {
        let (name, _) = names.alloc(p, "Untitled project", p);
        project_page.insert(p.clone(), name);
    }
    let mut topic_pages: Vec<String> = Vec::new();
    let mut chat_topics: HashMap<&str, Vec<String>> = HashMap::new();
    let mut topic_seen: HashMap<String, String> = HashMap::new(); // lower stem -> page name
    for p in &project_names {
        if let Some(n) = project_page.get(p) {
            if let Some(stem) = names.stem_of(n) {
                topic_seen.insert(stem.to_lowercase(), n.clone());
            }
        }
    }
    for c in &chats {
        let mut mine: Vec<String> = Vec::new();
        for t in c.topics.iter().take(MAX_TAGS * 4) {
            if mine.len() >= MAX_TAGS {
                break;
            }
            let raw = cap_chars(&names::clean(t), MAX_TAG_CHARS);
            let (name, stem) = names::Names::peek(&raw, "");
            if raw.is_empty() || name.is_empty() {
                continue;
            }
            let key = stem.to_lowercase();
            let page_name = match topic_seen.get(&key) {
                Some(existing) => existing.clone(),
                None => {
                    let (name, stem) = names.alloc(&raw, "topic", &raw);
                    topic_seen.insert(stem.to_lowercase(), name.clone());
                    topic_pages.push(name.clone());
                    name
                }
            };
            if !mine.contains(&page_name) {
                mine.push(page_name);
            }
        }
        chat_topics.insert(c.id.as_str(), mine);
    }
    let mut refs: Vec<ChatRef> = Vec::new();
    for c in &chats {
        let (name, _) = names.alloc(&c.title, "Untitled chat", &c.id);
        refs.push(ChatRef { chat: c, name });
    }

    let put = |dir: &str,
               name: &str,
               bytes: String,
               only_if_absent: bool,
               files: &mut BTreeMap<String, GraphFile>| {
        let Some(stem) = names.stem_of(name) else {
            return;
        };
        let path = format!("{dir}/{stem}.md");
        if valid_output_path(&path) {
            files.insert(
                path.clone(),
                GraphFile {
                    path,
                    bytes: bytes.into_bytes(),
                    only_if_absent,
                },
            );
        }
    };

    // Chat pages.
    for r in &refs {
        let c = r.chat;
        let project = c
            .project
            .as_deref()
            .and_then(|p| project_page.get(p.trim()))
            .map(|n| format!("[[{n}]]"))
            .unwrap_or_default();
        let tags = chat_topics
            .get(c.id.as_str())
            .map(|t| {
                t.iter()
                    .map(|n| format!("[[{n}]]"))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let model = cap_bytes(&prop_value(&c.model), MAX_MODEL_BYTES);
        let props = [
            ("project", project),
            ("created", date::iso(c.created_ms)),
            ("model", model),
            ("tags", tags),
        ];
        let blocks = c
            .messages
            .iter()
            .map(|m| text::message_block(&text::role_label(&m.role), &m.text));
        let (body, cut) = page(&r.name, &props, c.messages.len(), blocks);
        out.truncated_pages += usize::from(cut);
        put("pages", &r.name, body, false, &mut files);
    }

    // Project pages.
    let by_id: HashMap<&str, &ChatRef> = refs.iter().map(|r| (r.chat.id.as_str(), r)).collect();
    for p in &project_names {
        let Some(name) = project_page.get(p) else {
            continue;
        };
        let mut members: Vec<&ChatRef> = refs
            .iter()
            .filter(|r| r.chat.project.as_deref().map(str::trim) == Some(p.as_str()))
            .collect();
        if let Some(decl) = input.projects.iter().find(|d| d.name.trim() == p) {
            for id in &decl.chat_ids {
                if let Some(r) = by_id.get(id.as_str()) {
                    if !members.iter().any(|m| m.chat.id == r.chat.id) {
                        members.push(r);
                    }
                }
            }
        }
        members
            .sort_by(|a, b| (a.chat.created_ms, &a.chat.id).cmp(&(b.chat.created_ms, &b.chat.id)));
        let props = [("type", "project".to_string())];
        let blocks = members.iter().map(|m| format!("- [[{}]]\n", m.name));
        let (body, cut) = page(name, &props, members.len(), blocks);
        out.truncated_pages += usize::from(cut);
        put("pages", name, body, false, &mut files);
    }

    // Topic stubs.
    for t in &topic_pages {
        let (body, _) = page(t, &[("type", "topic".to_string())], 0, std::iter::empty());
        put("pages", t, body, true, &mut files);
    }

    // Journals, one per UTC day.
    let mut days: BTreeMap<String, Vec<&ChatRef>> = BTreeMap::new();
    for r in &refs {
        days.entry(date::journal_stem(r.chat.created_ms))
            .or_default()
            .push(r);
    }
    for (stem, list) in days {
        let blocks = list.iter().map(|r| format!("- [[{}]]\n", r.name));
        let (body, cut) = page_no_title(blocks);
        out.truncated_pages += usize::from(cut);
        let path = format!("journals/{stem}.md");
        if valid_output_path(&path) {
            files.insert(
                path.clone(),
                GraphFile {
                    path,
                    bytes: body.into_bytes(),
                    only_if_absent: false,
                },
            );
        }
    }

    out.files = files.into_values().collect();
    out
}

/// Journal body: blocks only (the day is the page title).
fn page_no_title(blocks: impl Iterator<Item = String>) -> (String, bool) {
    let blocks: Vec<String> = blocks.collect();
    let total = blocks.len();
    let mut out = String::new();
    for (i, b) in blocks.iter().enumerate() {
        if out.len() + b.len() + OMIT_RESERVE > MAX_PAGE_BYTES {
            out.push_str(&format!(
                "- *[{} further entries omitted: page size limit]*\n",
                total - i
            ));
            return (out, true);
        }
        out.push_str(b);
    }
    (out, false)
}

/// [`valid_output_path`] and the documented portable file-name rules ([`names`]) for its stem:
/// at most [`MAX_STEM_BYTES`] bytes, none of `\ : * ? " < > |`, no control or bidi/format
/// character, no leading dot or space, no trailing dot or space, and a Windows device name only
/// with its trailing `_` (before any clash suffix). What a store accepts (#3072); every rendered
/// path meets it.
pub fn portable_output_path(path: &str) -> bool {
    if !valid_output_path(path) {
        return false;
    }
    let Some(stem) = path
        .split_once('/')
        .and_then(|(_, file)| file.strip_suffix(".md"))
    else {
        return false;
    };
    stem.len() <= MAX_STEM_BYTES
        && !stem.starts_with(['.', ' '])
        && !stem.ends_with(['.', ' '])
        && !stem.contains(['\\', ':', '*', '?', '"', '<', '>', '|'])
        && !stem
            .chars()
            .any(|c| c.is_control() || names::is_hidden_format(c))
        && (!names::reserved(stem) || unsuffixed(stem).ends_with('_'))
}

/// `stem` without a trailing clash suffix ` (…)` ([`names`]), which follows a device name's `_`.
fn unsuffixed(stem: &str) -> &str {
    match stem.strip_suffix(')').and_then(|s| s.rsplit_once(" (")) {
        Some((base, _)) => base,
        None => stem,
    }
}

/// What [`GraphStore::create_new`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Created {
    /// The file was made with these bytes.
    Written,
    /// A file was already at the path; it was left as it is.
    AlreadyExists,
}

/// Where graph files go. Paths are always [`portable_output_path`]s.
pub trait GraphStore {
    /// Write the file, replacing what is there.
    fn write(&mut self, rel_path: &str, bytes: &[u8]) -> Result<(), StoreError>;
    /// Make the file only if nothing is at the path, as one atomic step: a file another writer made
    /// at any moment before is never replaced (#3072).
    fn create_new(&mut self, rel_path: &str, bytes: &[u8]) -> Result<Created, StoreError>;
}

/// A store could not write a file. Deliberately carries nothing (no path, no content).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoreError;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WriteReport {
    pub written: usize,
    pub skipped_existing: usize,
    pub rejected: usize,
    pub failed: usize,
}

/// Write every file through `store`. A rejected or failed file is counted and skipped; the rest
/// still go. A topic stub (`only_if_absent`) is made with [`GraphStore::create_new`], so a page
/// that exists, or appears while the graph is written, is kept.
pub fn write_graph(store: &mut dyn GraphStore, graph: &GraphOutput) -> WriteReport {
    let mut r = WriteReport::default();
    for f in &graph.files {
        if !portable_output_path(&f.path) {
            r.rejected += 1;
        } else if f.only_if_absent {
            match store.create_new(&f.path, &f.bytes) {
                Ok(Created::Written) => r.written += 1,
                Ok(Created::AlreadyExists) => r.skipped_existing += 1,
                Err(StoreError) => r.failed += 1,
            }
        } else if store.write(&f.path, &f.bytes).is_ok() {
            r.written += 1;
        } else {
            r.failed += 1;
        }
    }
    r
}

/// A [`GraphStore`] on one account's graph root directory. Every write stays under the root: the
/// path must be [`portable_output_path`] (one `pages/` or `journals/` level, one file), the folder
/// must be a real directory (a link there is refused, never followed), and files are made under a
/// new temporary name in that folder (`create_new`, so never through a link) and then put in place:
/// `write` renames over the name (a link there is replaced, not written through), `create_new`
/// links it to the name, which fails when anything is there already. A reader never sees half a
/// file.
#[derive(Debug)]
pub struct DirStore {
    root: std::path::PathBuf,
    counter: u64,
}

impl DirStore {
    /// The store on `root`, which must be an existing directory and not a link.
    pub fn new(root: impl Into<std::path::PathBuf>) -> Result<Self, StoreError> {
        let root = root.into();
        match std::fs::symlink_metadata(&root) {
            Ok(m) if m.file_type().is_dir() => Ok(Self { root, counter: 0 }),
            _ => Err(StoreError),
        }
    }

    /// The folder for `rel_path` (made when missing) and the file's name in it.
    fn place(&self, rel_path: &str) -> Result<(std::path::PathBuf, String), StoreError> {
        if !portable_output_path(rel_path) {
            return Err(StoreError);
        }
        let (dir, file) = rel_path.split_once('/').ok_or(StoreError)?;
        let folder = self.root.join(dir);
        match std::fs::create_dir(&folder) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err(StoreError),
        }
        match std::fs::symlink_metadata(&folder) {
            Ok(m) if m.file_type().is_dir() => Ok((folder, file.to_owned())),
            _ => Err(StoreError),
        }
    }

    /// The bytes, synced, under a new temporary name in `folder`.
    fn stage(
        &mut self,
        folder: &std::path::Path,
        bytes: &[u8],
    ) -> Result<std::path::PathBuf, StoreError> {
        use std::io::Write;
        for _ in 0..16 {
            self.counter = self.counter.wrapping_add(1);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.subsec_nanos());
            let tmp = folder.join(format!(
                ".graph-{}-{:x}-{nanos:x}.tmp",
                std::process::id(),
                self.counter
            ));
            let mut file = match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)
            {
                Ok(file) => file,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(_) => return Err(StoreError),
            };
            if file
                .write_all(bytes)
                .and_then(|()| file.sync_all())
                .is_err()
            {
                let _ = std::fs::remove_file(&tmp);
                return Err(StoreError);
            }
            return Ok(tmp);
        }
        Err(StoreError)
    }
}

impl GraphStore for DirStore {
    fn write(&mut self, rel_path: &str, bytes: &[u8]) -> Result<(), StoreError> {
        let (folder, file) = self.place(rel_path)?;
        let tmp = self.stage(&folder, bytes)?;
        let moved = std::fs::rename(&tmp, folder.join(file));
        if moved.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        moved.map_err(|_| StoreError)
    }

    fn create_new(&mut self, rel_path: &str, bytes: &[u8]) -> Result<Created, StoreError> {
        let (folder, file) = self.place(rel_path)?;
        let tmp = self.stage(&folder, bytes)?;
        let linked = std::fs::hard_link(&tmp, folder.join(file));
        let _ = std::fs::remove_file(&tmp);
        match linked {
            Ok(()) => Ok(Created::Written),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(Created::AlreadyExists),
            Err(_) => Err(StoreError),
        }
    }
}

#[cfg(test)]
mod lazy_tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn omitted_messages_are_never_formatted() {
        let formatted = Cell::new(0usize);
        let total = 100;
        let blocks = (0..total).map(|_| {
            formatted.set(formatted.get() + 1);
            format!("- {}\n", "x".repeat(MAX_PAGE_BYTES / 4))
        });
        let (body, cut) = page("t", &[], total, blocks);
        assert!(cut);
        assert!(body.len() <= MAX_PAGE_BYTES);
        assert!(body.contains("further entries omitted"));
        // Only the blocks that fit plus the first one that overflowed are formatted.
        assert!(formatted.get() <= 4, "formatted {}", formatted.get());
    }
}
