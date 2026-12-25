//! Every way that writes a file into a project or a linked folder is in the list below, with the door it passes
//! (server-projects `origins`: `tool` and `call` before a tool writes, `person` after an upload), or why it needs none.
//! A new caller of the low-level writers, or of the project's list of files, fails here until somebody has said which.
//! Then the door itself: a tool call is noted before it is made, whoever answers it.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
use js_json::JValue;
use noevia_server::mcp_call::{execute, Backend, Credential, Failed, Request, Session};
use noevia_server::mcp_discovery_actor::ServerSpec;
use server_projects::origins::{Known, Origin};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tool_rate_limit::RateLimit;

/// Looked for with all white space taken out.
const WRITERS: [&str; 12] = [
    "writes::write_file(",
    ".write_new(",
    "uploads::ingest(",
    "storage.write(",
    "remote.write(",
    "session.write(",
    ",\"files\",",
    "text_write::write_text(",
    "text_write_op::write_as(",
    "origins::tool(",
    "origins::call(",
    "origins::person(",
];

/// File, writer, how often, and the door.
#[rustfmt::skip]
const KNOWN: &[(&str, &str, usize, &str)] = &[
    ("bins/noevia-server/src/mcp_call.rs", "origins::call(", 1, "every tool call that writes: storage_write_file, Nextcloud, any other server"),
    ("bins/noevia-server/src/origins_op.rs", "origins::tool(", 1, "a project file core saves itself, NOEVIA_RUST_PROJECT_WRITE off"),
    ("bins/noevia-server/src/project_storage_io.rs", "writes::write_file(", 1, "project_storage.rs"),
    ("bins/noevia-server/src/source_storage_io.rs", "writes::write_file(", 1, "SourceStorage::write, see storage.write"),
    ("bins/noevia-server/src/inapp_writes.rs", "text_write_op::write_as(", 1, "the project tools with NOEVIA_RUST_INAPP_WRITES=1: text_write"),
    ("bins/noevia-server/src/text_write_op.rs", "text_write::write_text(", 1, "the project tools without it, and /v1/projects/text-write: text_write"),
    ("crates/storage-tools/src/lib.rs", "writes::write_file(", 1, "storage_write_file, through mcp_call.rs"),
    ("crates/browser-task/src/service.rs", "origins::call(", 1, "a browser task, at its start and for what it types"),
    ("crates/embedding-worker/src/media_documents.rs", ",\"files\",", 1, "reads a document again: same bytes, same record"),
    ("crates/embedding-worker/src/media_runtime.rs", ",\"files\",", 1, "no project's list"),
    ("crates/model-autoconfig/src/files.rs", ",\"files\",", 1, "no project's list"),
    ("crates/model-autoconfig/src/lib.rs", ",\"files\",", 1, "no project's list"),
    ("crates/model-autoconfig/src/spec.rs", ",\"files\",", 1, "no project's list"),
    ("crates/role-context/src/guard.rs", ",\"files\",", 1, "no project's list"),
    ("crates/server-projects/src/config.rs", ",\"files\",", 1, "the settings page: no record, or his content no longer"),
    ("crates/server-projects/src/diary_folder.rs", ",\"files\",", 1, "takes files out"),
    ("crates/server-projects/src/extract_queue.rs", ",\"files\",", 2, "reads a document again: same bytes, same record"),
    ("crates/server-projects/src/files.rs", ",\"files\",", 1, "takes files out"),
    ("crates/server-projects/src/origins.rs", ",\"files\",", 1, "the record itself"),
    ("crates/server-projects/src/project_documents.rs", ",\"files\",", 2, "the documents page: no record"),
    ("crates/server-projects/src/project_storage.rs", ".write_new(", 1, "files given as the project is made: no record"),
    ("crates/server-projects/src/project_storage.rs", ",\"files\",", 1, "the same"),
    ("crates/server-projects/src/research_report.rs", "storage.write(", 2, "an empty trial, taken away again"),
    ("crates/server-projects/src/research_report.rs", "origins::tool(", 1, "the report"),
    ("crates/server-projects/src/skill_routes.rs", ",\"files\",", 1, "an installed skill: no record"),
    ("crates/server-projects/src/sync.rs", "uploads::ingest(", 2, "copies what is there: known by content, name or path"),
    ("crates/server-projects/src/sync.rs", ",\"files\",", 2, "the same"),
    ("crates/server-projects/src/text_write.rs", "uploads::ingest(", 1, "the project tools, after origins::tool"),
    ("crates/server-projects/src/text_write.rs", ",\"files\",", 1, "the same"),
    ("crates/server-projects/src/text_write.rs", "origins::tool(", 2, "before the write, and for another name after it"),
    ("crates/server-projects/src/upload.rs", "uploads::ingest(", 1, "his upload, and the report without origins::person"),
    ("crates/server-projects/src/upload.rs", "storage.write(", 1, "his upload into a folder"),
    ("crates/server-projects/src/upload.rs", ",\"files\",", 3, "the same"),
    ("crates/server-projects/src/upload.rs", "origins::person(", 1, "all three"),
    ("crates/server-projects/src/uploads_ingest.rs", "storage.write(", 1, "uploads::ingest"),
    ("crates/server-projects/src/workspace.rs", ",\"files\",", 2, "what the page is shown; writes nothing"),
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let at = entry.unwrap().path();
        if at.is_dir() {
            rust_files(&at, out);
        } else if at.extension().is_some_and(|e| e == "rs") && !at.to_string_lossy().ends_with("tests.rs") {
            out.push(at);
        }
    }
}

