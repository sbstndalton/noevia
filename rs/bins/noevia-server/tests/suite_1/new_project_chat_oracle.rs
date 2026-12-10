//! port-10 (noevia-rs#681): a project turn with no chat id, prepared natively, writes its chat-list
//! entry as core's chat.cjs does (`saveChats(projectId, [{ id: chatId, title: 'New task', updatedAt:
//! Date.now(), preview: '' }])`). Live oracle: core's own projects.cjs store (getProject, saveChats,
//! chatIdsElsewhere, saveProjects) and chat-lists.cjs (mergeChats, readTombstones) at the checkout in
//! NOEVIA_CORE_CHECKOUT run each case over the same files; the projects.json core would write is
//! compared with the file `server_projects::chats::create_project_chat` writes. Where core's merge
//! leaves the new id out (or core throws, or there is no such project), the front must write nothing
//! (the turn then goes to core). MUST FAIL (never skip) when the checkout is missing.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use js_json::{wtf16, JValue};
use std::path::PathBuf;

const USER: &str = "11111111-2222-4333-8444-555555555555";
const ID: &str = "p-1700000000000-qa0001";
const NOW: i64 = 1_700_000_000_000;

fn core_checkout() -> PathBuf {
    let core = std::env::var_os("NOEVIA_CORE_CHECKOUT")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .expect("NOEVIA_CORE_CHECKOUT must point to a noevia-core checkout (oracle must not skip)");
    let pin = include_str!("../chat-prepare-native-oracle-core.ref").trim();
    if core.join(".git").exists() {
        let head = std::process::Command::new("git")
            .arg("-C")
            .arg(&core)
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("git rev-parse");
        assert_eq!(
            String::from_utf8_lossy(&head.stdout).trim(),
            pin,
            "NOEVIA_CORE_CHECKOUT must be at the oracle pin"
        );
    }
    for rel in [
        "server/chat.cjs",
        "server/projects.cjs",
        "server/chat-lists.cjs",
    ] {
        assert!(
            core.join(rel).is_file(),
            "NOEVIA_CORE_CHECKOUT={} is missing {rel}",
            core.display()
        );
    }
    core
}

const SCRIPT: &str = r#"
'use strict';
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const server = path.join(path.resolve(process.argv[1]), 'server');
const req = (m) => require(path.join(server, m));
// The chat.cjs lines this oracle reproduces (the new chat and its list entry); refuse on drift.
const chat = fs.readFileSync(path.join(server, 'chat.cjs'), 'utf8');
for (const line of [
  'let chatId = body.chatId || null;',
  'if (project && !chatId) {',
  "chatId = `p-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;",
  "saveChats(projectId, [{ id: chatId, title: 'New task', updatedAt: Date.now(), preview: '' }]);",
]) if (!chat.includes(line)) throw new Error('new-project-chat oracle: chat.cjs no longer holds: ' + line);
const { createProjectStore } = req('projects.cjs');
const cases = JSON.parse(process.argv[2]);
const out = [];
for (const c of cases) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'port10-oracle-'));
  if (c.tombstones !== null) fs.writeFileSync(path.join(dir, 'deleted-chats.json'), c.tombstones);
  const parsed = JSON.parse(c.projects);
  let free = [];
  if (c.free !== null) { try { const v = JSON.parse(c.free); free = Array.isArray(v) ? v : []; } catch { free = []; } }
  let saved = null;
  const ws = {
    revoked: false, userId: 'qa-user', dir,
    projects: Array.isArray(parsed.projects) ? parsed.projects : [], freeChats: free,
    saveProjects() { saved = JSON.parse(JSON.stringify({ projects: this.projects })); },
    saveFreeChats() { throw new Error('free list must not be saved'); },
  };
  const store = createProjectStore({
    fs, path, rag: {}, storageClient: {}, documentSources: {}, authService: {},
    currentWorkspace: () => ws, PROJECTS: ws.projects, FREE_CHATS: ws.freeChats,
    PROJECT_ROOT_FOLDER: 'QA', createProjectFolder: async () => 'QA',
  });
  let threw = false, found = false;
  try {
    // chat.cjs: `project` is getProject(projectId) at the turn's start; the chat is made only for one.
    const project = store.getProject(c.pid);
    found = !!project;
    if (project) store.saveChats(c.pid, [{ id: c.id, title: 'New task', updatedAt: c.now, preview: '' }]);
  } catch { threw = true; }
  const target = saved && saved.projects.find((p) => p && p.id === c.pid);
  const landed = !!(target && Array.isArray(target.chats) && target.chats.some((m) => m && m.id === c.id));
  out.push({ name: c.name, threw, found, landed, saved });
  fs.rmSync(dir, { recursive: true, force: true });
}
process.stdout.write(JSON.stringify(out));
"#;

