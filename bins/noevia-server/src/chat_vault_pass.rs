//! The Diary mirror pass (sbstndalton/noevia#741), moved from noevia-core `chat-vault-mirror.cjs`
//! (`createChatVaultMirror().pass` / `sync`, its note naming, frontmatter and rendering): one pass
//! writes what changed, moves what was renamed and trashes what was tombstoned, through the Diary
//! files client, as the chat's own user. Capability `rust-chat-mirror-v1`, executor switch
//! `NOEVIA_CHAT_MIRROR_NATIVE_PASS` (off by default: the pass stays Node's, over the loopback bridge).
//!
//! Everything the pass touches is behind [`Host`], so the same logic runs against the live stores
//! (chat_vault_live.rs) and against the recorded Node cases (tests/chat_vault_pass.rs, replaying
//! `fixtures/node-chat-vault-pass.v1.json` written by `record_chat_vault_pass.cjs` from core's own
//! file). A note's text, its index entry and every call made to the files client must match.
//!
//! Known limits (the recorder's cases stay inside them): chat ids are compared in the collation order
//! of `[A-Za-z0-9_-]` ids (an id outside ASCII falls back to code-point order); a `createdAt` that is a
//! string counts as not a number; an index whose `notes` is an array is read as empty; file versions
//! are strings.
use chat_mirror_sched::BoxFut;
use js_json::{wtf16, JValue};
use server_projects::chat_brain;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use unicode_normalization::UnicodeNormalization;

pub const ROOT: &str = "Chats";
const INBOX: &str = "Inbox";
const MAX_NOTE_BYTES: usize = 500 * 1024;
const MAX_NAME: usize = 100;
/// Node's `ms > 8.64e15` bound of `new Date(ms)`.
const MAX_TIME: f64 = 8.64e15;

/// A files client or store failure. `status` is the HTTP status when there was one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    pub status: Option<u16>,
    pub message: String,
    /// A path whose name is someone else's note (remembered so the next pass picks a free one).
    pub taken: Option<String>,
}

impl Fault {
    pub fn new(status: Option<u16>, message: impl Into<String>) -> Self {
        Fault {
            status,
            message: message.into(),
            taken: None,
        }
    }
    fn text(&self) -> &str {
        if self.message.is_empty() {
            "Error"
        } else {
            &self.message
        }
    }
    fn missing(&self) -> bool {
        self.status == Some(404)
    }
}

/// `files.read`'s answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Read {
    pub content: Option<String>,
    pub version: Option<String>,
}

/// `files.ops({op: 'stat'})`'s answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stat {
    pub is_dir: bool,
    pub version: Option<String>,
}

/// `files.ops`' operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Move {
        path: String,
        destination: String,
        version: Option<String>,
    },
    Delete {
        path: String,
        version: Option<String>,
    },
    Preserve {
        path: String,
        version: Option<String>,
    },
    Stat {
        path: String,
    },
}

/// The user's own lists: free chats and (non-internal) projects.
#[derive(Debug, Clone, Default)]
pub struct Lists {
    pub free_chats: Vec<JValue>,
    pub projects: Vec<JValue>,
}

/// What a pass reads and writes. The `files` calls are the Diary files client (`read`, `write`,
/// `mkdir`, `ops`), always as `user`.
pub trait Host: Send + Sync {
    /// Flag on, Diary on and the user opted in.
    fn enabled(&self, user: &str) -> bool;
    fn lists(&self, user: &str) -> Result<Lists, String>;
    /// The user's tombstoned chat ids; `None` when they cannot be read (nothing is trashed).
    fn deleted(&self, user: &str) -> Option<HashSet<String>>;
    fn read_history(&self, user: &str, chat: &str) -> Result<JValue, String>;
    fn read_brain(&self, user: &str, chat: &str) -> Option<JValue>;
    fn index_read(&self, user: &str) -> JValue;
    fn index_write(&self, user: &str, state: &JValue) -> Result<(), String>;
    fn log(&self, line: &str);
    fn read(&self, user: &str, path: &str) -> BoxFut<Result<Read, Fault>>;
    fn write(
        &self,
        user: &str,
        path: &str,
        content: &str,
        version: Option<&str>,
    ) -> BoxFut<Result<Option<String>, Fault>>;
    fn mkdir(&self, user: &str, path: &str) -> BoxFut<Result<(), Fault>>;
    /// `move`, `delete` and `preserve` answer `Ok(None)`; `stat` answers the entry (or `None`).
    fn ops(&self, user: &str, op: Op) -> BoxFut<Result<Option<Stat>, Fault>>;
}

