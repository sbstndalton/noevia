//! A person's own Code folders (`NOEVIA_CODE_FOLDERS=1`) through the whole front: what goes in, what never does, who may,
//! where a task may take it. Made-up files; the marked text stands for the Diary.
use super::*;

const MARK: &str = "QA-MARK-of-a-made-up-diary";
const ON: (&str, &str) = ("NOEVIA_CODE_FOLDERS", "1");
const MODES: (&str, &str) = ("NOEVIA_FEATURE_ROUTING_MODES", "true");
/// The assistant's engine is somewhere else.
const AWAY: (&str, &str) = ("CODE_ENGINE_URL", "https://engine.qa-away.example/v1");

fn opts(env: &'static [(&'static str, &'static str)]) -> Opts {
    Opts {
        env,
        ..Opts::default()
    }
}

fn file(name: &str, source: &str, text: &str) -> Value {
    let mut f = json!({"name": name, "content": text});
    if !source.is_empty() {
        f["source"] = json!(source);
    }
    f
}

impl Rig {
    fn home(&self, user: &str) -> PathBuf {
        self.data.join("users").join(user)
    }

    /// Gives the user's project these files, and what `more` says of it.
    fn project(&self, user: &str, files: Value, more: &Value) {
        let at = self.home(user).join("projects.json");
        let mut all: Value = serde_json::from_str(&std::fs::read_to_string(&at).unwrap()).unwrap();
        let p = &mut all["projects"][0];
        p["files"] = files;
        for (k, v) in more.as_object().unwrap() {
            p[k] = v.clone();
        }
        std::fs::write(at, all.to_string()).unwrap();
    }

    fn diary_at(&self, user: &str, folder: &str) {
        Connection::open(server_store::db_path(&self.data)).unwrap()
            .execute(
                "INSERT OR REPLACE INTO storage_connections(user_id,kind,base_url,bucket,region,username,secret,corpus_root,updated_at) VALUES(?1,'webdav','http://127.0.0.1:9/dav','','','u','p',?2,1)",
                [user, folder],
            )
            .unwrap();
    }

    /// A chat of the user's touched the Diary once; it is in no list any more.
    fn touched(&self, user: &str) {
        let marks = self.home(user).join("diary-touched");
        std::fs::create_dir_all(&marks).unwrap();
        std::fs::write(marks.join("0".repeat(64)), "").unwrap();
    }

    fn mode(&self, user: &str, mode: &str) {
        let text = json!({"mode": mode}).to_string();
        std::fs::write(self.home(user).join("routing-mode.json"), text).unwrap();
    }

    async fn preview(&self) -> Value {
        self.preview_with(json!([])).await
    }

    /// With the files he says are his.
    async fn preview_with(&self, mine: Value) -> Value {
        let ask = json!({"projectId": PROJECT, "mine": mine});
        let (status, v) = self
            .call(OWNER, "POST", "/api/code/folders/preview", Some(ask))
            .await;
        assert_eq!(status, 200, "{v}");
        v
    }

    async fn make(&self, body: Value) -> (u16, Value) {
        self.call(OWNER, "POST", "/api/code/folders", Some(body))
            .await
    }

    /// Brings the project in and gives the folder's id.
    async fn bring_in(&self, cloud_ok: bool) -> String {
        let shown = self.preview().await;
        assert_eq!(shown["allowed"], true, "{shown}");
        let ask = json!({"projectId": PROJECT, "name": "Garden", "token": shown["token"], "cloudOk": cloud_ok});
        let (status, v) = self.make(ask).await;
        assert_eq!(status, 201, "{v}");
        v["folder"]["id"].as_str().unwrap().to_owned()
    }

    async fn begin(&self, user: &str, folder: &str) -> (u16, Value) {
        let ask = json!({"folder": folder, "prompt": "QA: greet."});
        self.call(user, "POST", "/api/code/tasks", Some(ask)).await
    }