struct Case {
    name: &'static str,
    pid: &'static str,
    projects: String,
    free: Option<String>,
    tombstones: Option<String>,
}

fn projects(list: &str) -> String {
    format!("{{\"projects\":{list}}}")
}

fn cases() -> Vec<Case> {
    let many: Vec<String> = (0..1000)
        .map(|i| {
            format!(
                "{{\"id\":\"qa-m{i}\",\"title\":\"QA\",\"updatedAt\":{}}}",
                1_800_000_000_000_i64 + i
            )
        })
        .collect();
    vec![
        Case { name: "empty_list", pid: "proj-qa", projects: projects(r#"[{"id":"proj-qa","name":"QA","chats":[],"instructionSkills":{}}]"#), free: None, tombstones: None },
        Case { name: "no_chats_key", pid: "proj-qa", projects: projects(r#"[{"id":"proj-qa","name":"QA"}]"#), free: None, tombstones: None },
        Case { name: "older_and_newer", pid: "proj-qa", projects: projects(r#"[{"id":"proj-qa","name":"QA","chats":[{"id":"qa-old","title":"QA old","updatedAt":5,"preview":"x","pinned":true},{"id":"qa-new","title":"QA new","updatedAt":1800000000000,"frame":{"kind":"search","tags":[],"links":[],"confirmed":true,"source":"user"}},"qa-bare",null]}]"#), free: None, tombstones: None },
        Case { name: "other_lists", pid: "proj-qa", projects: projects(r#"[{"id":"proj-b","name":"QA B","chats":[{"id":"qa-b1","updatedAt":3}]},{"id":"proj-qa","name":"QA","chats":[]}]"#), free: Some(r#"[{"id":"qa-f1","title":"QA free","updatedAt":2}]"#.into()), tombstones: Some(r#"["qa-gone",7]"#.into()) },
        Case { name: "heal_context_project", pid: "cowork-chat-context-qa", projects: projects(r#"[{"id":"cowork-chat-context-qa","routing":"manual","chats":[]}]"#), free: None, tombstones: None },
        Case { name: "skills_reconcile", pid: "proj-qa", projects: projects(r#"[{"id":"proj-qa","name":"QA","chats":[],"files":[{"name":"qa.md","content":"QA"}]},{"id":"proj-c","name":"QA C"}]"#), free: None, tombstones: None },
        Case { name: "tombstoned_id", pid: "proj-qa", projects: projects(r#"[{"id":"proj-qa","name":"QA","chats":[]}]"#), free: None, tombstones: Some(format!("[\"{ID}\"]")) },
        Case { name: "id_in_free_list", pid: "proj-qa", projects: projects(r#"[{"id":"proj-qa","name":"QA","chats":[]}]"#), free: Some(format!("[{{\"id\":\"{ID}\"}}]")), tombstones: None },
        Case { name: "id_in_other_project", pid: "proj-qa", projects: projects(&format!("[{{\"id\":\"proj-b\",\"chats\":[{{\"id\":\"{ID}\"}}]}},{{\"id\":\"proj-qa\",\"chats\":[]}}]")), free: None, tombstones: None },
        Case { name: "list_full_of_newer", pid: "proj-qa", projects: projects(&format!("[{{\"id\":\"proj-qa\",\"chats\":[{}]}}]", many.join(","))), free: None, tombstones: None },
        Case { name: "missing_project", pid: "proj-missing", projects: projects(r#"[{"id":"proj-qa","chats":[]}]"#), free: None, tombstones: None },
        Case { name: "null_before_project", pid: "proj-qa", projects: projects(r#"[null,{"id":"proj-qa","chats":[]}]"#), free: None, tombstones: None },
        Case { name: "chats_not_a_list", pid: "proj-qa", projects: projects(r#"[{"id":"proj-qa","chats":{"a":1}}]"#), free: None, tombstones: None },
    ]
}

#[test]
#[ignore = "live: needs node and NOEVIA_CORE_CHECKOUT (run with --ignored; fails if checkout missing)"]
fn live_core_new_project_chat_entry_parity_oracle() {
    let core = core_checkout();
    let cases = cases();
    let input = JValue::Arr(
        cases
            .iter()
            .map(|c| {
                let opt = |v: &Option<String>| v.clone().map_or(JValue::Null, JValue::Str);
                JValue::obj([
                    ("name", JValue::Str(c.name.into())),
                    ("pid", JValue::Str(c.pid.into())),
                    ("projects", JValue::Str(c.projects.clone())),
                    ("free", opt(&c.free)),
                    ("tombstones", opt(&c.tombstones)),
                    ("id", JValue::Str(ID.into())),
                    ("now", JValue::Num(NOW as f64)),
                ])
            })
            .collect(),
    );
    let output = std::process::Command::new("node")
        .arg("-e")
        .arg(SCRIPT)
        .arg(&core)
        .arg(wtf16::stringify(&input).unwrap())
        .stdin(std::process::Stdio::null())
        .output()
        .expect("node must run the new-project-chat oracle");
    assert!(
        output.status.success(),
        "node oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let parsed = wtf16::parse(&String::from_utf8(output.stdout).unwrap()).unwrap();
    let JValue::Arr(results) = parsed else {
        panic!("oracle output")
    };
    assert_eq!(results.len(), cases.len());
    let (mut written, mut refused) = (0, 0);
    for (c, r) in cases.iter().zip(&results) {
        assert_eq!(r.get("name").as_str(), Some(c.name));
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("users").join(USER);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("projects.json"), &c.projects).unwrap();
        if let Some(f) = &c.free {
            std::fs::write(dir.join("free-chats.json"), f).unwrap();
        }
        if let Some(t) = &c.tombstones {
            std::fs::write(dir.join("deleted-chats.json"), t).unwrap();
        }
        let got = server_projects::chats::create_project_chat(
            server_projects::Ctx {
                data_dir: root.path(),
                user_id: USER,
                switch: server_store::RustProjects::owned(),
                now_ms: NOW,
            },
            c.pid,
            ID,
        );
        let after = std::fs::read_to_string(dir.join("projects.json")).unwrap();
        if r.get("landed").as_bool() == Some(true) {
            assert_eq!(
                got,
                Ok(()),
                "{}: core made the chat, the front refused",
                c.name
            );
            let ours = wtf16::parse(&after).unwrap();
            assert_eq!(
                &ours,
                r.get("saved"),
                "{}: projects.json differs from core's",
                c.name
            );
            written += 1;
        } else {
            assert!(
                got.is_err(),
                "{}: core did not make the chat, the front did",
                c.name
            );
            assert_eq!(
                after, c.projects,
                "{}: a refused save must write nothing",
                c.name
            );
            refused += 1;
        }
    }
    assert!(
        written >= 6 && refused >= 5,
        "coverage: {written} written, {refused} refused"
    );
}

#[test]
fn new_chat_ids_have_cores_shape_and_differ() {
    let a = server_projects::chats::new_project_chat_id(NOW);
    let b = server_projects::chats::new_project_chat_id(NOW);
    for id in [&a, &b] {
        let rest = id.strip_prefix("p-1700000000000-").unwrap();
        assert_eq!(rest.len(), 6);
        assert!(rest
            .bytes()
            .all(|x| x.is_ascii_digit() || x.is_ascii_lowercase()));
    }
    assert_ne!(a, b);
}
