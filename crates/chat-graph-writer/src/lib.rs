//! Writes one user's chats, projects and daily journals into their outliner graph folder, in the
//! plain-markdown page/journal file format (file format only: no outliner code, server or sync
//! service), without ever overwriting what the user wrote there (noevia#3488, slice 1).
//!
//! # Layout
//!
//! Under the per-user graph root the caller passes to [`GraphWriter::open`]:
//!
//! - `pages/<chat>.md`: page properties `title::`, `type:: chat`, `noevia-chat::` (a hash of the
//!   chat id, never the id), `project:: [[...]]`, `tags:: [[topic]], ...`, `created::`,
//!   `updated::`, then one block per message.
//! - `pages/<project>.md`: `title::`, `type:: project`, `noevia-project::`, `created::`,
//!   `updated::`, then a `- [[chat]]` block per chat.
//! - `journals/YYYY_MM_DD.md`: a `- [[chat]]` block per chat created that UTC day.
//!
//! # The user's blocks are never overwritten
//!
//! Every block Noevia writes carries the block property `noevia-owned:: <key>`. An update
//! replaces only those blocks (matched by key, in place) and keeps every other block, and its
//! order, byte for byte. Child blocks the user nests under a Noevia block are kept under its
//! replacement. A Noevia block that is no longer wanted is removed, unless the user nested blocks
//! under it: then it stays, without its mark, as theirs. Deleting the `noevia-owned::` line makes
//! a block the user's. Of the page properties, Noevia owns only the keys above; every other
//! preamble line is kept.
//!
//! # Safety and bounds
//!
//! - Tenant isolation: every path is `pages/<stem>.md` or `journals/<stem>.md` under the
//!   canonical root; `..`, separators, symlinks (root, folder or file) and hard-linked files
//!   are refused ([`GraphError::PathEscape`]).
//! - Names: see [`names`]; a name held by another page gets a stable hash suffix.
//! - Atomic writes: temp file in the same folder, fsync, rename, folder fsync. A failed write
//!   leaves the previous file intact and removes its temp file. An unchanged page is not
//!   rewritten.
//! - Size: a message is cut at [`MAX_MESSAGE_BYTES`]; Noevia's blocks on a page stop at
//!   [`MAX_PAGE_BYTES`] (the rest replaced by one marker block); an existing file over
//!   [`MAX_EXISTING_BYTES`] or not UTF-8 is left untouched ([`GraphError`]). User content is
//!   never cut.
//! - Errors carry kinds only, never titles, paths or message text.
//!
//! The writer is off unless [`SWITCH_ENV`] is `1`; nothing calls it yet (slice 3 wires it into
//! the chat flow).

mod date;
mod doc;
pub mod fs;
pub mod names;
mod text;

use std::path::Path;

pub use date::journal_stem;
pub use doc::OWNED_PROP;
pub use fs::MAX_EXISTING_BYTES;
pub use text::MAX_MESSAGE_BYTES;

/// The switch: the writer runs only when this is exactly `1`. Default off.
pub const SWITCH_ENV: &str = "NOEVIA_RUST_CHAT_GRAPH";

/// Budget for Noevia's own blocks and properties on one page.
pub const MAX_PAGE_BYTES: usize = 256 * 1024;
pub const MAX_TOPICS: usize = 16;
pub const MAX_TOPIC_CHARS: usize = 64;
/// Room kept for the omission marker block.
const OMIT_RESERVE: usize = 128;
const OMITTED_KEY: &str = "omitted";

/// The strict `^1$` reading of the switch value.
pub fn switch_on(value: Option<&str>) -> bool {
    value == Some("1")
}

/// [`switch_on`] of the process environment.
pub fn enabled() -> bool {
    switch_on(std::env::var(SWITCH_ENV).ok().as_deref())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphError {
    /// The graph root is missing, not a directory, or a symlink.
    RootInvalid,
    /// A path would leave the graph root (bad name, `..`, symlink, hard link).
    PathEscape,
    NotADirectory,
    NotAFile,
    /// An existing file is over [`MAX_EXISTING_BYTES`]; it was left untouched.
    PageTooLarge,
    /// An existing file is not UTF-8; it was left untouched.
    NotUtf8,
    /// Every name for the page is held by other pages.
    NameTaken,
    Io(std::io::ErrorKind),
}

impl std::fmt::Display for GraphError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GraphError::RootInvalid => f.write_str("graph root is not a usable directory"),
            GraphError::PathEscape => f.write_str("path would leave the graph root"),
            GraphError::NotADirectory => f.write_str("graph folder is not a directory"),
            GraphError::NotAFile => f.write_str("graph page is not a regular file"),
            GraphError::PageTooLarge => f.write_str("existing page is too large to update"),
            GraphError::NotUtf8 => f.write_str("existing page is not UTF-8"),
            GraphError::NameTaken => f.write_str("no free page name"),
            GraphError::Io(k) => write!(f, "graph write failed: {k}"),
        }
    }
}

impl std::error::Error for GraphError {}