/// `pass`'s answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Off,
    Failed,
}

/// One pass for the account over the chats that changed (an empty list: look at everything).
/// Checked when it runs, not when it was asked for: switching off stops writes at once.
pub async fn pass(host: &dyn Host, user: &str, dirty: &[String]) -> Outcome {
    if !host.enabled(user) {
        return Outcome::Off;
    }
    let dirty: HashSet<String> = dirty.iter().cloned().collect();
    match sync(host, user, &dirty).await {
        Ok(true) => Outcome::Done,
        Ok(false) => Outcome::Failed,
        Err(message) => {
            host.log(&format!("chat-vault-mirror: sync failed {message}"));
            Outcome::Failed
        }
    }
}

// ── Names and note text ────────────────────────────────────────────────────────────────────────

/// A file or folder name that cannot leave its folder, hide itself or break a sync client. Never empty.
pub fn safe_name(text: &JValue, fallback: &str) -> String {
    let raw = match text {
        JValue::Null | JValue::Undefined => String::new(),
        other => js_json::to_js_string(other).unwrap_or_default(),
    };
    let nfc: String = raw.nfc().collect();
    let spaced: String = nfc
        .chars()
        .map(|c| match c {
            '\u{0}'..='\u{1f}' | '\u{7f}' => ' ',
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '#' | '^' | '[' | ']' | '%'
            | '{' | '}' => ' ',
            c => c,
        })
        .collect();
    let mut name = collapse(&spaced);
    let edge = |c: char| c == '.' || chat_brain::js_space(c);
    name = name
        .trim_start_matches(edge)
        .trim_end_matches(edge)
        .to_string();
    if js_json::js_len(&name) > MAX_NAME {
        name = js_json::js_slice(&name, MAX_NAME);
        name = name.trim_end_matches(edge).to_string();
    }
    if name.is_empty() || name == "." || name == ".." {
        name = fallback.to_string();
    }
    if reserved(&name) {
        name = format!("{name} chat");
    }
    name
}

/// `.replace(/\s+/g, ' ').trim()`.
fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        if chat_brain::js_space(c) {
            space = true;
        } else {
            if space {
                out.push(' ');
            }
            space = false;
            out.push(c);
        }
    }
    // A leading run of spaces collapses to one, which `trim` then removes.
    if text.chars().next().is_some_and(chat_brain::js_space) {
        out.insert(0, ' ');
    }
    if space {
        out.push(' ');
    }
    out.trim_matches(chat_brain::js_space).to_string()
}

/// `/^(con|prn|aux|nul|com[0-9]|lpt[0-9])$/i`.
fn reserved(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if !name.is_ascii() {
        return false;
    }
    if matches!(lower.as_str(), "con" | "prn" | "aux" | "nul") {
        return true;
    }
    let digit = |s: &str| s.len() == 4 && s.as_bytes().get(3).is_some_and(u8::is_ascii_digit);
    (lower.starts_with("com") || lower.starts_with("lpt")) && digit(&lower)
}

/// The folder a chat's note lives in. A project called "Inbox" would share the free chats' folder.
pub fn folder_for(project_name: Option<&str>) -> String {
    let Some(project) = project_name else {
        return format!("{ROOT}/{INBOX}");
    };
    let name = safe_name(&JValue::Str(project.to_string()), "Project");
    if name.to_lowercase() == INBOX.to_lowercase() {
        format!("{ROOT}/{name} (project)")
    } else {
        format!("{ROOT}/{name}")
    }
}

/// Whether `path` is a note this mirror may touch: `Chats/<one folder>/<one .md file>`, no traversal.
pub fn inside_mirror(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    let [root, folder, file] = parts.as_slice() else {
        return false;
    };
    *root == ROOT
        && [folder, file].iter().all(|p| {
            !p.is_empty()
                && **p != "."
                && **p != ".."
                && !p.starts_with('.')
                && !p.chars().any(|c| c == '\\' || c <= '\u{1f}')
        })
        && file.ends_with(".md")
}

fn yaml_string(text: &str) -> String {
    let mut out = String::new();
    js_json::quote(text, &mut out);
    out
}

