//! `GET /api/brain/status` and `GET /api/brain/activity`: the status line and the live activity of the
//! "Brain (Logseq graph)" page (noevia#3488).
//!
//! Activity is an in-memory feed of what chat reads from and writes to the account's graph: page names and
//! how they relate, a timestamp, never page text. The last [`MAX_EVENTS`] of this process per account;
//! `?since=<seq>` returns only newer ones, `next` is the value to ask with next.
//!
//! Any signed-in account reads its own graph's state: whether the feature is on, the graph's folder
//! name (relative to the account's workspace, never an absolute path), how many pages and journal days
//! it holds and when a file in it last changed. Read-only: nothing is created, and a missing folder is
//! `exists: false`. The scan is bounded ([`MAX_ENTRIES`] per folder) and runs off the async runtime.

use crate::{chat_graph, identity, reply, App};
use axum::{
    body::Body,
    http::{Method, Request, Response, StatusCode},
    response::IntoResponse,
};
use serde_json::json;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::UNIX_EPOCH;

pub const STATUS: &str = "/api/brain/status";
pub const ACTIVITY: &str = "/api/brain/activity";
pub const PATHS: [&str; 2] = [STATUS, ACTIVITY];
/// One page by name (`/api/brain/pages/<name>`, a namespace's `/` stays a path separator, each segment
/// percent-encoded). The route row takes any suffix, which the route patterns cannot express (like the storage
/// browse): routes.rs decides it before the generic table.
pub const PAGES: &str = "/api/brain/pages";
pub const PAGES_ROUTE: &str = "/api/brain/pages{*?}";
/// Longest page name taken (bytes, decoded).
const MAX_NAME_BYTES: usize = 300;
/// Most markdown returned (bytes); more is cut at a character boundary and `truncated` says so.
const MAX_MARKDOWN: usize = 64 * 1024;
/// Most names listed under `links` and under `backlinks`.
const MAX_LISTED: usize = 200;

/// Whether `path` is the pages route or below it.
pub fn is_pages(path: &str) -> bool {
    path == PAGES
        || path
            .strip_prefix(PAGES)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// One path segment, percent-decoded; `None` for bad encoding, bad UTF-8, an empty segment, `.` or `..`, a
/// backslash, a NUL or any control character.
fn decode_segment(seg: &str) -> Option<String> {
    let bytes = seg.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&c) = bytes.get(i) {
        if c == b'%' {
            let h = hex(*bytes.get(i + 1)?)?;
            let l = hex(*bytes.get(i + 2)?)?;
            out.push(h * 16 + l);
            i += 3;
        } else {
            out.push(c);
            i += 1;
        }
    }
    let s = String::from_utf8(out).ok()?;
    let bad = s.is_empty()
        || s == "."
        || s == ".."
        || s.contains(['/', '\\'])
        || s.chars().any(char::is_control);
    (!bad).then_some(s)
}

/// The page name a pages path asks for: the segments after the route, decoded and joined with `/`.
pub fn page_name(path: &str) -> Option<String> {
    let rest = path.strip_prefix(PAGES)?.strip_prefix('/')?;
    let mut parts = Vec::new();
    for seg in rest.split('/') {
        parts.push(decode_segment(seg)?);
    }
    let name = parts.join("/");
    (name.len() <= MAX_NAME_BYTES).then_some(name)
}

/// What one page read found.
#[derive(Debug, PartialEq, Eq)]
pub struct PageView {
    pub name: String,
    pub markdown: String,
    pub links: Vec<String>,
    pub backlinks: Vec<String>,
    pub truncated: bool,
}