    async fn task_until(&self, task: &str, done: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + DEADLINE;
        loop {
            let (status, v) = self
                .call(OWNER, "GET", &format!("/api/code/tasks/{task}"), None)
                .await;
            if status == 200 && done(&v) {
                return v;
            }
            assert!(Instant::now() < deadline, "never came; last {status} {v}");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn folder(&self, id: &str) -> Value {
        let (status, v) = self.call(OWNER, "GET", "/api/code/folders", None).await;
        assert_eq!(status, 200, "{v}");
        let all = v["folders"].as_array().unwrap();
        all.iter()
            .find(|f| f["id"] == id)
            .cloned()
            .unwrap_or(Value::Null)
    }
}

/// Every byte of every file below `dir`, and of every object of a repository there.
fn everything(dir: &Path) -> Vec<u8> {
    let mut all = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let at = entry.path();
        if !entry.file_type().unwrap().is_dir() {
            all.extend(std::fs::read(&at).unwrap_or_default());
            continue;
        }
        if at.ends_with("objects") {
            let out = Command::new("git")
                .args(["cat-file", "--batch", "--batch-all-objects"])
                .env("GIT_DIR", dir)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .output()
                .unwrap();
            assert!(out.status.success() && !out.stdout.is_empty());
            all.extend(out.stdout);
        }
        all.extend(everything(&at));
    }
    all
}

fn holds(all: &[u8], text: &str) -> bool {
    all.windows(text.len()).any(|w| w == text.as_bytes())
}

fn garden() -> Value {
    json!([
        file("src/qa.js", "", "console.log('QA');\n"),
        file("Work/plan.md", "Work", "beds"),
    ])
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn off_the_addresses_are_not_there() {
    not_there(&[]).await;
    // On, but core would write project files itself, or is told to.
    not_there(&[ON, ("NOEVIA_RUST_PROJECT_WRITE", "0")]).await;
    not_there(&[ON, ("NOEVIA_RUST_PROJECT_WRITE", "")]).await;
    not_there(&[ON, ("NOEVIA_RUST_PROJECTS", "0")]).await;
}

async fn not_there(env: &'static [(&'static str, &'static str)]) {
    within(async {
        let r = rig(opts(env)).await;
        for (m, p) in [
            ("GET", "/api/code/folders"),
            ("POST", "/api/code/folders"),
            ("POST", "/api/code/folders/preview"),
            ("POST", "/api/code/tasks"),
        ] {
            let (_, v) = r
                .call(
                    OWNER,
                    m,
                    p,
                    Some(json!({"folder": "qa-repo", "prompt": "QA"})),
                )
                .await;
            // As any address the front doesn't know: core's to refuse.
            assert_eq!(v["relayed"], p, "{m} {p}");
        }
        assert_eq!(r.sandbox.lock().unwrap().prompts, 0);
        assert!(!r.home(OWNER).join("code-folders").exists());
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_project_becomes_a_folder_a_task_works_in_and_the_diary_is_nowhere_in_it() {
    within(async {
        let r = rig(opts(&[ON])).await;
        r.diary_at(OWNER, "Life/Journal");
        let diary = [
            file("Life/Journal/day.md", "Life", MARK),
            file("Life/Journal/other.md", "Life/Journal", MARK),
            file("diary/loose.md", "", MARK),
            file("notes/%64iary/coded.md", "", MARK),
            file("cowork-diary-extras/x.md", "", MARK),
        ];
        let mut files = garden().as_array().unwrap().clone();
        files.extend(diary.iter().cloned());
        files.push(file(".git/config", "", "x"));
        r.project(OWNER, json!(files), &json!({
            "goal": MARK, "instructions": MARK, "memories": [{"text": MARK}], "sharedContext": {"code": true},
        }));
        let shown = r.preview().await;
        assert_eq!((&shown["files"], &shown["bytes"]), (&json!(2), &json!(23)), "{shown}");
        assert_eq!(shown["leftOut"], json!([
            {"reason": "protected", "count": 5, "names": []},
            {"reason": "git", "count": 1, "names": [".git/config"]},
        ]));
        assert_eq!(shown["goesTo"]["kind"], "local");
        assert!(!r.home(OWNER).join("code-folders").exists(), "a preview makes nothing");
        let id = r.bring_in(false).await;

        let (status, started) = r.begin(OWNER, &id).await;
        assert_eq!(status, 202, "{started}");
        assert!(started.get("workspace").is_none(), "no path of this machine");
        let task = started["taskId"].as_str().unwrap().to_owned();
        let done = r.task_until(&task, |v| v["status"] == "completed" || v["status"] == "failed").await;
        assert_eq!(done["status"], "completed", "{done}");
        assert_eq!(done["folder"], json!({"id": id, "name": "Garden"}));
        let (status, change) = r.call(OWNER, "GET", &format!("/api/code/tasks/{task}/changes"), None).await;
        assert_eq!((status, &change["files"][0]["path"]), (200, &json!("src/qa.js")), "{change}");
        let row = r.folder(&id).await;
        assert_eq!((&row["unaccepted"], &row["running"], &row["closed"]), (&json!(1), &json!(false), &Value::Null));
        assert_eq!(row["project"], json!({"id": PROJECT, "name": "QA project"}));
        let (_, tasks) = r.call(OWNER, "GET", "/api/code/tasks", None).await;
        assert_eq!(tasks["tasks"][0]["folder"]["id"], json!(id));
        assert_eq!(tasks["tasks"][0]["projectId"], Value::Null);

        // The marked text: not in the folder with all its objects, not in the task's tree or journal, not in what the
        // agent was told, not in an answer.
        let (cleans, heard) = {
            let s = r.sandbox.lock().unwrap();
            (s.cleans, s.heard.clone())
        };
        assert_eq!(cleans, 1, "a sandbox of its own");
        assert!(heard.contains("QA: greet.") && !heard.contains(MARK));
        let folder = everything(&r.home(OWNER).join("code-folders"));
        assert!(holds(&folder, "beds") && !holds(&folder, MARK));
        for kept in ["jobs", "code-workspaces"] {
            let dir = r.home(OWNER).join(kept);
            assert!(!dir.exists() || !holds(&everything(&dir), MARK), "{kept}");
        }
        assert!(![&shown, &started, &done, &change, &tasks].iter().any(|v| v.to_string().contains(MARK)));
        r.quiet().await;
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_a_chat_wrote_and_what_nobody_can_say_stay_out() {
    within(async {
        let r = rig(opts(&[ON])).await;
        r.diary_at(OWNER, "Life/Journal");
        r.project(OWNER, garden(), &json!({}));
        let files = |v: &Value| v["files"].as_u64().unwrap();
        assert_eq!(files(&r.preview().await), 2);
        // Old files without an origin, once a chat is gone: only the copy of a linked folder is known.
        std::fs::write(r.home(OWNER).join("deleted-chats.json"), r#"["qa-gone"]"#).unwrap();
        let v = r.preview().await;
        assert_eq!(
            (files(&v), &v["leftOut"][0]),
            (1, &json!({"reason": "origin", "count": 1, "names": []}))
        );
        // The same when that list can't be read.
        std::fs::write(r.home(OWNER).join("deleted-chats.json"), "{").unwrap();
        assert_eq!(files(&r.preview().await), 1);
        std::fs::remove_file(r.home(OWNER).join("deleted-chats.json")).unwrap();
        assert_eq!(files(&r.preview().await), 2);
        // The mark of a chat that is in no list any more, and marks that can't be read.
        let marks = r.home(OWNER).join("diary-touched");
        std::fs::create_dir(&marks).unwrap();
        assert_eq!(files(&r.preview().await), 2, "no mark in it");
        std::fs::write(marks.join("0".repeat(64)), "").unwrap();
        let v = r.preview().await;
        assert_eq!((files(&v), &v["leftOut"][0]["reason"]), (1, &json!("origin")));
        std::fs::remove_dir_all(&marks).unwrap();
        std::fs::write(&marks, "").unwrap();
        assert_eq!(files(&r.preview().await), 1);
        std::fs::remove_file(&marks).unwrap();
        assert_eq!(files(&r.preview().await), 2);
        // Without storage, and with one that can't be told apart, no copy goes in.
        let db = Connection::open(server_store::db_path(&r.data)).unwrap();
        for change in [
            "UPDATE storage_connections SET corpus_root=''",
            "UPDATE storage_connections SET kind='s3'",
            "DELETE FROM storage_connections",
        ] {
            db.execute(change, []).unwrap();
            let v = r.preview().await;
            assert_eq!(
                (files(&v), &v["leftOut"][0]["reason"]),
                (1, &json!("protected")),
                "{change}"
            );
        }
        // Projects the app keeps for itself, and one that isn't his, are the same.
        for id in [
            "cowork-diary-extras",
            "cowork-chat-context-qa",
            "specialist-qa",
            "diary-qa",
            "nobody",
        ] {
            if id != "nobody" {
                r.project(OWNER, garden(), &json!({"id": id}));
            }
            let (status, v) = r
                .call(
                    OWNER,
                    "POST",
                    "/api/code/folders/preview",
                    Some(json!({"projectId": id})),
                )
                .await;
            assert_eq!((status, &v["code"]), (404, &json!("gone")), "{id}");
        }
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_import_takes_only_what_was_shown_and_only_once() {
    within(async {
        let r = rig(opts(&[ON])).await;
        r.diary_at(OWNER, "Life/Journal");
        r.project(OWNER, garden(), &json!({}));
        let token = r.preview().await["token"].clone();
        let ask =
            |name: &str, token: &Value| json!({"projectId": PROJECT, "name": name, "token": token});
        let code =
            |(status, v): (u16, Value)| (status, v["code"].as_str().unwrap_or("").to_owned());
        for bad in [
            json!(null),
            json!(""),
            json!("9999999999999.00"),
            json!(token.as_str().unwrap().replacen('1', "2", 1)),
        ] {
            assert_eq!(
                code(r.make(ask("Garden", &bad)).await),
                (409, "preview_changed".into()),
                "{bad}"
            );
        }
        for name in ["", "a/b", "a\nb"] {
            assert_eq!(code(r.make(ask(name, &token)).await), (400, "name".into()));
        }
        // A file changed in between.
        r.project(
            OWNER,
            json!([
                file("src/qa.js", "", "other"),
                file("Work/plan.md", "Work", "beds")
            ]),
            &json!({}),
        );
        assert_eq!(
            code(r.make(ask("Garden", &token)).await),
            (409, "preview_changed".into())
        );
        // Another account's preview is not his.
        r.project(OTHER, garden(), &json!({}));
        r.diary_at(OTHER, "Life/Journal");
        r.project(OWNER, garden(), &json!({}));
        let (status, v) = r
            .call(
                OTHER,
                "POST",
                "/api/code/folders",
                Some(ask("Garden", &token)),
            )
            .await;
        assert_eq!(code((status, v)), (409, "preview_changed".into()));
        assert!(
            !r.home(OWNER).join("code-folders").exists()
                || everything(&r.home(OWNER).join("code-folders")).is_empty()
        );
        assert_eq!(r.make(ask("Garden", &token)).await.0, 201);
        assert_eq!(
            code(r.make(ask("Again", &token)).await),
            (409, "already_imported".into())
        );
        let again = r.preview().await;
        assert_eq!(again["code"], "already_imported");
        assert!(!r.folder(again["folder"].as_str().unwrap()).await.is_null());
        assert_eq!(
            code(r.make(json!({"name": "garden", "empty": true})).await),
            (409, "name_taken".into())
        );
        let (status, v) = r.make(json!({"name": "Notes tool", "empty": true})).await;
        assert_eq!(
            (status, &v["folder"]["kind"], &v["folder"]["files"]),
            (201, &json!("empty"), &json!(0))
        );
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn folders_and_their_tasks_are_the_accounts_own_and_only_from_the_app() {
    within(async {
        let r = rig(opts(&[
            ON,
            ("UI_AUTH_TOKEN", "qa-shared-token-0123456789abcdef"),
            ("LEGACY_AUTH_COMPAT", "true"),
        ]))
        .await;
        r.diary_at(OWNER, "Life/Journal");
        r.project(OWNER, garden(), &json!({}));
        let id = r.bring_in(false).await;
        *r.agent.lock().unwrap() = Agent::Ask;
        let (_, started) = r.begin(OWNER, &id).await;
        let task = started["taskId"].as_str().unwrap().to_owned();
        let card = r.task_until(&task, |v| v["approval"].is_object()).await["approval"].clone();
        let at = |tail: &str| format!("/api/code/tasks/{task}{tail}");
        let yes = json!({"decision": "approve", "approvalId": card["id"]});
        // Another administrator: none of it is there. A member: none of it is theirs to ask.
        for (user, want) in [(OTHER, 404), (MEMBER, 403)] {
            assert_eq!(r.begin(user, &id).await.0, want);
            for (m, p, body) in [
                ("GET", at(""), None),
                ("GET", at("/changes"), None),
                ("POST", at("/approve"), Some(yes.clone())),
                ("POST", at("/cancel"), Some(json!({}))),
            ] {
                assert_eq!(r.call(user, m, &p, body).await.0, want, "{m} {p}");
            }
        }
        let (_, v) = r.call(OTHER, "GET", "/api/code/folders", None).await;
        assert!(!v.to_string().contains(&id) && !v.to_string().contains("Garden"));
        // Nobody else's task starts beside it, and the refusal doesn't say whose it is.
        let (status, v) = r.begin(OTHER, "qa-repo").await;
        assert_eq!((status, &v["code"]), (409, &json!("busy_elsewhere")), "{v}");
        let (status, v) = r.begin(OWNER, &id).await;
        assert_eq!((status, &v["code"]), (409, &json!("busy")), "{v}");
        // The shared token acts as an administrator elsewhere; here it is nobody.
        let shared = "Authorization: Bearer qa-shared-token-0123456789abcdef\r\n";
        let (status, v) = r
            .call_guarded("nobody", "GET", "/api/code/folders", None, shared)
            .await;
        assert_eq!(status, 403, "{v}");
        let (status, _) = r
            .call_guarded(OWNER, "POST", &at("/cancel"), Some(json!({})), "")
            .await;
        assert_eq!(status, 403, "without the page's own token");
        assert_eq!(
            r.call(OWNER, "POST", &at("/cancel"), Some(json!({})))
                .await
                .0,
            200
        );
        r.task_until(&task, |v| v["status"] == "cancelled").await;
        r.quiet().await;
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_assistant_outside_needs_the_rule_and_his_yes_again_at_every_start() {
    within(async {
        let r = rig(opts(&[ON, MODES, AWAY])).await;
        r.diary_at(OWNER, "Life/Journal");
        r.project(OWNER, garden(), &json!({}));
        let refused = |(status, v): (u16, Value), code: &str| {
            assert_eq!((status, v["code"].as_str()), (409, Some(code)), "{v}");
        };
        // No mode, "local", and one nobody can read all mean it stays here.
        for mode in [None, Some("local"), Some("nonsense")] {
            if let Some(m) = mode {
                r.mode(OWNER, m);
            }
            let v = r.preview().await;
            assert_eq!(
                (&v["goesTo"]["kind"], &v["code"], &v["token"]),
                (&json!("cloud"), &json!("local_only"), &Value::Null),
                "{mode:?}"
            );
        }
        r.mode(OWNER, "hybrid");
        r.project(OWNER, garden(), &json!({"routingMode": {"mode": "local"}}));
        assert_eq!(
            r.preview().await["code"],
            "local_only",
            "the project's own rule comes first"
        );
        r.project(OWNER, garden(), &json!({"routingMode": null}));
        let token = r.preview().await["token"].clone();
        let ask = json!({"projectId": PROJECT, "name": "Garden", "token": token});
        refused(r.make(ask).await, "cloud_needs_yes");
        let id = r.bring_in(true).await;

        // The rule changed after the import, or the assistant did.
        r.mode(OWNER, "local");
        refused(r.begin(OWNER, &id).await, "local_only");
        r.mode(OWNER, "cloud");
        let facts = r
            .home(OWNER)
            .join("code-folders")
            .join(&id)
            .join("folder.json");
        let text = std::fs::read_to_string(&facts).unwrap();
        let mut other: Value = serde_json::from_str(&text).unwrap();
        other["cloudFor"] = json!("0".repeat(64));
        std::fs::write(&facts, other.to_string()).unwrap();
        refused(r.begin(OWNER, &id).await, "cloud_needs_yes");
        assert_eq!(r.sandbox.lock().unwrap().cleans, 0, "no agent was started");
        std::fs::write(&facts, text).unwrap();
        let (status, v) = r.begin(OWNER, &id).await;
        assert_eq!(status, 202, "{v}");
        r.task_until(v["taskId"].as_str().unwrap(), |v| {
            v["status"] == "completed"
        })
        .await;
        r.quiet().await;
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn work_that_stays_here_gets_no_way_to_other_machines() {
    within(async {
        let r = rig(opts(&[ON])).await;
        r.diary_at(OWNER, "Life/Journal");
        r.project(OWNER, garden(), &json!({}));
        let id = r.bring_in(false).await;
        for way in ["network", "install_dependency", "git_push"] {
            let ask =
                json!({"folder": id, "prompt": "QA", "capabilities": ["read_repository", way]});
            let (status, v) = r.call(OWNER, "POST", "/api/code/tasks", Some(ask)).await;
            assert_eq!((status, &v["code"]), (409, &json!("local_only")), "{way}");
        }
        let ask = json!({"folder": id, "prompt": "QA", "promptPreparation": "planner"});
        let (status, v) = r.call(OWNER, "POST", "/api/code/tasks", Some(ask)).await;
        assert_eq!((status, &v["code"]), (409, &json!("planner_unavailable")));
        assert_eq!(r.sandbox.lock().unwrap().cleans, 0);
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_with_a_file_that_becomes_the_diarys_closes_and_its_task_stops() {
    within(async {
        let r = rig(opts(&[ON])).await;
        r.diary_at(OWNER, "Life/Journal");
        r.project(OWNER, garden(), &json!({}));
        let id = r.bring_in(false).await;
        *r.agent.lock().unwrap() = Agent::Ask;
        let (_, started) = r.begin(OWNER, &id).await;
        let task = started["taskId"].as_str().unwrap().to_owned();
        r.task_until(&task, |v| v["approval"].is_object()).await;

        r.diary_at(OWNER, "Work");
        // At once, before anything has been told of the change.
        assert_eq!(r.folder(&id).await["closed"], "protected");
        for p in [
            format!("/api/code/tasks/{task}"),
            format!("/api/code/tasks/{task}/changes"),
        ] {
            let (status, v) = r.call(OWNER, "GET", &p, None).await;
            assert_eq!((status, &v["code"]), (409, &json!("protected")), "{p}");
        }
        // The same clean-up as after a change of the Diary's folder.
        noevia_server::source_startup::run(&r.app).await;
        let deadline = Instant::now() + DEADLINE;
        while !r
            .journal(&task)
            .iter()
            .any(|e| e["type"] == "job.cancelled")
        {
            assert!(Instant::now() < deadline, "its task went on");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        r.quiet().await;
        // For good: its history holds the text, wherever the Diary goes next.
        r.diary_at(OWNER, "Life/Journal");
        let (status, v) = r.begin(OWNER, &id).await;
        assert_eq!((status, &v["code"]), (409, &json!("protected")));
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_task_in_a_repository_of_the_operator_needs_no_project() {
    within(async {
        let r = rig(opts(&[ON])).await;
        let (status, v) = r.begin(OWNER, "qa-repo").await;
        assert_eq!(status, 202, "{v}");
        let done = r
            .task_until(v["taskId"].as_str().unwrap(), |v| {
                v["status"] == "completed"
            })
            .await;
        assert_eq!(done["folder"], json!({"id": "qa-repo", "name": "qa-repo"}));
        for none in ["nope", "f_0123456789abcdef0123456789abcdef", "../qa-repo"] {
            let (status, v) = r.begin(OWNER, none).await;
            assert!(status == 400 || status == 404, "{none}: {status} {v}");
        }
        r.quiet().await;
    })
    .await;
}

/// Another assistant outside the house: the folder isn't dead for him, his yes is for one alone, and it ends when another
/// one is seen there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn his_yes_is_for_this_folder_and_this_assistant_alone() {
    within(async {
        let r = rig(opts(&[ON, MODES, AWAY])).await;
        r.diary_at(OWNER, "Life/Journal");
        r.project(OWNER, garden(), &json!({}));
        r.mode(OWNER, "hybrid");
        let id = r.bring_in(true).await;
        let (status, v) = r.make(json!({"name": "Notes tool", "empty": true})).await;
        assert_eq!(status, 201, "{v}");
        let second = v["folder"]["id"].as_str().unwrap().to_owned();
        let at = |id: &str| format!("/api/code/folders/{id}/assistant");
        let yes = |to: &Value| Some(json!({"assistant": to, "cloudOk": true}));
        let code = |(status, v): (u16, Value)| (status, v["code"].as_str().unwrap_or("").to_owned());
        let machine = |on: bool| {
            let db = Connection::open(server_store::db_path(&r.data)).unwrap();
            if on {
                db.execute("INSERT OR REPLACE INTO settings(key,value) VALUES('inference:machines',?1)", [r#"{"version":1,"machines":[{"id":"qa-m","name":"QA other","address":"http://qa-other.invalid"}],"assignments":{"chatCode":{"machine":"qa-m","port":8080,"model":"qa-code"}}}"#]).unwrap();
            } else {
                db.execute("DELETE FROM settings WHERE key='inference:machines'", []).unwrap();
            }
        };
        let (status, first) = r.call(OWNER, "GET", &at(&id), None).await;
        assert_eq!((status, &first["goesTo"]["kind"], &first["agreed"], &first["allowed"]), (200, &json!("cloud"), &json!(true), &json!(true)), "{first}");
        // The yes at the import was for that folder alone.
        let (_, v) = r.call(OWNER, "GET", &at(&second), None).await;
        assert_eq!((&v["assistant"], &v["agreed"]), (&first["assistant"], &json!(false)));
        assert_eq!(code(r.begin(OWNER, &second).await), (409, "cloud_needs_yes".into()));

        // Another one: another name for it, and the old yes is over.
        machine(true);
        let (_, other) = r.call(OWNER, "GET", &at(&id), None).await;
        assert_eq!((&other["agreed"], &other["goesTo"]["assistants"]), (&json!(false), &json!(["QA other"])), "{other}");
        assert_ne!(other["assistant"], first["assistant"]);
        // A yes to what was shown before is none to this one.
        assert_eq!(code(r.call(OWNER, "POST", &at(&id), yes(&first["assistant"])).await), (409, "assistant_changed".into()));
        machine(false);
        assert_eq!(code(r.begin(OWNER, &id).await), (409, "cloud_needs_yes".into()), "the first is back, his yes is not");

        // Only his own word, whole, and for one who may.
        for bad in [json!({}), json!({"assistant": first["assistant"]}), json!({"assistant": first["assistant"], "cloudOk": "yes"}), json!({"cloudOk": true})] {
            assert_eq!(code(r.call(OWNER, "POST", &at(&id), Some(bad)).await), (400, "invalid".into()));
        }
        assert_eq!(r.call(OTHER, "POST", &at(&id), yes(&first["assistant"])).await.0, 404);
        assert_eq!(r.call(MEMBER, "POST", &at(&id), yes(&first["assistant"])).await.0, 403);
        let (status, _) = r.call_guarded(OWNER, "POST", &at(&id), yes(&first["assistant"]), "").await;
        assert_eq!(status, 403, "without the page's own token");
        r.mode(OWNER, "local");
        assert_eq!(code(r.call(OWNER, "POST", &at(&id), yes(&first["assistant"])).await), (409, "local_only".into()));
        r.mode(OWNER, "hybrid");
        r.diary_at(OWNER, "Work");
        assert_eq!(code(r.call(OWNER, "POST", &at(&id), yes(&first["assistant"])).await), (409, "protected".into()));
        r.diary_at(OWNER, "Life/Journal");
        assert_eq!(code(r.begin(OWNER, &id).await), (409, "cloud_needs_yes".into()), "none of these counted");

        let got = r.call(OWNER, "POST", &at(&id), yes(&first["assistant"])).await;
        assert_eq!(got, (200, json!({"ok": true})));
        let (status, v) = r.begin(OWNER, &id).await;
        assert_eq!(status, 202, "{v}");
        r.task_until(v["taskId"].as_str().unwrap(), |v| v["status"] == "completed").await;
        assert_eq!(code(r.begin(OWNER, &second).await), (409, "cloud_needs_yes".into()), "the other folder still waits for one");
        r.quiet().await;
    })
    .await;
}

/// A file nothing says the origin of goes in on his word, and from then on nothing takes the folder out of the house: no
/// model or assistant elsewhere, no site, no yes, no second import, nor the file's leaving the project.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn his_word_takes_a_file_along_and_the_folder_stays_home_for_good() {
    within(async {
        let r = rig(opts(&[ON, MODES])).await;
        r.diary_at(OWNER, "Life/Journal");
        r.mode(OWNER, "cloud");
        r.touched(OWNER);
        let home = r.home(OWNER);
        server_projects::origins::tool(&home, PROJECT, "told.md", Some("told")).unwrap();
        let mut files = garden().as_array().unwrap().clone();
        files.push(file("told.md", "", "told"));
        files.push(file("Life/Journal/day.md", "Life", MARK));
        r.project(OWNER, json!(files), &json!({}));
        let shown = r.preview().await;
        assert_eq!((&shown["files"], &shown["staysHome"]), (&json!(1), &json!(false)));
        let asked = shown["unsure"].as_array().unwrap();
        assert_eq!(asked.len(), 1, "{shown}");
        let one = &asked[0];
        assert_eq!((&one["name"], &one["taken"]), (&json!("src/qa.js"), &json!(false)));
        // Only counted, never named.
        assert_eq!(shown["leftOut"], json!([
            {"reason": "protected", "count": 1, "names": []},
            {"reason": "origin", "count": 1, "names": []},
            {"reason": "tool", "count": 1, "names": []},
        ]));
        for bad in [json!("all"), json!([1]), json!([{"name": "src/qa.js"}]), json!([{"fingerprint": one["fingerprint"]}])] {
            let ask = json!({"projectId": PROJECT, "mine": bad});
            let (status, v) = r.call(OWNER, "POST", "/api/code/folders/preview", Some(ask)).await;
            assert_eq!((status, &v["code"]), (400, &json!("invalid")));
        }

        let mine = json!([{"name": one["name"], "fingerprint": one["fingerprint"]}]);
        let with = r.preview_with(mine.clone()).await;
        assert_eq!((&with["files"], &with["staysHome"], &with["unsure"][0]["taken"]), (&json!(2), &json!(true), &json!(true)));
        let ask = |token: &Value, mine: &Value| json!({"projectId": PROJECT, "name": "Garden", "token": token, "mine": mine, "cloudOk": true});
        let code = |(status, v): (u16, Value)| (status, v["code"].as_str().unwrap_or("").to_owned());
        // His word and the token belong together, and both to this content.
        assert_eq!(code(r.make(ask(&with["token"], &json!([]))).await), (409, "preview_changed".into()));
        assert_eq!(code(r.make(ask(&shown["token"], &mine)).await), (409, "preview_changed".into()));
        let mut changed = files.clone();
        changed[0] = file("src/qa.js", "", "other");
        r.project(OWNER, json!(changed), &json!({}));
        assert_eq!(code(r.make(ask(&with["token"], &mine)).await), (409, "preview_changed".into()));
        let again = r.preview_with(mine.clone()).await;
        assert_eq!((&again["files"], &again["unsure"][0]["taken"]), (&json!(1), &json!(false)), "asked again");
        r.project(OWNER, json!(files), &json!({}));

        let (status, v) = r.make(ask(&with["token"], &mine)).await;
        assert_eq!((status, &v["folder"]["staysHome"]), (201, &json!(true)), "{v}");
        let id = v["folder"]["id"].as_str().unwrap().to_owned();
        let facts = home.join("code-folders").join(&id).join("folder.json");
        let kept: Value = serde_json::from_str(&std::fs::read_to_string(&facts).unwrap()).unwrap();
        assert_eq!(kept["staysHome"], true, "kept by the server");

        // Sites and the network, though the mode would allow them, and whatever the page says.
        for way in ["network", "install_dependency", "git_push"] {
            let ask = json!({"folder": id, "prompt": "QA", "capabilities": ["read_repository", way], "staysHome": false, "cloudOk": true});
            assert_eq!(code(r.call(OWNER, "POST", "/api/code/tasks", Some(ask)).await), (409, "local_only".into()), "{way}");
        }
        for sites in [json!(["qa.example"]), json!("qa.example")] {
            let ask = json!({"folder": id, "prompt": "QA", "domains": sites});
            assert_eq!(code(r.call(OWNER, "POST", "/api/code/tasks", Some(ask)).await), (409, "local_only".into()), "sites by name alone");
        }
        // Another account, and a second import.
        assert_eq!(r.begin(OTHER, &id).await.0, 404);
        assert_eq!(r.preview().await["code"], "already_imported");
        assert_eq!(code(r.make(ask(&with["token"], &json!([]))).await), (409, "already_imported".into()));
        // The file leaves the project: the folder's history has it all the same.
        r.project(OWNER, json!(&files[1..]), &json!({}));
        assert_eq!(r.folder(&id).await["staysHome"], true);
        // A task at home works. Its assistant is given no tool server, so it can hand the files to none.
        let (status, v) = r.begin(OWNER, &id).await;
        assert_eq!(status, 202, "{v}");
        r.task_until(v["taskId"].as_str().unwrap(), |v| v["status"] == "completed").await;
        {
            let s = r.sandbox.lock().unwrap();
            assert_eq!((s.heard.matches("mcpServers").count(), s.heard.matches("\"mcpServers\":[]").count()), (1, 1));
            assert!(s.heard.contains("QA: greet."));
        }
        r.quiet().await;
        // Taken out and brought in again: asked again, nothing is remembered.
        r.project(OWNER, json!(files), &json!({}));
        std::fs::rename(home.join("code-folders").join(&id), home.join("code-folders").join(format!(".out-{id}"))).unwrap();
        let again = r.preview().await;
        assert_eq!((&again["files"], &again["unsure"][0]["taken"], &again["staysHome"]), (&json!(1), &json!(false), &json!(false)));
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_yes_takes_a_folder_that_stays_home_to_another_assistant() {
    within(async {
        let r = rig(opts(&[ON, MODES, AWAY])).await;
        r.diary_at(OWNER, "Life/Journal");
        r.project(OWNER, garden(), &json!({}));
        r.mode(OWNER, "cloud");
        let id = r.bring_in(true).await;
        let at = format!("/api/code/folders/{id}/assistant");
        let (_, there) = r.call(OWNER, "GET", &at, None).await;
        assert_eq!((&there["agreed"], &there["allowed"]), (&json!(true), &json!(true)));
        let facts = r.home(OWNER).join("code-folders").join(&id).join("folder.json");
        let was: Value = serde_json::from_str(&std::fs::read_to_string(&facts).unwrap()).unwrap();
        // As if the assistant had been at home when he gave his word. Anything but a plain no counts.
        for stays in [json!(true), json!("no"), Value::Null] {
            let mut now = was.clone();
            now["staysHome"] = stays;
            std::fs::write(&facts, now.to_string()).unwrap();
            let (status, v) = r.begin(OWNER, &id).await;
            assert_eq!((status, &v["code"]), (409, &json!("local_only")), "{v}");
            for more in [json!({"model": "qa-other-model"}), json!({"cloudOk": true, "staysHome": false}), json!({"harness": "qa-nobody"})] {
                let mut ask = json!({"folder": id, "prompt": "QA: greet."});
                ask.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
                let (status, v) = r.call(OWNER, "POST", "/api/code/tasks", Some(ask)).await;
                assert!(matches!(status, 400 | 409), "{more}: {status} {v}");
            }
            let (_, v) = r.call(OWNER, "GET", &at, None).await;
            assert_eq!((&v["allowed"], &v["code"]), (&json!(false), &json!("local_only")));
            let yes = json!({"assistant": there["assistant"], "cloudOk": true});
            let (status, v) = r.call(OWNER, "POST", &at, Some(yes)).await;
            assert_eq!((status, &v["code"]), (409, &json!("local_only")));
        }
        assert_eq!(r.sandbox.lock().unwrap().cleans, 0, "no agent was started");

        // Before the import: his word and an assistant elsewhere don't go together.
        r.touched(OWNER);
        std::fs::remove_dir_all(r.home(OWNER).join("code-folders").join(&id)).unwrap();
        let shown = r.preview().await;
        assert_eq!(shown["allowed"], true, "{shown}");
        let one = &shown["unsure"][0];
        let with = r.preview_with(json!([{"name": one["name"], "fingerprint": one["fingerprint"]}])).await;
        assert_eq!((&with["code"], &with["token"], &with["staysHome"]), (&json!("local_only"), &Value::Null, &json!(true)));
    })
    .await;
}

/// An answer that wakes a sleeping task is a start: the folder, its lock and the yes to the assistant are asked again, the
/// sandbox is emptied again, and a refusal leaves the question waiting.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_task_that_slept_wakes_only_where_it_could_start() {
    use std::os::unix::fs::MetadataExt;
    within(async {
        let mut r = rig(opts(&[ON, MODES, AWAY, ("CODE_APPROVAL_TIMEOUT_MS", "500")])).await;
        let me = std::fs::metadata(&r.data).unwrap();
        r.env.insert("CODE_HARNESS_USER", format!("{}:{}", me.uid(), me.gid()));
        r.restart().await;
        r.diary_at(OWNER, "Life/Journal");
        r.project(OWNER, garden(), &json!({}));
        r.mode(OWNER, "cloud");
        let id = r.bring_in(true).await;
        *r.agent.lock().unwrap() = Agent::Edit;
        let (status, v) = r.begin(OWNER, &id).await;
        assert_eq!(status, 202, "{v}");
        let task = v["taskId"].as_str().unwrap().to_owned();
        let card = r.task_until(&task, |v| v["approval"]["asleep"] == true).await["approval"].clone();
        r.quiet().await;
        assert_eq!(r.task_until(&task, |_| true).await["holds"], false);
        let at = format!("/api/code/tasks/{task}/approve");
        let yes = json!({"decision": "approve", "approvalId": card["id"]});
        let refused = |why: &'static str| {
            let (r, at, yes, task, card) = (&r, &at, &yes, &task, &card);
            async move {
                let (status, v) = r.call(OWNER, "POST", at, Some(yes.clone())).await;
                assert_eq!((status, &v["code"]), (409, &json!(why)), "{v}");
                assert_eq!(r.sandbox.lock().unwrap().prompts, 1, "{why}: no new turn");
                assert_eq!(r.sandbox.lock().unwrap().cleans, 1);
                if why != "protected" {
                    assert_eq!(&r.task_until(task, |_| true).await["approval"], card, "{why}: it waits on");
                }
            }
        };
        let facts = r.home(OWNER).join("code-folders").join(&id).join("folder.json");
        let was = std::fs::read_to_string(&facts).unwrap();
        for (key, now, why) in [("staysHome", json!(true), "local_only"), ("cloudFor", json!("0".repeat(64)), "cloud_needs_yes")] {
            let mut changed: Value = serde_json::from_str(&was).unwrap();
            changed[key] = now;
            std::fs::write(&facts, changed.to_string()).unwrap();
            refused(why).await;
        }
        std::fs::write(&facts, &was).unwrap();
        r.mode(OWNER, "local");
        refused("local_only").await;
        r.mode(OWNER, "cloud");
        r.diary_at(OWNER, "Work");
        refused("protected").await;
        r.diary_at(OWNER, "Life/Journal");

        r.sandbox.lock().unwrap().heard.clear();
        let (status, v) = r.call(OWNER, "POST", &at, Some(yes)).await;
        assert_eq!((status, &v), (200, &json!({"ok": true})));
        let end = r.task_until(&task, |v| v["status"] == "completed" || v["status"] == "failed").await;
        assert_eq!(end["status"], "completed", "{end}");
        r.quiet().await;
        let s = r.sandbox.lock().unwrap();
        assert_eq!((s.prompts, s.cleans), (2, 2), "one new turn, in an emptied sandbox");
        assert!(s.heard.contains("QA: greet."));
    })
    .await;
}

/// With nothing but such files the page still learns which they are.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_project_of_files_without_a_record_can_be_asked_about() {
    within(async {
        let r = rig(opts(&[ON])).await;
        r.diary_at(OWNER, "Life/Journal");
        r.project(OWNER, json!([garden()[0]]), &json!({}));
        assert_eq!(r.preview().await["files"], 1, "the Diary was never on");
        let db = Connection::open(server_store::db_path(&r.data)).unwrap();
        db.execute("INSERT INTO user_features(user_id,diary_enabled,updated_at) VALUES(?1,1,1)", [OWNER]).unwrap();
        let v = r.preview().await;
        assert_eq!((&v["files"], &v["code"], &v["token"], &v["name"]), (&json!(0), &json!("empty"), &Value::Null, &json!("QA project")));
        assert_eq!(v["unsure"][0]["name"], "src/qa.js");
        let ask = json!({"projectId": PROJECT, "name": "Garden", "token": "1.0"});
        assert_eq!(r.make(ask).await.0, 409);
    })
    .await;
}

impl Rig {
    /// Runs a task that commits in the folder, to its end.
    async fn worked(&self, folder: &str) -> String {
        *self.agent.lock().unwrap() = Agent::Commit;
        let (status, v) = self.begin(OWNER, folder).await;
        assert_eq!(status, 202, "{v}");
        let task = v["taskId"].as_str().unwrap().to_owned();
        self.task_until(&task, |v| v["status"] == "completed").await;
        self.quiet().await;
        task
    }

    async fn take(&self, user: &str, task: &str, head: &Value) -> (u16, Value) {
        let at = format!("/api/code/tasks/{task}/accept");
        self.call(user, "POST", &at, Some(json!({"head": head}))).await
    }

    fn repo(&self, folder: &str) -> PathBuf {
        self.home(OWNER).join("code-folders").join(folder).join("repo.git")
    }

    fn main(&self, folder: &str) -> String {
        git(&self.repo(folder), &["rev-parse", "main"])
    }

    /// The answer's own bytes, for what is no JSON.
    async fn bytes(&self, user: &str, path: &str) -> (u16, String, Vec<u8>) {
        let mut s = TcpStream::connect(self.addr).await.unwrap();
        let ask = format!("GET {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nCookie: {}\r\n\r\n", self.addr, cookie(user));
        s.write_all(ask.as_bytes()).await.unwrap();
        let mut raw = Vec::new();
        s.read_to_end(&mut raw).await.unwrap();
        let at = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&raw[..at]).into_owned();
        (head[9..12].parse().unwrap(), head, raw[at + 4..].to_vec())
    }
}

/// Name and bytes of every entry of a stored ZIP, by its local headers.
fn unzipped(mut zip: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut all = Vec::new();
    while zip.starts_with(b"PK\x03\x04") {
        assert_eq!(&zip[8..10], [0, 0], "stored");
        let size = u32::from_le_bytes(zip[18..22].try_into().unwrap()) as usize;
        let name = u16::from_le_bytes(zip[26..28].try_into().unwrap()) as usize;
        let from = 30 + name;
        all.push((String::from_utf8(zip[30..from].to_vec()).unwrap(), zip[from..from + size].to_vec()));
        zip = &zip[from + size..];
    }
    all
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn his_press_takes_the_work_he_saw_and_the_next_task_starts_with_it() {
    within(async {
        let r = rig(opts(&[ON])).await;
        r.diary_at(OWNER, "Life/Journal");
        r.project(OWNER, garden(), &json!({}));
        let id = r.bring_in(false).await;
        let began = r.main(&id);
        let task = r.worked(&id).await;
        let at = format!("/api/code/tasks/{task}");
        let (_, v) = r.call(OWNER, "GET", &at, None).await;
        let outcome = v["outcome"].clone();
        let head = outcome["head"].clone();
        assert_eq!((&outcome["state"], &outcome["canTake"], &outcome["code"]), (&json!("apart"), &json!(true), &Value::Null), "{outcome}");
        let (_, change) = r.call(OWNER, "GET", &format!("{at}/changes"), None).await;
        assert_eq!(change["headSha"], head, "the change he sees is the one he takes");
        let (_, rows) = r.call(OWNER, "GET", "/api/code/tasks", None).await;
        assert_eq!(rows["tasks"][0]["outcome"], json!({"state": "apart"}));
        assert_eq!(r.folder(&id).await["unaccepted"], 1);

        // Not his, not from his page, not what he saw.
        let code = |(status, v): (u16, Value)| (status, v["code"].as_str().unwrap_or("").to_owned());
        assert_eq!(r.take(OTHER, &task, &head).await.0, 404);
        assert_eq!(r.take(MEMBER, &task, &head).await.0, 403);
        let press = Some(json!({"head": head}));
        assert_eq!(r.call_guarded(OWNER, "POST", &format!("{at}/accept"), press, "").await.0, 403, "without the page's own token");
        for wrong in [json!(began), json!("0".repeat(40)), json!("main"), json!("")] {
            assert_eq!(code(r.take(OWNER, &task, &wrong).await), (409, "changed".into()), "{wrong}");
        }
        assert_eq!(code(r.take(OWNER, &task, &Value::Null).await), (400, "invalid".into()));
        assert_eq!(r.main(&id), began, "nothing has moved");

        let before = std::fs::read_to_string(r.home(OWNER).join("projects.json")).unwrap();
        // Two presses at once are one.
        let (a, b) = tokio::join!(r.take(OWNER, &task, &head), r.take(OWNER, &task, &head));
        for (status, v) in [a, b] {
            assert_eq!((status, &v["outcome"]["state"], &v["outcome"]["canTake"]), (200, &json!("taken"), &json!(false)), "{v}");
        }
        assert_eq!(json!(r.main(&id)), head);
        assert_eq!(git(&r.repo(&id), &["rev-list", "--count", &format!("{began}..main")]), "1");
        assert_eq!(r.take(OWNER, &task, &head).await.0, 200, "and once more changes nothing");
        assert_eq!(std::fs::read_to_string(r.home(OWNER).join("projects.json")).unwrap(), before, "the chat project is not touched");
        let row = r.folder(&id).await;
        assert_eq!((&row["unaccepted"], &row["files"]), (&json!(0), &json!(2)));

        // The next one starts from it.
        let next = r.worked(&id).await;
        let (_, v) = r.call(OWNER, "GET", &format!("/api/code/tasks/{next}"), None).await;
        assert_eq!(v["baseSha"], head, "{v}");
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_that_moved_on_is_busy_or_is_closed_takes_nothing() {
    within(async {
        let r = rig(opts(&[ON])).await;
        r.diary_at(OWNER, "Life/Journal");
        r.project(OWNER, garden(), &json!({}));
        let id = r.bring_in(false).await;
        let (first, second) = (r.worked(&id).await, r.worked(&id).await);
        let code = |(status, v): (u16, Value)| (status, v["code"].as_str().unwrap_or("").to_owned());
        let outcome = |task: String| {
            let r = &r;
            async move { r.call(OWNER, "GET", &format!("/api/code/tasks/{task}"), None).await.1["outcome"].clone() }
        };
        let (a, b) = (outcome(first.clone()).await["head"].clone(), outcome(second.clone()).await["head"].clone());

        // While a task works there.
        *r.agent.lock().unwrap() = Agent::Ask;
        let (_, v) = r.begin(OWNER, &id).await;
        let running = v["taskId"].as_str().unwrap().to_owned();
        r.task_until(&running, |v| v["approval"].is_object()).await;
        let was = r.main(&id);
        assert_eq!(code(r.take(OWNER, &first, &a).await), (409, "busy".into()));
        assert_eq!(outcome(first.clone()).await["code"], "busy");
        assert_eq!(outcome(running.clone()).await, Value::Null, "no outcome while it runs");
        assert_eq!(code(r.take(OWNER, &running, &a).await), (409, "busy".into()));
        assert_eq!(code(r.call(OWNER, "GET", &format!("/api/code/tasks/{running}/files"), None).await), (409, "busy".into()));
        r.call(OWNER, "POST", &format!("/api/code/tasks/{running}/cancel"), Some(json!({}))).await;
        r.task_until(&running, |v| v["status"] == "cancelled").await;
        r.quiet().await;
        assert_eq!(r.main(&id), was);

        // The first is taken; the second began before that, and is not merged into it.
        assert_eq!(r.take(OWNER, &first, &a).await.0, 200);
        let now = r.main(&id);
        assert_eq!(code(r.take(OWNER, &second, &b).await), (409, "moved".into()));
        assert_eq!(outcome(second.clone()).await["code"], "moved");
        assert_eq!(r.main(&id), now);

        // Closed: none of it is there any more.
        r.diary_at(OWNER, "Work");
        for path in [format!("/api/code/tasks/{first}/files"), format!("/api/code/folders/{id}/files"), format!("/api/code/folders/{id}/files/about")] {
            assert_eq!(code(r.call(OWNER, "GET", &path, None).await), (409, "protected".into()), "{path}");
        }
        assert_eq!(code(r.take(OWNER, &second, &b).await), (409, "protected".into()));
        assert_eq!(r.main(&id), now);
    })
    .await;
}

/// The page offers a download only where the server would give it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_says_whether_it_can_be_downloaded() {
    within(async {
        let r = rig(opts(&[ON])).await;
        r.diary_at(OWNER, "Life/Journal");
        r.project(OWNER, garden(), &json!({}));
        let id = r.bring_in(false).await;
        let (_, v) = r.make(json!({"name": "Notes tool", "empty": true})).await;
        let empty = v["folder"]["id"].as_str().unwrap().to_owned();
        assert_eq!(v["folder"]["can"], json!({"download": false}));
        let said = |id: String| {
            let r = &r;
            async move {
                let (status, about) = r.call(OWNER, "GET", &format!("/api/code/folders/{id}/files/about"), None).await;
                let given = r.bytes(OWNER, &format!("/api/code/folders/{id}/files")).await.0 == 200;
                assert_eq!(given, status == 200 && about["allowed"] == true, "{about}");
                (r.folder(&id).await["can"]["download"].clone(), given)
            }
        };
        assert_eq!(said(id.clone()).await, (json!(true), true));
        assert_eq!(said(empty).await, (json!(false), false), "nothing in it");
        // An operator's repository has no such address.
        assert_eq!(r.folder("qa-repo").await["can"], json!({"download": false}));

        // By the size that is kept beside it, without a look into the repository.
        let facts = r.home(OWNER).join("code-folders").join(&id).join("folder.json");
        let was = std::fs::read_to_string(&facts).unwrap();
        let most = 100 * 1024 * 1024;
        for (files, bytes, can) in [(5000, most, true), (5001, 1, false), (2, most + 1, false)] {
            let mut now: Value = serde_json::from_str(&was).unwrap();
            now["now"] = json!({"files": files, "bytes": bytes});
            std::fs::write(&facts, now.to_string()).unwrap();
            assert_eq!(r.folder(&id).await["can"]["download"], can, "{files} {bytes}");
        }
        std::fs::write(&facts, was).unwrap();
        r.diary_at(OWNER, "Work");
        assert_eq!(said(id).await, (json!(false), false), "closed");
    })
    .await;
}

/// A task he stopped may have done work worth keeping: the same rules, none of them looser.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn work_of_a_stopped_task_is_taken_as_shown_or_not_at_all() {
    within(async {
        let r = rig(opts(&[ON])).await;
        r.diary_at(OWNER, "Life/Journal");
        r.project(OWNER, garden(), &json!({}));
        let id = r.bring_in(false).await;
        let stopped = |agent: Agent| {
            let (r, id) = (&r, &id);
            async move {
                *r.agent.lock().unwrap() = agent;
                let (_, v) = r.begin(OWNER, id).await;
                let task = v["taskId"].as_str().unwrap().to_owned();
                r.task_until(&task, |v| v["approval"].is_object()).await;
                r.call(OWNER, "POST", &format!("/api/code/tasks/{task}/cancel"), Some(json!({}))).await;
                r.quiet().await;
                (r.task_until(&task, |v| v["status"] == "cancelled").await, format!("/api/code/tasks/{task}"), task)
            }
        };
        // Its copy could not be put away cleanly: nothing of it is used, whatever commit is named.
        let began = r.main(&id);
        let (v, at, spoilt) = stopped(Agent::SpoilThenAsk).await;
        assert_eq!((&v["outcome"]["state"], &v["outcome"]["canTake"], &v["outcome"]["code"]), (&json!("unknown"), &json!(false), &json!("not_released")), "{v}");
        for head in [v["headSha"].clone(), json!(began), json!("0".repeat(40))] {
            let (status, no) = r.take(OWNER, &spoilt, &head).await;
            assert_eq!(status, if head.is_null() { 400 } else { 409 }, "{no}");
            assert!(head.is_null() || no["code"] == "not_released", "{no}");
        }
        assert_eq!(r.call(OWNER, "GET", &format!("{at}/files"), None).await.1["code"], "not_released");
        assert_eq!(r.main(&id), began);

        // Put away cleanly, with what it had not committed: that is part of what is shown.
        let (v, at, task) = stopped(Agent::WorkThenAsk).await;
        let head = v["outcome"]["head"].clone();
        assert_eq!((&v["outcome"]["state"], &v["outcome"]["canTake"]), (&json!("apart"), &json!(true)), "{v}");
        let (_, change) = r.call(OWNER, "GET", &format!("{at}/changes"), None).await;
        assert_eq!(change["headSha"], head);
        let names: Vec<&str> = change["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
        assert_eq!(names, ["bed.png", "later.md", "src/qa.js"]);
        // A picture has no lines: its name and its sizes are said, here and before the download.
        let sha = head.as_str().unwrap();
        let (_, picture) = r.call(OWNER, "GET", &format!("{at}/changes/{sha}/0/0"), None).await;
        assert_eq!((&picture["path"], &picture["binary"]), (&json!("bed.png"), &json!({"before": null, "after": 7})), "{picture}");
        let (_, text) = r.call(OWNER, "GET", &format!("{at}/changes/{sha}/1/0"), None).await;
        assert_eq!(text["binary"], Value::Null);
        let (_, about) = r.call(OWNER, "GET", &format!("{at}/files/about"), None).await;
        assert_eq!(about["binary"], json!({"count": 1, "files": [{"name": "bed.png", "size": 7}]}), "{about}");
        let files = unzipped(&r.bytes(OWNER, &format!("{at}/files")).await.2);
        assert_eq!(files[0], ("bed.png".to_owned(), b"\x89PNG\0qa".to_vec()));

        assert_eq!(r.take(OWNER, &task, &json!(began)).await.0, 409, "not the commit he was shown");
        assert_eq!(r.main(&id), began);
        assert_eq!(r.take(OWNER, &task, &head).await.0, 200);
        assert_eq!(json!(r.main(&id)), head);
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_download_holds_the_plain_files_and_says_what_it_leaves_out() {
    within(async {
        let r = rig(opts(&[ON])).await;
        r.diary_at(OWNER, "Life/Journal");
        r.project(OWNER, garden(), &json!({}));
        let id = r.bring_in(false).await;
        // As if a task had left a link that leads out, git's own files and a name another disk reads as two.
        let repo = r.repo(&id);
        let put = |mode: &str, name: &str, text: &str| {
            let file = r.data.join("qa-blob");
            std::fs::write(&file, text).unwrap();
            let blob = git(&repo, &["hash-object", "-w", file.to_str().unwrap()]);
            format!("{mode},{blob},{name}")
        };
        let index = r.data.join("qa-index");
        let with = |args: &[&str]| {
            let out = Command::new("git").args(args).current_dir(&repo).env("GIT_INDEX_FILE", &index)
                .envs([("GIT_AUTHOR_NAME", "QA"), ("GIT_AUTHOR_EMAIL", "qa@example.invalid"), ("GIT_COMMITTER_NAME", "QA"), ("GIT_COMMITTER_EMAIL", "qa@example.invalid")])
                .output().unwrap();
            assert!(out.status.success(), "{args:?} {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        with(&["read-tree", "main"]);
        for entry in [put("120000", "out", "/etc/passwd"), put("100644", ".gitattributes", "* x"), put("100644", "a:b", "x"), put("100755", "run.sh", "echo")] {
            with(&["update-index", "--add", "--cacheinfo", &entry]);
        }
        let tree = with(&["write-tree"]);
        let commit = with(&["commit-tree", &tree, "-p", "main", "-m", "qa"]);
        with(&["update-ref", "refs/heads/main", &commit]);

        let of = format!("/api/code/folders/{id}/files");
        let (status, about) = r.call(OWNER, "GET", &format!("{of}/about"), None).await;
        assert_eq!(status, 200, "{about}");
        assert_eq!((&about["files"], &about["allowed"], &about["head"]), (&json!(3), &json!(true), &json!(commit)));
        assert_eq!(about["leftOut"], json!([
            {"reason": "link", "count": 1, "names": ["out"]},
            {"reason": "git", "count": 1, "names": [".gitattributes"]},
            {"reason": "name", "count": 1, "names": ["a:b"]},
        ]));
        let (status, head, zip) = r.bytes(OWNER, &of).await;
        assert_eq!(status, 200, "{head}");
        let head = head.to_ascii_lowercase();
        for want in ["content-type: application/zip", "content-disposition: attachment; filename=\"garden.zip\"", "cache-control: no-store", "x-content-type-options: nosniff"] {
            assert!(head.contains(want), "{want}: {head}");
        }
        let files = unzipped(&zip);
        let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["Work/plan.md", "run.sh", "src/qa.js"]);
        assert_eq!(files[0].1, b"beds");
        assert_eq!(r.bytes(OTHER, &of).await.0, 404);
        assert_eq!(r.bytes(MEMBER, &of).await.0, 403);

        // The task's own: what it changed, no more. Its tree has the link too, so it can't be taken over.
        let task = r.worked(&id).await;
        let (status, _, zip) = r.bytes(OWNER, &format!("/api/code/tasks/{task}/files")).await;
        assert_eq!(status, 200);
        let files = unzipped(&zip);
        assert_eq!(files.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["src/qa.js"]);
        let shown = git(&repo, &["log", "--all", "-1", "--format=%H", "--", "src/qa.js"]);
        assert_eq!(files[0].1, Command::new("git").args(["show", &format!("{shown}:src/qa.js")]).current_dir(&repo).output().unwrap().stdout);
        assert_eq!(r.bytes(OTHER, &format!("/api/code/tasks/{task}/files")).await.0, 404);
        let (_, v) = r.call(OWNER, "GET", &format!("/api/code/tasks/{task}"), None).await;
        assert_eq!(v["outcome"]["code"], "unsafe", "{v}");
        let (status, no) = r.take(OWNER, &task, &v["outcome"]["head"]).await;
        assert_eq!((status, &no["code"]), (409, &json!("unsafe")));
        assert_eq!(r.main(&id), commit);

        // The change in parts, for the commit he has before him.
        let sha = v["outcome"]["head"].as_str().unwrap();
        let (_, whole) = r.call(OWNER, "GET", &format!("/api/code/tasks/{task}/changes"), None).await;
        let part = |head: &str, file: usize, from: usize| format!("/api/code/tasks/{task}/changes/{head}/{file}/{from}");
        let (status, one) = r.call(OWNER, "GET", &part(sha, 0, 0), None).await;
        assert_eq!((status, &one["patch"], &one["path"], &one["next"], &one["files"]), (200, &whole["files"][0]["patch"], &json!("src/qa.js"), &Value::Null, &json!(1)), "{one}");
        let (_, rest) = r.call(OWNER, "GET", &part(sha, 0, 10), None).await;
        assert_eq!(rest["patch"].as_str().unwrap(), &one["patch"].as_str().unwrap()[10..]);
        for (at, code) in [(part(&commit, 0, 0), "changed"), (part(sha, 1, 0), "no_file"), (part(sha, 0, 9_999_999), "no_file")] {
            let (status, v) = r.call(OWNER, "GET", &at, None).await;
            assert_eq!((status, &v["available"], &v["code"]), (200, &json!(false), &json!(code)));
        }
        assert_eq!(r.call(OTHER, "GET", &part(sha, 0, 0), None).await.0, 404);
    })
    .await;
}

/// Taking work over and handing it out change nothing of where a folder's work may go.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_that_stays_home_stays_home_through_both() {
    within(async {
        let r = rig(opts(&[ON, MODES])).await;
        r.diary_at(OWNER, "Life/Journal");
        r.mode(OWNER, "cloud");
        r.touched(OWNER);
        r.project(OWNER, garden(), &json!({}));
        let one = r.preview().await["unsure"][0].clone();
        let mine = json!([{"name": one["name"], "fingerprint": one["fingerprint"]}]);
        let token = r.preview_with(mine.clone()).await["token"].clone();
        let (status, v) = r.make(json!({"projectId": PROJECT, "name": "Garden", "token": token, "mine": mine})).await;
        assert_eq!(status, 201, "{v}");
        let id = v["folder"]["id"].as_str().unwrap().to_owned();
        let task = r.worked(&id).await;
        let (_, v) = r.call(OWNER, "GET", &format!("/api/code/tasks/{task}"), None).await;
        assert_eq!(r.take(OWNER, &task, &v["outcome"]["head"]).await.0, 200);
        assert_eq!(r.bytes(OWNER, &format!("/api/code/folders/{id}/files")).await.0, 200);
        assert_eq!(r.folder(&id).await["staysHome"], true);
        let kept: Value = serde_json::from_str(&std::fs::read_to_string(r.home(OWNER).join("code-folders").join(&id).join("folder.json")).unwrap()).unwrap();
        assert_eq!((&kept["staysHome"], &kept["now"]["files"]), (&json!(true), &json!(2)));
        let ask = json!({"folder": id, "prompt": "QA", "capabilities": ["read_repository", "network"]});
        let (status, v) = r.call(OWNER, "POST", "/api/code/tasks", Some(ask)).await;
        assert_eq!((status, &v["code"]), (409, &json!("local_only")));
    })
    .await;
}

/// Set for the run of this test inside itself, whose whole output is then searched.
const INSIDE: &str = "NOEVIA_QA_MARK_INSIDE";

/// One search for the marked text over all a project's Diary text could reach: the folder's repository with every object,
/// the task's tree with its own, what the assistant was told, every answer, the task's journal and the server's log. Each
/// place is first shown to hold what it should, so an empty one doesn't pass.
#[test]
fn the_marked_text_is_found_nowhere() {
    if std::env::var_os(INSIDE).is_some() {
        let threads = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build();
        return threads.unwrap().block_on(search_all_but_the_log());
    }
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "folders::the_marked_text_is_found_nowhere", "--nocapture", "--test-threads=1"])
        .env(INSIDE, "1")
        .output()
        .unwrap();
    let log = [out.stdout, out.stderr].concat();
    let said = String::from_utf8_lossy(&log);
    // The inner run says what went wrong without the text itself.
    assert!(out.status.success(), "{}", said.replace(MARK, "<the marked text>"));
    assert!(said.contains("[code] a folder of 2 files was made"), "no log to search");
    assert!(!holds(&log, MARK), "in the log");
}

async fn search_all_but_the_log() {
    within(async {
        let r = rig(opts(&[ON])).await;
        r.diary_at(OWNER, "Life/Journal");
        let home = r.home(OWNER);
        // Written by a chat that had read the Diary, beside a file he uploaded.
        r.touched(OWNER);
        server_projects::origins::tool(&home, PROJECT, "told.md", Some(MARK)).unwrap();
        let his = js_json::parse(&garden()[0].to_string()).unwrap();
        let text = his.get("content").as_str();
        server_projects::origins::person(&home, PROJECT, &his, text).unwrap();
        // A clean chat, but for its title.
        let clean = r#"{"history":[{"role":"assistant","content":"ok"}]}"#;
        std::fs::write(home.join("history-qa-chat.json"), clean).unwrap();
        let mut files = garden().as_array().unwrap().clone();
        files.extend([
            file(&format!("Life/Journal/{MARK}.md"), "Life", MARK),
            file("diary/loose.md", "", MARK),
            file("notes/%64iary/coded.md", "", MARK),
            file("told.md", "", MARK),
            file("Work/copy-of-told.md", "Work", MARK),
        ]);
        r.project(OWNER, json!(files), &json!({
            "goal": MARK, "instructions": MARK, "memories": [MARK], "sharedContext": {"code": true},
            "chats": [{"id": "qa-chat", "title": MARK, "updatedAt": 1}],
        }));
        *r.agent.lock().unwrap() = Agent::Ask;
        let mut answers = vec![r.preview().await];
        assert_eq!(answers[0]["files"], 2);
        assert_eq!(answers[0]["leftOut"], json!([
            {"reason": "protected", "count": 3, "names": []},
            {"reason": "tool", "count": 2, "names": []},
        ]));
        assert_eq!(answers[0]["unsure"], json!([]));
        let id = r.bring_in(false).await;
        let (_, started) = r.begin(OWNER, &id).await;
        let task = started["taskId"].as_str().unwrap().to_owned();
        answers.push(started);
        answers.push(r.task_until(&task, |v| v["approval"].is_object()).await);
        let folder = format!("/api/code/folders/{id}/assistant");
        let one = format!("/api/code/tasks/{task}");
        for path in ["/api/code/folders", "/api/code/tasks", "/api/code/active", &folder, &one, &format!("{one}/changes")] {
            answers.push(r.call(OWNER, "GET", path, None).await.1);
        }
        // Refusals are answers too.
        let again = json!({"projectId": PROJECT, "name": "Again", "token": answers[0]["token"]});
        for (path, body) in [
            ("/api/code/folders/preview", json!({"projectId": PROJECT})),
            ("/api/code/folders", again),
            ("/api/code/tasks", json!({"folder": id, "prompt": "QA"})),
        ] {
            answers.push(r.call(OWNER, "POST", path, Some(body)).await.1);
        }

        let tree = home.join("code-workspaces").join(&task);
        let told = r.sandbox.lock().unwrap().heard.clone().into_bytes();
        let said = answers.iter().map(Value::to_string).collect::<String>().into_bytes();
        for (place, all, there) in [
            ("the repository", everything(&home.join("code-folders")), "beds"),
            ("the task's tree", everything(&tree), "beds"),
            ("what the assistant was told", told, "QA: greet."),
            ("the answers", said, "Garden"),
            ("the task's journal", everything(&home.join("jobs")), &task),
        ] {
            assert!(holds(&all, there), "{place} holds nothing to search");
            assert!(!holds(&all, MARK), "in {place}");
        }
        r.call(OWNER, "POST", &format!("{one}/cancel"), Some(json!({}))).await;
        r.quiet().await;
    })
    .await;
}