/// `new Date(ms).toISOString()` for a positive finite `ms`; Node's RangeError past the Date range.
fn iso(ms: f64) -> Result<String, String> {
    let ms = ms.trunc();
    if ms > MAX_TIME {
        return Err("Invalid time value".to_string());
    }
    let millis = ms as i64;
    let days = millis.div_euclid(86_400_000);
    let rest = millis.rem_euclid(86_400_000);
    // Civil date from days since 1970-01-01 (Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let year = if (0..=9999).contains(&year) {
        format!("{year:04}")
    } else {
        format!("{}{:06}", if year < 0 { '-' } else { '+' }, year.abs())
    };
    Ok(format!(
        "{year}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rest / 3_600_000,
        rest / 60_000 % 60,
        rest / 1000 % 60,
        rest % 1000
    ))
}

/// `iso(ms)` of the note: a finite positive number only.
fn iso_of(value: &JValue) -> Result<Option<String>, String> {
    match value.as_num() {
        Some(n) if n.is_finite() && n > 0.0 => iso(n).map(Some),
        _ => Ok(None),
    }
}

/// The note's YAML frontmatter. Unknown or missing values are written as null, never guessed.
fn frontmatter(chat: &JValue, project: Option<&str>, branded: bool) -> Result<String, String> {
    let frame = chat.get("frame");
    let framed = matches!(frame, JValue::Obj(_) | JValue::Arr(_));
    let tags: Vec<String> = match (framed, frame.get("tags")) {
        (true, JValue::Arr(items)) => items
            .iter()
            .filter_map(|t| t.as_str().filter(|s| !s.is_empty()).map(yaml_string))
            .collect(),
        _ => Vec::new(),
    };
    let kind = match (framed, frame.get("kind")) {
        (true, k) if k.truthy() => yaml_string(&js_json::to_js_string(k).unwrap_or_default()),
        _ => "null".to_string(),
    };
    let created = match iso_of(chat.get("createdAt"))? {
        Some(v) => v,
        None => iso_of(chat.get("updatedAt"))?.unwrap_or_else(|| "null".to_string()),
    };
    let updated = iso_of(chat.get("updatedAt"))?.unwrap_or_else(|| "null".to_string());
    let id = js_json::to_js_string(chat.get("id")).unwrap_or_default();
    Ok(format!(
        "---\nnoevia_id: {}\ncreated: {created}\nupdated: {updated}\nproject: {}\nkind: {kind}\ntags: [{}]\nbrain_schema: {}\n---\n",
        yaml_string(&id),
        project.map_or("null".to_string(), yaml_string),
        tags.join(", "),
        if branded { "1" } else { "0" },
    ))
}

/// The whole note. `link_names` are the note names of the chats this one links to. With a valid
/// `brain` its Markdown sections follow the frontmatter; without one the note is unchanged.
pub fn render_note(
    chat: &JValue,
    project: Option<&str>,
    history: &JValue,
    link_names: &[String],
    brain: Option<&JValue>,
) -> Result<String, String> {
    let usable = brain.and_then(|b| chat_brain::validate_brain(b).ok());
    let head = frontmatter(chat, project, usable.is_some())?
        + &usable
            .as_ref()
            .map(chat_brain::render_brain_markdown)
            .unwrap_or_default();
    let links = if link_names.is_empty() {
        String::new()
    } else {
        let items: Vec<String> = link_names.iter().map(|n| format!("- [[{n}]]")).collect();
        format!("\n## Links\n\n{}\n", items.join("\n"))
    };
    let empty = JValue::Arr(Vec::new());
    let history = if matches!(history, JValue::Arr(_)) {
        history
    } else {
        &empty
    };
    let mut body =
        server_export::markdown::render_as_node(chat, history).map_err(|e| format!("{e:?}"))?;
    let budget = (MAX_NOTE_BYTES as i64 - (head.len() + links.len()) as i64 - 200).max(0) as usize;
    if body.len() > budget {
        // Keep the start (title and first turns) and say plainly that the rest is in noevia.
        let kept = body.as_bytes().get(..budget).unwrap_or_default();
        let cut = String::from_utf8_lossy(kept).into_owned();
        body = cut.trim_end_matches('\u{fffd}').to_string();
        body.push_str(
            "\n\n_(This chat is longer than a note can hold here; the rest is in noevia.)_\n",
        );
    }
    Ok(format!("{head}{body}{links}"))
}