/// The code without white space, whole-line comments and the test module at its end.
fn code(at: &Path) -> String {
    let text = std::fs::read_to_string(at).unwrap();
    let all: String = text
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .flat_map(str::split_whitespace)
        .collect();
    const TEST: &str = "#[cfg(test)]";
    for (i, _) in all.match_indices(TEST) {
        let mut rest = &all[i + TEST.len()..];
        while rest.starts_with("#[") {
            rest = &rest[rest.find(']').unwrap() + 1..];
        }
        let end = rest.find(['{', ';']).unwrap_or(0);
        if rest.starts_with("mod") && rest[end..].starts_with('{') {
            return all[..i].to_owned();
        }
    }
    all
}

#[test]
fn every_way_that_writes_a_file_is_known_and_has_its_door() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let root = root.canonicalize().unwrap();
    let mut files = Vec::new();
    rust_files(&root.join("bins/noevia-server/src"), &mut files);
    for entry in std::fs::read_dir(root.join("crates")).unwrap() {
        let src = entry.unwrap().path().join("src");
        if src.is_dir() {
            rust_files(&src, &mut files);
        }
    }
    let mut found = BTreeSet::new();
    for at in files {
        let text = code(&at);
        let name = at.strip_prefix(&root).unwrap().to_str().unwrap().to_owned();
        for writer in WRITERS {
            let n = text.matches(writer).count();
            if n > 0 {
                found.insert((name.clone(), writer.to_owned(), n));
            }
        }
    }
    let known: BTreeSet<_> = KNOWN
        .iter()
        .map(|(file, writer, n, _)| ((*file).to_owned(), (*writer).to_owned(), *n))
        .collect();
    let new: Vec<_> = found.difference(&known).collect();
    let gone: Vec<_> = known.difference(&found).collect();
    assert!(
        new.is_empty() && gone.is_empty(),
        "a way that writes files is new or changed; give it its door (server_projects::origins) and say so here.\n\
         not in the list: {new:#?}\nno longer so: {gone:#?}"
    );
}

/// Which code writes a file is decided by these switches and no other. Whatever they say, the write is noted:
/// - `MCP_CALLS`: the front sends a tool call (`origins::call`), or core does, which asks `/v1/origins/note` first;
/// - `INAPP_WRITES`: a project tool runs in the front or in core; both end in `text_write`, or in core's own writer;
/// - `PROJECT_WRITE`: core hands the text to `text_write`, or saves it itself, which asks `/v1/origins/note` first
///   (and Code folders are off then);
/// - `STORAGE_TOOLS`: the storage tools exist or don't.
///
/// A new switch in these files fails here until somebody has said which writer it chooses.
#[test]
fn the_switches_that_choose_a_writer_are_all_known() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut found = BTreeSet::new();
    for at in [
        "rs/bins/noevia-server/src/mcp_call.rs",
        "rs/bins/noevia-server/src/inapp_writes.rs",
        "rs/bins/noevia-server/src/storage_tools_call.rs",
        "rs/bins/noevia-server/src/text_write_op.rs",
        "rs/bins/noevia-server/src/origins_op.rs",
        "rs/crates/server-projects/src/text_write.rs",
        "rs/crates/server-projects/src/upload.rs",
        "rs/crates/server-projects/src/uploads_ingest.rs",
        "core/server/mcp-wiring.cjs",
        "core/server/projects.cjs",
        "core/server/uploads.cjs",
        "core/server/mcp-internal-tools.cjs",
    ] {
        let text = std::fs::read_to_string(root.join(at)).unwrap();
        found.extend(
            text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .filter(|w| w.starts_with("NOEVIA_"))
                .map(str::to_owned),
        );
    }
    let known = [
        // Choose the writer.
        "NOEVIA_RUST_INAPP_WRITES",
        "NOEVIA_RUST_MCP_CALLS",
        "NOEVIA_RUST_PROJECT_WRITE",
        "NOEVIA_RUST_STORAGE_TOOLS",
        // Read, cut or schedule; write no file.
        "NOEVIA_AGENT_SCHEDULE_TOOLS",
        "NOEVIA_INAPP_CLIP_SAFE",
        "NOEVIA_LEGACY_UPSTREAM",
        "NOEVIA_QA_ALLOW_LOOPBACK_MCP",
        "NOEVIA_RUST_INAPP_READS",
        "NOEVIA_RUST_INAPP_SEARCH",
    ];
    assert_eq!(found, known.map(str::to_owned).into());
}