#[derive(Debug, Clone)]
pub struct ChatMessage {
    pub role: String,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct ProjectRef {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct Chat {
    pub id: String,
    pub title: String,
    /// The title the page was last written under, when it changed (the page is renamed).
    pub previous_title: Option<String>,
    pub project: Option<ProjectRef>,
    /// Topic tags already chosen upstream (no inference here).
    pub topics: Vec<String>,
    pub created_ms: i64,
    pub updated_ms: i64,
    /// The whole transcript, in order (message `i` is block `m-i`).
    pub messages: Vec<ChatMessage>,
}

#[derive(Debug, Clone)]
pub struct ChatRef {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub created_ms: i64,
    pub updated_ms: i64,
    pub chats: Vec<ChatRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Written {
    Created,
    Updated,
    Unchanged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatOutcome {
    pub page_name: String,
    pub page: Written,
    pub journal: Written,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Chat,
    Project,
}

impl Kind {
    fn id_prop(self) -> &'static str {
        match self {
            Kind::Chat => "noevia-chat",
            Kind::Project => "noevia-project",
        }
    }
    fn fallback(self) -> &'static str {
        match self {
            Kind::Chat => "Untitled chat",
            Kind::Project => "Untitled project",
        }
    }
}

/// One user's graph folder.
#[derive(Debug, Clone)]
pub struct GraphWriter {
    root: fs::Root,
}

fn chat_key(id: &str) -> String {
    format!("c-{}", names::hash_hex(id))
}

fn prop_value(s: &str) -> String {
    names::clean(s)
}

impl GraphWriter {
    /// Open the graph rooted at `user_root` (the caller's per-user folder; it must exist).
    pub fn open(user_root: &Path) -> Result<GraphWriter, GraphError> {
        Ok(GraphWriter {
            root: fs::Root::open(user_root)?,
        })
    }

    /// The canonical root every write stays under.
    pub fn root(&self) -> &Path {
        self.root.path()
    }

    /// The canonical absolute path of `rel` (`pages/<stem>.md` or `journals/<stem>.md`), or the
    /// reason it is refused.
    pub fn resolve(&self, rel: &str) -> Result<std::path::PathBuf, GraphError> {
        self.root.resolve(rel)
    }

    /// `(name, stem, exists)` of the page that is (or will be) the page of `id`.
    fn locate(
        &self,
        kind: Kind,
        id: &str,
        raw: &str,
    ) -> Result<(String, String, bool), GraphError> {
        let hash = names::hash_hex(id);
        let mut first_free: Option<(String, String)> = None;
        self.root.folder(fs::Folder::Pages)?;
        for (name, stem) in names::candidates(raw, kind.fallback(), &hash) {
            let found = match self.root.read(&format!("pages/{stem}.md")) {
                Ok(f) => f,
                // A file Noevia may not or will not touch holds this name: try the next one.
                Err(
                    GraphError::PathEscape
                    | GraphError::NotAFile
                    | GraphError::PageTooLarge
                    | GraphError::NotUtf8,
                ) => continue,
                Err(e) => return Err(e),
            };
            match found {
                Some(text) => {
                    let d = doc::parse(&text);
                    if doc::page_prop(&d, kind.id_prop()) == Some(hash.as_str()) {
                        return Ok((name, stem, true));
                    }
                }
                None => {
                    if first_free.is_none() {
                        first_free = Some((name, stem));
                    }
                }
            }
        }
        first_free
            .map(|(n, s)| (n, s, false))
            .ok_or(GraphError::NameTaken)
    }

    /// The page name the chat's page has, or will get, under `title`.
    pub fn chat_page_name(&self, id: &str, title: &str) -> Result<String, GraphError> {
        Ok(self.locate(Kind::Chat, id, title)?.0)
    }

    /// The page name the project's page has, or will get, under `name`.
    pub fn project_page_name(&self, id: &str, name: &str) -> Result<String, GraphError> {
        Ok(self.locate(Kind::Project, id, name)?.0)
    }

    /// Write or update the chat's page, and list it in the journal of the day it was created.
    pub fn write_chat(&self, chat: &Chat) -> Result<ChatOutcome, GraphError> {
        let (name, stem, exists) = self.locate(Kind::Chat, &chat.id, &chat.title)?;
        if !exists {
            if let Some(prev) = &chat.previous_title {
                let (_, old_stem, old_exists) = self.locate(Kind::Chat, &chat.id, prev)?;
                if old_exists && old_stem != stem {
                    self.root
                        .rename_new(&format!("pages/{old_stem}.md"), &format!("pages/{stem}.md"))?;
                }
            }
        }

        let project = match &chat.project {
            Some(p) => format!("[[{}]]", self.project_page_name(&p.id, &p.name)?),
            None => String::new(),
        };
        let mut topics: Vec<String> = Vec::new();
        for t in chat.topics.iter().take(MAX_TOPICS * 4) {
            if topics.len() >= MAX_TOPICS {
                break;
            }
            let t: String = names::clean(t).chars().take(MAX_TOPIC_CHARS).collect();
            let (n, _) = names::page_name(&t, "");
            if !n.is_empty() && !topics.iter().any(|x| x.eq_ignore_ascii_case(&n)) {
                topics.push(n);
            }
        }
        let tags = topics
            .iter()
            .map(|t| format!("[[{t}]]"))
            .collect::<Vec<_>>()
            .join(", ");
        let props = [
            ("title", prop_value(&name)),
            ("type", "chat".to_string()),
            (Kind::Chat.id_prop(), names::hash_hex(&chat.id)),
            ("project", project),
            ("tags", tags),
            ("created", date::iso(chat.created_ms)),
            ("updated", date::iso(chat.updated_ms)),
        ];
        let items = chat.messages.iter().enumerate().map(|(i, m)| {
            let key = format!("m-{i}");
            let block = text::message_block(&key, &m.role, &m.text);
            (key, block)
        });
        let page = self.update_page(&format!("pages/{stem}.md"), &props, items)?;
        let journal = self.add_to_journal(
            chat.created_ms,
            &ChatRef {
                id: chat.id.clone(),
                title: name.clone(),
            },
            Some(&name),
        )?;
        Ok(ChatOutcome {
            page_name: name,
            page,
            journal,
        })
    }

    /// Write or update the project's page: its properties and one `[[chat]]` block per chat.
    pub fn write_project(&self, project: &Project) -> Result<Written, GraphError> {
        let (name, stem, _) = self.locate(Kind::Project, &project.id, &project.name)?;
        let props = [
            ("title", prop_value(&name)),
            ("type", "project".to_string()),
            (Kind::Project.id_prop(), names::hash_hex(&project.id)),
            ("created", date::iso(project.created_ms)),
            ("updated", date::iso(project.updated_ms)),
        ];
        let mut items = Vec::with_capacity(project.chats.len());
        for c in &project.chats {
            let key = chat_key(&c.id);
            let chat_name = self.chat_page_name(&c.id, &c.title)?;
            let block = text::link_block(&key, &chat_name);
            items.push((key, block));
        }
        self.update_page(&format!("pages/{stem}.md"), &props, items.into_iter())
    }

    /// List the chat in the journal of the UTC day of `day_ms` (idempotent: one block per chat,
    /// updated in place when its page name changes). `page_name` skips the name lookup.
    pub fn add_to_journal(
        &self,
        day_ms: i64,
        chat: &ChatRef,
        page_name: Option<&str>,
    ) -> Result<Written, GraphError> {
        let name = match page_name {
            Some(n) => n.to_string(),
            None => self.chat_page_name(&chat.id, &chat.title)?,
        };
        let rel = format!("journals/{}.md", date::journal_stem(day_ms));
        let key = chat_key(&chat.id);
        let old = self.root.read(&rel)?;
        let d = doc::parse(old.as_deref().unwrap_or(""));
        let mut items: Vec<(String, String)> = doc::owned_items(&d)
            .into_iter()
            .filter(|(k, _)| k != OMITTED_KEY)
            .collect();
        let block = text::link_block(&key, &name);
        match items.iter_mut().find(|(k, _)| *k == key) {
            Some(it) => it.1 = block,
            None => items.push((key, block)),
        }
        self.finish(&rel, old, d, items.into_iter())
    }

    fn update_page(
        &self,
        rel: &str,
        props: &[(&str, String)],
        items: impl Iterator<Item = (String, String)>,
    ) -> Result<Written, GraphError> {
        let old = self.root.read(rel)?;
        let mut d = doc::parse(old.as_deref().unwrap_or(""));
        d.pre = doc::set_props(&d.pre, props);
        self.finish(rel, old, d, items)
    }

    /// Bound Noevia's blocks to the page budget, merge them into `d`, and write when changed.
    fn finish(
        &self,
        rel: &str,
        old: Option<String>,
        d: doc::Doc,
        items: impl Iterator<Item = (String, String)>,
    ) -> Result<Written, GraphError> {
        let used = doc::user_bytes(&d);
        let budget = MAX_PAGE_BYTES.saturating_sub(used + OMIT_RESERVE);
        let mut kept: Vec<(String, String)> = Vec::new();
        let mut size = 0usize;
        let mut omitted = 0usize;
        for (k, block) in items {
            if omitted == 0 && size + block.len() <= budget {
                size += block.len();
                kept.push((k, block));
            } else {
                omitted += 1;
            }
        }
        if omitted > 0 {
            kept.push((
                OMITTED_KEY.to_string(),
                text::omitted_block(OMITTED_KEY, omitted),
            ));
        }
        let merged = doc::merge(&d, &kept);
        let new = doc::render(&merged);
        match old {
            Some(o) if o == new => Ok(Written::Unchanged),
            Some(_) => {
                self.root.write(rel, new.as_bytes())?;
                Ok(Written::Updated)
            }
            None => {
                self.root.write(rel, new.as_bytes())?;
                Ok(Written::Created)
            }
        }
    }
}