fn hash(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn note_name(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".md").unwrap_or(name).to_string()
}

/// `a.localeCompare(b)` for chat ids: ICU root order over `[A-Za-z0-9_-]` (`_` < `-` < digits <
/// letters, case after the letters themselves, lower before upper); anything else by code point.
fn locale_compare(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let plain = |s: &str| {
        s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
    };
    if !(plain(a) && plain(b)) {
        return a.cmp(b);
    }
    let primary = |c: u8| match c {
        b'_' => (0u8, 0u8),
        b'-' => (1, 0),
        b'0'..=b'9' => (2, c),
        _ => (3, c.to_ascii_lowercase()),
    };
    let pa: Vec<_> = a.bytes().map(primary).collect();
    let pb: Vec<_> = b.bytes().map(primary).collect();
    match pa.cmp(&pb) {
        Ordering::Equal => {}
        other => return other,
    }
    // Tertiary: at the first difference of case, the lower case letter first.
    for (x, y) in a.bytes().zip(b.bytes()) {
        if x != y {
            return if x.is_ascii_lowercase() {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
    }
    Ordering::Equal
}

// ── The pass ───────────────────────────────────────────────────────────────────────────────────

type Notes = Vec<(String, JValue)>;

fn entry<'a>(notes: &'a Notes, id: &str) -> Option<&'a JValue> {
    notes.iter().find(|(k, _)| k == id).map(|(_, v)| v)
}

fn remove(notes: &mut Notes, id: &str) {
    notes.retain(|(k, _)| k != id);
}

fn put(notes: &mut Notes, id: &str, path: &str, version: &Option<String>, meta: &str) {
    let record = JValue::obj([
        ("path", JValue::Str(path.to_string())),
        ("version", version.clone().map_or(JValue::Null, JValue::Str)),
        ("meta", JValue::Str(meta.to_string())),
    ]);
    wtf16::set(notes, id, record);
}

/// A chat with the project it is listed under (`None`: a free chat).
struct Live {
    chat: JValue,
    id: String,
    project: Option<String>,
}

fn stamp(chat: &JValue) -> f64 {
    let n = |k: &str| chat.get(k).as_num().filter(|v| *v != 0.0 && !v.is_nan());
    n("createdAt").or_else(|| n("updatedAt")).unwrap_or(0.0)
}