/// Reads one page of the graph below `user_dir`, with its links and backlinks (names only). `None`: no graph or
/// no such page.
pub fn read_page(user_dir: &Path, name: &str, now_ms: i64) -> Option<PageView> {
    use chat_graph_writer::root::{Brain, Place};
    use chat_graph_writer::{ReadLimits, Relation, Target};
    let reader = Brain::new(chat_graph::graph_root(user_dir))
        .reader(&Place::Legacy)
        .ok()?;
    let limits = ReadLimits {
        max_pages: 100,
        max_page_bytes: 32 * 1024,
        max_total_bytes: 256 * 1024,
        ..ReadLimits::default()
    };
    let ctx = reader
        .read_context(
            &Target::Page {
                name: name.to_owned(),
            },
            now_ms,
            &limits,
        )
        .ok()?;
    let cur = ctx.pages.iter().find(|p| p.relation == Relation::Current)?;
    let mut markdown = String::new();
    for block in cur.user_blocks.iter().chain(&cur.noevia_blocks) {
        markdown.push_str("- ");
        markdown.push_str(block);
        markdown.push('\n');
    }
    let mut truncated = cur.truncated;
    if markdown.len() > MAX_MARKDOWN {
        let mut end = MAX_MARKDOWN;
        while !markdown.is_char_boundary(end) {
            end -= 1;
        }
        markdown.truncate(end);
        truncated = true;
    }
    let names = |rel: Relation| -> Vec<String> {
        ctx.pages
            .iter()
            .filter(|p| p.relation == rel)
            .take(MAX_LISTED)
            .map(|p| clip(&p.name))
            .collect()
    };
    Some(PageView {
        name: cur.name.clone(),
        markdown,
        links: names(Relation::Link),
        backlinks: names(Relation::Backlink),
        truncated,
    })
}
/// Most events kept per account.
pub const MAX_EVENTS: usize = 200;
/// Most accounts with a feed at once (a bound on memory; the oldest-seen account is dropped past it).
const MAX_ACCOUNTS: usize = 256;
/// Longest page name kept (characters).
const MAX_NAME: usize = 200;

/// One read or write of a page. `from` is the page the event hangs off (the chat's page): an edge
/// `from -> page`; absent for the chat's own page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub seq: u64,
    /// `read` or `write`.
    pub kind: &'static str,
    /// `current`, `link`, `backlink`, `journal` or `project`.
    pub relation: &'static str,
    pub page: String,
    pub from: Option<String>,
    pub at_ms: i64,
}

static SEQ: AtomicU64 = AtomicU64::new(0);
static LOG: LazyLock<Mutex<HashMap<PathBuf, VecDeque<Event>>>> = LazyLock::new(Mutex::default);

fn clip(name: &str) -> String {
    name.chars().take(MAX_NAME).collect()
}

/// Notes one page read or written for the account whose workspace is `user_dir`.
pub fn record(
    user_dir: &Path,
    kind: &'static str,
    relation: &'static str,
    page: &str,
    from: Option<&str>,
    at_ms: i64,
) {
    let Ok(mut log) = LOG.lock() else { return };
    if log.len() >= MAX_ACCOUNTS && !log.contains_key(user_dir) {
        let drop_key = log
            .iter()
            .min_by_key(|(_, q)| q.back().map_or(0, |e| e.seq))
            .map(|(k, _)| k.clone());
        if let Some(k) = drop_key {
            log.remove(&k);
        }
    }
    let q = log.entry(user_dir.to_path_buf()).or_default();
    if q.len() >= MAX_EVENTS {
        q.pop_front();
    }
    q.push_back(Event {
        seq: SEQ.fetch_add(1, Ordering::Relaxed) + 1,
        kind,
        relation,
        page: clip(page),
        from: from.map(clip),
        at_ms,
    });
}

/// The account's events with a sequence above `since`, oldest first, and the sequence to ask with next.
pub fn events_since(user_dir: &Path, since: u64) -> (Vec<Event>, u64) {
    let Ok(log) = LOG.lock() else {
        return (Vec::new(), since);
    };
    let events: Vec<Event> = log
        .get(user_dir)
        .map(|q| q.iter().filter(|e| e.seq > since).cloned().collect())
        .unwrap_or_default();
    let next = events.last().map_or(since, |e| e.seq);
    (events, next)
}
/// Most directory entries looked at per folder: a bound on the work, not a limit on the graph.
pub const MAX_ENTRIES: usize = 20_000;

/// What a scan of one graph folder found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Scan {
    pub pages: usize,
    pub journals: usize,
    /// Milliseconds since the epoch of the newest change, if any file was seen.
    pub last_write_ms: Option<i64>,
    /// The scan stopped at [`MAX_ENTRIES`] in some folder: the counts are lower bounds.
    pub truncated: bool,
}