const USER: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
const DONE: &str = r#"{"content":[{"type":"text","text":"done"}]}"#;

/// A server with the in-app tools and one with the storage's own, which look at the record as the write arrives.
struct Fake {
    data: PathBuf,
    /// What the file would count as at the moment of the write.
    then: Mutex<Vec<Origin>>,
}

impl Fake {
    fn origin(&self) -> Origin {
        let f = js_json::parse(r#"{"name":"Work/told.md","source":"Work"}"#).unwrap();
        Known::read(&self.data.join("users").join(USER), "qa").of(&f, "a day")
    }
    fn arrived(&self) -> JValue {
        self.then.lock().unwrap().push(self.origin());
        js_json::parse(DONE).unwrap()
    }
}

impl Backend for Fake {
    fn now_ms(&self) -> f64 {
        1_700_000_000_000.0
    }
    fn data_dir(&self) -> Option<PathBuf> {
        Some(self.data.clone())
    }
    async fn servers(&self) -> Vec<ServerSpec> {
        [("noevia", "internal"), ("nextcloud", "nextcloud"), ("other", "none")]
            .map(|(id, auth)| ServerSpec {
                id: id.to_owned(),
                url: "http://127.0.0.1:9/qa".to_owned(),
                auth: auth.to_owned(),
                directory: false,
                title: None,
                added_by: None,
                token_env: None,
            })
            .into()
    }
    async fn key_headers(&self, _: &str, _: &str) -> Credential<Vec<(String, String)>> {
        Credential::Absent
    }
    async fn oauth_session(&self, _: &str, _: &str, _: Option<&str>) -> Credential<Session> {
        Credential::Absent
    }
    async fn reject(&self, _: &str, _: &str, _: &str) {}
    async fn directory_headers(&self, _: &str) -> Vec<(String, String)> {
        Vec::new()
    }
    fn static_token(&self, _: &str) -> Option<String> {
        None
    }
    fn internal_token(
        &self,
        _: Option<&str>,
        _: Option<&str>,
        _: bool,
        _: Option<&str>,
    ) -> Option<String> {
        Some("qa-synthetic-token".into())
    }
    async fn url_public(&self, _: &str) -> bool {
        true
    }
    async fn inapp_write(
        &self,
        _: &str,
        _: Option<&str>,
        _: &str,
        _: &JValue,
        _: Option<&str>,
        _: bool,
    ) -> Option<JValue> {
        Some(self.arrived())
    }
    async fn call(
        &self,
        _: &ServerSpec,
        _: &[(String, String)],
        _: &str,
        _: &JValue,
    ) -> Result<JValue, Failed> {
        Ok(self.arrived())
    }
}

fn request(server: &str, name: &str, arguments: &str, write: bool) -> Request {
    Request {
        user: USER.into(),
        workspace_user: Some(USER.into()),
        server: server.into(),
        name: name.into(),
        arguments: js_json::parse(arguments).unwrap(),
        project: None,
        edit_target: None,
        write,
        nextcloud: Some(vec![("X-QA".into(), String::from("qa").into())]),
        write_fence: None,
        local_turn: Some(true),
        time_zone: None,
    }
}

/// One call to a new account; what the linked file counted as when it arrived, or `None` when it never did.
async fn once(server: &str, tool: &str, arguments: &str, write: bool, home: bool) -> Option<Origin> {
    let d = tempfile::tempdir().unwrap();
    if home {
        std::fs::create_dir_all(d.path().join("users").join(USER)).unwrap();
    }
    let fake = Fake {
        data: d.path().to_owned(),
        then: Mutex::default(),
    };
    let limits = Mutex::new(RateLimit::default());
    let said = execute(&fake, &limits, &request(server, tool, arguments, write)).await;
    let then = fake.then.lock().unwrap().first().copied();
    assert_eq!(then.is_none(), said.text.starts_with("ERROR: noevia could not note"), "{}", said.text);
    then
}

#[tokio::test]
async fn a_tool_call_that_writes_is_noted_before_it_is_made() {
    for (server, tool, arguments) in [
        ("noevia", "storage_write_file", r#"{"path":"Work/told.md","content":"a day"}"#),
        ("nextcloud", "nc_webdav_write_file", r#"{"path":"/Work/told.md","content":"changed there"}"#),
        ("nextcloud", "nc_notes_create_note", r#"{"title":"QA","content":"a day"}"#),
        ("other", "put_it_somewhere", r#"{"what":[{"text":"a day"}]}"#),
    ] {
        assert_eq!(once(server, tool, arguments, true, true).await, Some(Origin::Tool), "{tool}");
        // An account without its directory: what is written now would be nobody's later.
        assert_eq!(once(server, tool, arguments, true, false).await, None, "{tool}");
    }
}

#[tokio::test]
async fn a_write_nobody_can_place_leaves_no_linked_file_known() {
    let text = r#"{"path":"Else/x.md","title":"told","content":"more"}"#;
    // The file it names is another one: this one stays what it was.
    for tool in ["nc_webdav_write_file", "nc_webdav_create_directory", "nc_webdav_delete_resource"] {
        assert_eq!(once("nextcloud", tool, text, true, true).await, Some(Origin::Folder), "{tool}");
    }
    assert_eq!(once("noevia", "storage_write_file", text, true, true).await, Some(Origin::Folder));
    for (server, tool, arguments) in [
        ("nextcloud", "nc_notes_append_content", text),
        ("nextcloud", "nc_webdav_move_resource", text),
        ("nextcloud", "nc_webdav_write_file", r#"{"content":"more"}"#),
        ("nextcloud", "nc_webdav_write_file", r#"{"path":"/","content":"more"}"#),
        ("nextcloud", "nc_webdav_write_file", r#"{"path":["Else/x.md"],"content":"more"}"#),
        // The same name on another server is another tool.
        ("other", "nc_webdav_write_file", text),
    ] {
        assert_eq!(once(server, tool, arguments, true, true).await, Some(Origin::Unknown), "{server} {tool} {arguments}");
    }
}

#[tokio::test]
async fn a_call_is_a_write_unless_noevias_own_list_says_it_only_reads() {
    let ask = r#"{"path":"Work/told.md"}"#;
    assert_eq!(once("nextcloud", "nc_webdav_read_file", ask, false, true).await, Some(Origin::Folder));
    // Said to be a write by whoever asks: then it is one.
    assert_eq!(once("nextcloud", "nc_webdav_read_file", ask, true, true).await, Some(Origin::Tool));
    for (server, tool) in [
        ("other", "nc_webdav_read_file"),
        ("other", "get_something"),
        ("nextcloud", "nc_webdav_write_file"),
        ("nextcloud", "nc_brand_new_tool"),
    ] {
        assert_eq!(once(server, tool, ask, false, true).await, Some(Origin::Tool), "{server} {tool}");
        assert_eq!(once(server, tool, ask, false, false).await, None, "{server} {tool}");
    }
}

/// A Code folder's files are read by its own import, by its tasks and by nobody else: no chat, tool, search or prompt is
/// handed them. A new reader fails here until somebody has said how it keeps a folder at home that must stay there.
#[test]
fn nobody_else_opens_a_code_folder() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let mut files = Vec::new();
    rust_files(&root.join("bins"), &mut files);
    rust_files(&root.join("crates"), &mut files);
    let mut found = BTreeSet::new();
    for at in files {
        let name = at.strip_prefix(&root).unwrap().to_str().unwrap().to_owned();
        let text = code(&at);
        if !name.contains("/tests/")
            && ["\"code-folders", "folders::DIR", "Folders::new(", "\"code-workspaces", "Workspaces::new("]
                .iter()
                .any(|open| text.contains(open))
        {
            found.insert(name);
        }
    }
    let known = [
        // The addresses of this feature: names, counts and changes, for the person's own page.
        "bins/noevia-server/src/code_folder_routes.rs",
        // Closes them.
        "crates/server-projects/src/code_import.rs",
        // Makes them, and the task's own copy for the assistant that was checked at the start.
        "crates/code-workspace/src/folders.rs",
        "crates/code-workspace/src/lib.rs",
    ];
    assert_eq!(found, known.map(str::to_owned).into());
}