/// One pass: write what changed, move what was renamed, trash what is gone. `Ok(false)` when any
/// note failed (the rest still ran; the failed ones are retried).
pub async fn sync(host: &dyn Host, user: &str, dirty: &HashSet<String>) -> Result<bool, String> {
    let state = host.index_read(user);
    let mut notes: Notes = match state.get("notes") {
        JValue::Obj(items) => items.clone(),
        _ => Vec::new(),
    };
    // A name remembered as someone else's is freed once that note is gone from the vault.
    let keys: Vec<String> = notes.iter().map(|(k, _)| k.clone()).collect();
    for key in keys.iter().filter(|k| k.starts_with("taken:")) {
        let path = entry(&notes, key).and_then(|e| e.get("path").as_str().map(str::to_string));
        match path.filter(|p| inside_mirror(p)) {
            None => remove(&mut notes, key),
            Some(path) => {
                if let Ok(read) = read_note(host, user, &path).await {
                    if read.content.is_none() {
                        remove(&mut notes, key);
                    }
                }
            }
        }
    }
    let lists = host.lists(user)?;
    let mut live: Vec<Live> = Vec::new();
    let mut take = |chat: &JValue, project: Option<String>| {
        if let Some(id) = chat.get("id").as_str() {
            live.push(Live {
                chat: chat.clone(),
                id: id.to_string(),
                project,
            });
        }
    };
    for chat in &lists.free_chats {
        take(chat, None);
    }
    for project in &lists.projects {
        let name = project
            .get("name")
            .as_str()
            .map_or("Project".to_string(), str::to_string);
        if let JValue::Arr(chats) = project.get("chats") {
            for chat in chats {
                take(chat, Some(name.clone()));
            }
        }
    }
    // Stable order so two chats with one title always get the same names.
    live.sort_by(|a, b| {
        let diff = stamp(&a.chat) - stamp(&b.chat);
        if diff != 0.0 && !diff.is_nan() {
            return diff.partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal);
        }
        locale_compare(&a.id, &b.id)
    });
    let live_ids: HashSet<&str> = live.iter().map(|l| l.id.as_str()).collect();

    // Paths: a chat keeps its note while its folder and title stay the same (including a " (2)"
    // suffix it was given); otherwise it gets the first free name in its folder.
    let mut taken: HashSet<String> = notes
        .iter()
        .filter(|(id, n)| live_ids.contains(id.as_str()) || n.get("foreign").truthy())
        .filter_map(|(_, n)| n.get("path").as_str().map(str::to_string))
        .collect();
    let mut want: HashMap<String, String> = HashMap::new();
    for l in &live {
        let folder = folder_for(l.project.as_deref());
        let base = format!(
            "{folder}/{}",
            safe_name(l.chat.get("title"), "Untitled chat")
        );
        let current = entry(&notes, &l.id)
            .and_then(|e| e.get("path").as_str())
            .filter(|p| !p.is_empty())
            .map(str::to_string);
        if let Some(current) = &current {
            if numbered(current, &base) {
                want.insert(l.id.clone(), current.clone());
                continue;
            }
            taken.remove(current);
        }
        let mut path = format!("{base}.md");
        let mut n = 2;
        while taken.contains(&path) {
            path = format!("{base} ({n}).md");
            n += 1;
        }
        taken.insert(path.clone());
        want.insert(l.id.clone(), path);
    }

    let mut ok = true;
    let mut made: HashSet<String> = HashSet::new();
    for l in &live {
        let target = want.get(&l.id).cloned().unwrap_or_default();
        if !inside_mirror(&target) {
            ok = false;
            host.log(&format!("chat-vault-mirror: refused path {target}"));
            continue;
        }
        let mut link_names: Vec<String> = Vec::new();
        if let JValue::Arr(links) = l.chat.get("frame").get("links") {
            let mut seen: HashSet<&str> = HashSet::new();
            for id in links.iter().filter_map(JValue::as_str) {
                if seen.insert(id) && id != l.id {
                    if let Some(path) = want.get(id) {
                        link_names.push(note_name(path));
                    }
                }
            }
        }
        let brain = host.read_brain(user, &l.id);
        // A brain joins the fingerprint only when there is one, so notes without a brain are not rewritten.
        let mut parts = vec![
            l.chat.get("title").clone(),
            l.chat.get("createdAt").clone(),
            l.chat.get("updatedAt").clone(),
            match l.chat.get("frame") {
                JValue::Undefined => JValue::Null,
                f => f.clone(),
            },
            l.project.clone().map_or(JValue::Null, JValue::Str),
            JValue::Arr(link_names.iter().cloned().map(JValue::Str).collect()),
        ];
        if let Some(b) = &brain {
            parts.push(b.clone());
        }
        let meta = hash(&wtf16::stringify(&JValue::Arr(parts)).unwrap_or_default());
        let before = entry(&notes, &l.id).cloned();
        if let Some(e) = &before {
            if e.get("path").as_str() == Some(target.as_str())
                && e.get("meta").as_str() == Some(meta.as_str())
                && !dirty.contains(&l.id)
            {
                continue;
            }
        }
        let done = note(
            host,
            user,
            l,
            &target,
            &link_names,
            brain.as_ref(),
            &meta,
            before.as_ref(),
            &mut notes,
            &mut made,
        )
        .await;
        if let Err(fault) = done {
            ok = false;
            // Remember the name as someone else's, so the next pass picks a free one instead.
            if let Some(path) = &fault.taken {
                let record = JValue::obj([
                    ("path", JValue::Str(path.clone())),
                    ("foreign", JValue::Bool(true)),
                ]);
                wtf16::set(&mut notes, &format!("taken:{path}"), record);
            }
            host.log(&format!(
                "chat-vault-mirror: note failed {} {}",
                l.id,
                fault.text()
            ));
        }
    }

    // Deleted (tombstoned) chats: the note goes to the Diary's Trash. Absence alone never trashes.
    let indexed: Vec<String> = notes
        .iter()
        .map(|(k, _)| k.clone())
        .filter(|k| !k.starts_with("taken:"))
        .collect();
    let mut gone: Vec<String> = Vec::new();
    if live.is_empty() && !indexed.is_empty() {
        // Sanity brake: an empty list next to mirrored notes is far likelier a bad read than a user
        // who deleted everything at once. Skip trashing; a later pass with a real list catches up.
        host.log(&format!(
            "chat-vault-mirror: empty chat list with mirrored notes, trash pass skipped {}",
            indexed.len()
        ));
    } else if let Some(tombstones) = host.deleted(user) {
        gone = indexed
            .into_iter()
            .filter(|id| !live_ids.contains(id.as_str()) && tombstones.contains(id))
            .collect();
    }
    for id in gone {
        let path = entry(&notes, &id).and_then(|e| e.get("path").as_str().map(str::to_string));
        let Some(path) = path.filter(|p| inside_mirror(p)) else {
            remove(&mut notes, &id);
            continue;
        };
        match trash(host, user, &path).await {
            Ok(()) => remove(&mut notes, &id),
            Err(fault) => {
                ok = false;
                host.log(&format!(
                    "chat-vault-mirror: trash failed {id} {}",
                    fault.text()
                ));
            }
        }
    }
    let mut next = match state {
        JValue::Obj(items) => items,
        _ => Vec::new(),
    };
    wtf16::set(&mut next, "notes", JValue::Obj(notes));
    host.index_write(user, &JValue::Obj(next))?;
    Ok(ok)
}