/// A real directory: a symlink is not followed (the writer and the reader refuse one too).
fn is_real_dir(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

fn scan_folder(dir: &Path, newest: &mut Option<i64>) -> (usize, bool) {
    if !is_real_dir(dir) {
        return (0, false);
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return (0, false);
    };
    let mut count = 0;
    for (seen, entry) in rd.flatten().enumerate() {
        if seen >= MAX_ENTRIES {
            return (count, true);
        }
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("md") {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        count += 1;
        let ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_millis()).ok());
        if let Some(ms) = ms {
            if newest.is_none_or(|n| ms > n) {
                *newest = Some(ms);
            }
        }
    }
    (count, false)
}

/// Scans a graph root (`pages/` and `journals/`).
pub fn scan(root: &Path) -> Scan {
    let mut newest = None;
    let (pages, t1) = scan_folder(&root.join("pages"), &mut newest);
    let (journals, t2) = scan_folder(&root.join("journals"), &mut newest);
    Scan {
        pages,
        journals,
        last_write_ms: newest,
        truncated: t1 || t2,
    }
}

pub async fn serve(app: &Arc<App>, req: Request<Body>, path: String) -> Response<Body> {
    let (parts, _) = req.into_parts();
    let is_activity = path == ACTIVITY;
    let page_path = is_pages(&path).then(|| path.clone());
    let creds = identity::creds_of(&parts);
    let layer = Arc::clone(&app.identity);
    let now = identity::now_ms();
    let id =
        match tokio::task::spawn_blocking(move || layer.gate_blocking(&creds, &path, now)).await {
            Ok(Ok(id)) => id,
            Ok(Err(rejection)) => return rejection.into_response(),
            Err(_) => return identity::Rejection::Unavailable.into_response(),
        };
    if parts.method != Method::GET {
        return reply::error(StatusCode::METHOD_NOT_ALLOWED, "method not allowed", true);
    }
    let Some(data_dir) = app.config.data_dir.clone() else {
        return reply::error(StatusCode::NOT_FOUND, "not found", true);
    };
    let Ok(user_dir) = server_projects::store::user_dir(&data_dir, &id.user.id) else {
        return reply::error(StatusCode::NOT_FOUND, "not found", true);
    };
    if let Some(p) = page_path {
        let Some(name) = page_name(&p) else {
            return reply::error(StatusCode::BAD_REQUEST, "bad page name", true);
        };
        let now = identity::now_ms();
        let found = tokio::task::spawn_blocking(move || read_page(&user_dir, &name, now)).await;
        return match found {
            Ok(Some(v)) => reply::json_text(
                StatusCode::OK,
                json!({"name": v.name, "markdown": v.markdown, "links": v.links,
                    "backlinks": v.backlinks, "truncated": v.truncated})
                .to_string(),
                true,
            ),
            Ok(None) => reply::error(StatusCode::NOT_FOUND, "no such page", true),
            Err(_) => reply::error(StatusCode::INTERNAL_SERVER_ERROR, "page unavailable", true),
        };
    }
    if is_activity {
        let since = parts
            .uri
            .query()
            .and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("since=")))
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        let (events, next) = events_since(&user_dir, since);
        let list: Vec<_> = events
            .iter()
            .map(|e| {
                json!({"seq": e.seq, "kind": e.kind, "relation": e.relation,
                    "page": e.page, "from": e.from, "atMs": e.at_ms})
            })
            .collect();
        let body = json!({"enabled": chat_graph::enabled(app), "events": list, "next": next});
        return reply::json_text(StatusCode::OK, body.to_string(), true);
    }
    let enabled = chat_graph::enabled(app);
    let root = chat_graph::graph_root(&user_dir);
    let found = tokio::task::spawn_blocking(move || {
        let exists = is_real_dir(&root);
        (exists, if exists { scan(&root) } else { Scan::default() })
    })
    .await;
    let Ok((exists, s)) = found else {
        return reply::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "status unavailable",
            true,
        );
    };
    let body = json!({
        "enabled": enabled,
        "folder": chat_graph::FOLDER,
        "exists": exists,
        "pages": s.pages,
        "journals": s.journals,
        "lastWriteMs": s.last_write_ms,
        "truncated": s.truncated,
    });
    reply::json_text(StatusCode::OK, body.to_string(), true)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_folder_scans_empty_and_md_files_are_counted() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(scan(&dir.path().join("none")), Scan::default());
        std::fs::create_dir_all(dir.path().join("pages")).unwrap();
        std::fs::create_dir_all(dir.path().join("journals")).unwrap();
        std::fs::write(dir.path().join("pages/a.md"), "x").unwrap();
        std::fs::write(dir.path().join("pages/b.md"), "x").unwrap();
        std::fs::write(dir.path().join("pages/c.txt"), "x").unwrap();
        std::fs::write(dir.path().join("journals/2026_01_01.md"), "x").unwrap();
        let s = scan(dir.path());
        assert_eq!((s.pages, s.journals, s.truncated), (2, 1, false));
        assert!(s.last_write_ms.is_some());
    }

    #[test]
    fn page_names_decode_per_segment_and_refuse_traversal() {
        assert_eq!(
            page_name("/api/brain/pages/Garden").as_deref(),
            Some("Garden")
        );
        assert_eq!(
            page_name("/api/brain/pages/Plants/Tomato%20beds").as_deref(),
            Some("Plants/Tomato beds")
        );
        assert_eq!(
            page_name("/api/brain/pages/caf%C3%A9").as_deref(),
            Some("caf\u{e9}")
        );
        for bad in [
            "/api/brain/pages",
            "/api/brain/pages/",
            "/api/brain/pages/..",
            "/api/brain/pages/a/../b",
            "/api/brain/pages/a//b",
            "/api/brain/pages/%2e%2e",
            "/api/brain/pages/a%2Fb",
            "/api/brain/pages/a%5Cb",
            "/api/brain/pages/a%00b",
            "/api/brain/pages/%zz",
            "/api/brain/pages/%ff",
            "/api/brain/pages/%",
        ] {
            assert_eq!(page_name(bad), None, "{bad}");
        }
        assert_eq!(
            page_name(&format!("/api/brain/pages/{}", "x".repeat(301))),
            None
        );
        assert!(is_pages("/api/brain/pages") && is_pages("/api/brain/pages/a"));
        assert!(!is_pages("/api/brain/pagesx") && !is_pages("/api/brain/status"));
    }

    #[test]
    fn a_page_is_read_with_its_links_and_backlinks_and_a_missing_one_is_none() {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path();
        assert_eq!(read_page(user, "Garden", 0), None);
        let root = chat_graph::graph_root(user);
        std::fs::create_dir_all(root.join("pages")).unwrap();
        std::fs::create_dir_all(root.join("journals")).unwrap();
        std::fs::write(root.join("pages/Garden.md"), "- Plant [[Tomatoes]] early\n").unwrap();
        std::fs::write(root.join("pages/Tomatoes.md"), "- Likes sun\n").unwrap();
        std::fs::write(root.join("pages/Notes.md"), "- See [[Garden]]\n").unwrap();
        let v = read_page(user, "garden", 0).unwrap();
        assert_eq!(v.name, "Garden");
        assert!(v.markdown.contains("Plant [[Tomatoes]] early"), "{v:?}");
        assert_eq!(v.links, ["Tomatoes"]);
        assert_eq!(v.backlinks, ["Notes"]);
        assert_eq!(read_page(user, "Nope", 0), None);
    }

    #[test]
    fn activity_is_per_account_ordered_bounded_and_resumable() {
        let (a, b) = (Path::new("/qa/brain-a"), Path::new("/qa/brain-b"));
        record(a, "read", "link", "Garden", Some("Chat one"), 5);
        record(b, "write", "current", "Other", None, 6);
        for i in 0..(MAX_EVENTS + 5) {
            record(a, "write", "current", &format!("P{i}"), None, 7);
        }
        let (all, next) = events_since(a, 0);
        assert_eq!(all.len(), MAX_EVENTS);
        assert!(all.windows(2).all(|w| w[0].seq < w[1].seq));
        assert!(all.iter().all(|e| e.page != "Other"));
        assert_eq!(events_since(a, next), (Vec::new(), next));
        record(a, "read", "journal", "2026-01-01", Some("P1"), 8);
        let (more, _) = events_since(a, next);
        assert_eq!(more.len(), 1);
        assert_eq!(more[0].from.as_deref(), Some("P1"));
        let long = "x".repeat(MAX_NAME + 50);
        record(b, "read", "link", &long, None, 9);
        assert!(events_since(b, 0)
            .0
            .iter()
            .any(|e| e.page.len() == MAX_NAME));
    }
}