/// `^<base> \(\d+\)\.md$`, or `<base>.md` itself.
fn numbered(current: &str, base: &str) -> bool {
    let Some(rest) = current.strip_prefix(base) else {
        return false;
    };
    if rest == ".md" {
        return true;
    }
    rest.strip_prefix(" (")
        .and_then(|r| r.strip_suffix(").md"))
        .is_some_and(|d| !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit()))
}

async fn read_note(host: &dyn Host, user: &str, path: &str) -> Result<Read, Fault> {
    match host.read(user, path).await {
        Ok(r) => Ok(r),
        Err(e) if e.missing() => Ok(Read::default()),
        Err(e) => Err(e),
    }
}

async fn ensure_folder(
    host: &dyn Host,
    user: &str,
    folder: &str,
    made: &mut HashSet<String>,
) -> Result<(), Fault> {
    for path in [ROOT, folder] {
        if made.contains(path) {
            continue;
        }
        // 405: it already exists (or the storage creates folders on write). Either way, go on.
        match host.mkdir(user, path).await {
            Ok(()) => {}
            Err(e) if e.status == Some(405) => {}
            Err(e) => return Err(e),
        }
        made.insert(path.to_string());
    }
    Ok(())
}

fn taken_by_someone(target: &str) -> Fault {
    Fault {
        status: Some(409),
        message: "a note noevia did not write already has this name".into(),
        taken: Some(target.to_string()),
    }
}

/// One chat's note: render it, move it if it was renamed, keep an edited copy, write it.
#[allow(clippy::too_many_arguments)]
async fn note(
    host: &dyn Host,
    user: &str,
    l: &Live,
    target: &str,
    link_names: &[String],
    brain: Option<&JValue>,
    meta: &str,
    before: Option<&JValue>,
    notes: &mut Notes,
    made: &mut HashSet<String>,
) -> Result<(), Fault> {
    let plain = |m: String| Fault::new(None, m);
    let folder = target.rsplit_once('/').map_or(target, |(f, _)| f);
    ensure_folder(host, user, folder, made).await?;
    let history = host.read_history(user, &l.id).map_err(plain)?;
    let content =
        render_note(&l.chat, l.project.as_deref(), &history, link_names, brain).map_err(plain)?;
    let known = before.and_then(|e| e.get("version").as_str().map(str::to_string));
    let old = before.and_then(|e| {
        e.get("path")
            .as_str()
            .filter(|p| !p.is_empty() && *p != target)
    });
    let at = old.unwrap_or(target).to_string();
    let mut current = read_note(host, user, &at).await?;
    if at != target {
        // Renamed or moved to another project: move the note itself, so links in the vault follow it.
        // The destination is checked whether or not the old note still exists: a note at the new
        // name that is not this chat's own last write is never overwritten.
        let dest = read_note(host, user, target).await?;
        let ours = dest.content.is_some() && known.is_some() && dest.version == known;
        if dest.content.is_some() && !ours {
            return Err(taken_by_someone(target));
        }
        if current.content.is_some() && dest.content.is_none() {
            let op = Op::Move {
                path: at.clone(),
                destination: target.to_string(),
                version: current.version.clone(),
            };
            host.ops(user, op).await?;
            current = read_note(host, user, target).await?;
        } else {
            let safe = ours && current.content.is_some() && inside_mirror(&at);
            if safe && current.version != known {
                // The old note was edited since noevia wrote it: it is no longer ours, so it stays put.
                host.log(&format!(
                    "chat-vault-mirror: old note skipped, edited {} {at}",
                    l.id
                ));
            } else if safe {
                // The destination is already this chat's own last write: the old note would be left
                // behind unindexed, so it goes to Trash with the same guarded delete the trash pass
                // uses. A failure here is logged only; the old note stays and nothing is lost.
                let op = Op::Delete {
                    path: at.clone(),
                    version: current.version.clone(),
                };
                if let Err(e) = host.ops(user, op).await {
                    host.log(&format!(
                        "chat-vault-mirror: old note trash failed {} {}",
                        l.id,
                        e.text()
                    ));
                }
            }
            current = dest;
        }
    } else if before.is_none() && current.content.is_some() {
        // A note noevia did not write is in the way: never overwrite it; take the next free name.
        return Err(taken_by_someone(target));
    }
    if current.content.as_deref() == Some(content.as_str()) {
        put(notes, &l.id, target, &current.version, meta);
        return Ok(());
    }
    // Edited in the vault since noevia last wrote it: keep that copy in Trash before replacing it.
    // An unknown last version counts as possibly edited.
    if current.content.is_some()
        && before.is_some()
        && (known.is_none() || current.version != known)
    {
        let op = Op::Preserve {
            path: target.to_string(),
            version: current.version.clone(),
        };
        host.ops(user, op).await?;
    }
    let written = host
        .write(user, target, &content, current.version.as_deref())
        .await?;
    put(notes, &l.id, target, &written, meta);
    Ok(())
}

/// The trash pass for one tombstoned chat's note.
async fn trash(host: &dyn Host, user: &str, path: &str) -> Result<(), Fault> {
    let stat = match host
        .ops(
            user,
            Op::Stat {
                path: path.to_string(),
            },
        )
        .await
    {
        Ok(stat) => stat,
        Err(e) if e.missing() => None,
        Err(e) => return Err(e),
    };
    if let Some(stat) = stat.filter(|s| !s.is_dir) {
        let op = Op::Delete {
            path: path.to_string(),
            version: stat.version,
        };
        host.ops(user, op).await?;
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn s(t: &str) -> JValue {
        JValue::Str(t.to_string())
    }

    #[test]
    fn names_are_safe_and_never_empty() {
        assert_eq!(safe_name(&s("  a/b:c  "), "x"), "a b c");
        assert_eq!(safe_name(&s("...hidden."), "x"), "hidden");
        assert_eq!(safe_name(&JValue::Null, "Untitled chat"), "Untitled chat");
        assert_eq!(safe_name(&s("con"), "x"), "con chat");
        assert_eq!(safe_name(&s("LPT3"), "x"), "LPT3 chat");
        assert_eq!(safe_name(&s(&"a".repeat(150)), "x").len(), 100);
        assert_eq!(folder_for(None), "Chats/Inbox");
        assert_eq!(folder_for(Some("inbox")), "Chats/inbox (project)");
    }

    #[test]
    fn only_notes_two_levels_down_are_inside_the_mirror() {
        assert!(inside_mirror("Chats/Inbox/a.md"));
        for bad in [
            "Chats/a.md",
            "Chats/../a.md",
            "Chats/.x/a.md",
            "Chats/x/.a.md",
            "Chats/x/a.txt",
            "Other/x/a.md",
            "Chats/x/y/a.md",
        ] {
            assert!(!inside_mirror(bad), "{bad}");
        }
    }

    #[test]
    fn iso_is_the_dates_own() {
        assert_eq!(iso(1.0).unwrap(), "1970-01-01T00:00:00.001Z");
        assert_eq!(
            iso(1_700_000_000_123.0).unwrap(),
            "2023-11-14T22:13:20.123Z"
        );
        assert!(iso(9e15).is_err());
    }

    #[test]
    fn ids_order_like_the_collator() {
        use std::cmp::Ordering::*;
        assert_eq!(locale_compare("a", "B"), Less);
        assert_eq!(locale_compare("a", "A"), Less);
        assert_eq!(locale_compare("a-1", "a1"), Less);
        assert_eq!(locale_compare("9", "a"), Less);
    }
}
