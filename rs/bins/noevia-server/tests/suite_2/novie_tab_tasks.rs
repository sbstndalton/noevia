//! His tasks for Novie (`src/novie_tab/tasks.rs`) against the made-up door: saved before they are sent, checked and never guessed when nobody read
//! along, and nothing else of the talk kept.

use super::*;
use noevia_server::novie_tab::tasks::{forget, FILE};

/// The app in a runtime of its own, so that it can go as in a crash: every task and every `ssh` of it at once.
struct Running {
    at: SocketAddr,
    runtime: Option<tokio::runtime::Runtime>,
}

impl Running {
    fn start(data: &Path, door: &Door) -> Running {
        let mut env = environment(data, Some(door));
        env.insert("NOEVIA_NOVIE_TASKS", "1".into());
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let (tell, told) = std::sync::mpsc::channel();
        runtime.spawn(async move { tell.send(front_of(env).await).unwrap() });
        let at = told.recv().unwrap();
        Running {
            at,
            runtime: Some(runtime),
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

async fn begin() -> (tempfile::TempDir, Door, Running, Him) {
    let data = tempfile::tempdir().unwrap();
    accounts(data.path());
    let door = Door::open();
    let app = Running::start(data.path(), &door);
    let mut him = Him::new(app.at);
    him.unlock(&door).await;
    (data, door, app, him)
}

impl Him {
    async fn add(&self, text: &str) -> Value {
        let said = self
            .post("/tasks", json!({"message_id": uuid(), "text": text}))
            .await;
        assert_eq!(said.status, 200, "{}", said.text);
        said.json()["task"].clone()
    }
    async fn tasks(&self) -> Vec<Value> {
        let said = self.get("/tasks").await;
        assert_eq!(said.status, 200, "{}", said.text);
        said.json()["tasks"].as_array().unwrap().clone()
    }
    async fn press(&self, what: &str, task: &Value) -> Said {
        self.post("/task", json!({"do": what, "task": task["id"]}))
            .await
    }
    async fn answer(&self, task: &Value, text: &str) -> Said {
        self.post(
            "/task",
            json!({"do": "answer", "task": task["id"], "message_id": uuid(), "text": text}),
        )
        .await
    }
    /// The one task, once it stands like that.
    async fn until(&self, state: &str) -> Value {
        for _ in 0..200 {
            let all = self.tasks().await;
            assert_eq!(all.len(), 1, "{all:?}");
            if all[0]["state"] == state {
                return all[0].clone();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("never {state}: {:?}", self.tasks().await);
    }
}

fn sent(door: &Door) -> Vec<Value> {
    door.heard()
        .into_iter()
        .filter(|h| h["do"] == "send")
        .collect()
}

/// Everything in the file and beside it, as it lies on the disk.
fn on_disk(data: &Path) -> String {
    let mut all = Vec::new();
    for end in ["", "-wal", "-shm"] {
        all.extend(std::fs::read(data.join(format!("{FILE}{end}"))).unwrap_or_default());
    }
    String::from_utf8_lossy(&all).into_owned()
}

#[tokio::test]
async fn a_task_is_asked_about_answered_and_only_he_ends_it() {
    let (data, door, _app, him) = begin().await;
    let task = him.add("#asks Plan the shelf").await;
    assert_eq!(
        (&task["state"], &task["request"]),
        (&json!("working"), &json!("#asks Plan the shelf"))
    );
    // While she has it there is nothing to end, and no second one beside it.
    assert_eq!(
        code(&him.press("done", &task).await),
        (409, "task_moved".into())
    );
    let second = json!({"message_id": uuid(), "text": "Another"});
    assert_eq!(
        code(&him.post("/tasks", second).await),
        (409, "task_working".into())
    );

    let asks = him.until("needs_you").await;
    assert_eq!(
        (
            &asks["why"],
            &asks["question"],
            &asks["choices"],
            &asks["result"]
        ),
        (
            &json!("question"),
            &json!("Which one do you want?"),
            &json!(["The short one", "The long one"]),
            &json!("I can do that two ways.")
        )
    );
    let on = him.answer(&asks, "The short one").await.json()["task"].clone();
    assert_eq!(
        (&on["state"], &on["question"], &on["answer"]),
        (&json!("working"), &Value::Null, &json!("The short one"))
    );
    let ready = him.until("ready").await;
    assert_eq!(ready["id"], task["id"]);
    assert!(
        ready["result"]
            .as_str()
            .unwrap()
            .starts_with("All good here."),
        "{ready}"
    );
    // He asks for more: the same task goes on.
    him.answer(&ready, "#fail-model And the color?").await;
    let failed = him.until("failed").await;
    assert_eq!(
        (&failed["why"], &failed["result"]),
        (&json!("model"), &Value::Null)
    );
    assert_eq!(
        him.press("done", &failed).await.json()["task"]["state"],
        "done"
    );
    assert_eq!(
        code(&him.answer(&failed, "more").await),
        (409, "task_moved".into())
    );

    // She got his words in the frame, each under a number of its own, and the talk shows them without it.
    let sent = sent(&door);
    assert_eq!(sent.len(), 3);
    for (n, one) in sent.iter().enumerate() {
        let head = format!("[Noevia task {} {}]\n", task["id"].as_str().unwrap(), n + 1);
        assert!(one["text"].as_str().unwrap().starts_with(&head), "{one}");
    }
    let talk = him.get("/history").await.text;
    assert!(
        talk.contains("\"#asks Plan the shelf\"")
            && !talk.contains("Noevia task")
            && !talk.contains("TASK-QUESTION"),
        "{talk}"
    );
    drop(data);
}

#[tokio::test]
async fn an_ordinary_message_makes_no_task_and_is_kept_nowhere() {
    let (data, door, _app, him) = begin().await;
    him.say("#tool ORDINARYword about the shelf").await;
    assert_eq!(him.tasks().await, Vec::<Value>::new());
    him.add("Plan the shelf").await;
    him.until("ready").await;
    him.say("ORDINARYword again").await;
    assert_eq!(him.tasks().await.len(), 1);
    let disk = on_disk(data.path());
    assert!(disk.contains("Plan the shelf") && !disk.contains("ORDINARYword"));
    let pass = him.cookie.split("noevia_novie_pass=").nth(1).unwrap();
    assert!(!disk.contains(pass) && !disk.contains(pass.split('.').nth(1).unwrap()));
    assert_eq!(
        std::fs::metadata(data.path().join(FILE))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    // The account goes, and its tasks with it.
    drop(door);
    assert!(forget(data.path(), A));
    assert_eq!(him.get("/tasks").await.json()["tasks"], json!([]));
}

#[tokio::test]
async fn the_same_press_twice_is_one_task_said_once() {
    let (_data, door, _app, him) = begin().await;
    let body = json!({"message_id": uuid(), "text": "Plan the shelf"});
    let (one, two) = tokio::join!(
        him.post("/tasks", body.clone()),
        him.post("/tasks", body.clone())
    );
    assert_eq!(
        (one.status, two.status),
        (200, 200),
        "{} {}",
        one.text,
        two.text
    );
    assert_eq!(one.json()["task"]["id"], two.json()["task"]["id"]);
    him.until("ready").await;
    assert_eq!(
        him.post("/tasks", body).await.json()["task"]["state"],
        "ready"
    );
    assert_eq!(sent(&door).len(), 1);
}

#[tokio::test]
async fn what_cant_be_saved_isnt_sent() {
    let (data, door, _app, him) = begin().await;
    std::fs::create_dir(data.path().join(FILE)).unwrap();
    let body = json!({"message_id": uuid(), "text": "Plan the shelf"});
    assert_eq!(
        code(&him.post("/tasks", body).await),
        (503, "not_kept".into())
    );
    assert_eq!(sent(&door).len(), 0);
    // The talk itself goes on.
    assert!(names(&him.say("Hello").await).contains(&"reply"));
}

#[tokio::test]
async fn an_app_that_goes_in_the_middle_finds_the_task_again() {
    let (data, door, app, him) = begin().await;
    door.set(json!({"says": [{"steps": [["searching", "Searching", "the shop"]], "ms": 2500, "text": "It is done.\n\nTASK-QUESTION: Order it?\n- Yes\n- No"}, {"text": "Ordered."}]}));
    let task = him.add("Plan the shelf").await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    drop(app);
    let app = Running::start(data.path(), &door);
    let him = Him {
        at: app.at,
        cookie: him.cookie,
    };
    // Her door says that she is still at it. Stop still works, so its run was kept.
    assert_eq!(him.tasks().await[0]["state"], "working");
    let asks = him.until("needs_you").await;
    assert_eq!(
        (&asks["id"], &asks["question"], &asks["choices"]),
        (&task["id"], &json!("Order it?"), &json!(["Yes", "No"]))
    );
    // Nobody read along, so nobody knows whether she looked into the Diary for it: shown, and not written down.
    assert_eq!(asks["kept"], false);
    assert!(!on_disk(data.path()).contains("Order it?"));
    // It goes away once more: her words come from the history again.
    drop(app);
    let app = Running::start(data.path(), &door);
    let him = Him {
        at: app.at,
        cookie: him.cookie,
    };
    assert_eq!(him.tasks().await[0]["question"], "Order it?");
    him.answer(&asks, "Yes").await;
    assert_eq!(him.until("ready").await["result"], "Ordered.");
    assert_eq!(sent(&door).len(), 2);
}

#[tokio::test]
async fn locked_nothing_is_told_and_another_browser_of_his_sees_the_same() {
    let (_data, door, _app, him) = begin().await;
    him.add("#asks Plan the shelf").await;
    let asks = him.until("needs_you").await;
    let mut other = Him::new(him.at);
    other.cookie = other.cookie.replace("admin-token", "second-session");
    assert_eq!(code(&other.get("/tasks").await), (423, "locked".into()));
    let asked = other.post("/unlock", json!({"step": "begin"})).await.json();
    let answer = json!({"step": "answer", "challenge_id": asked["challenge_id"], "credential": door.touch(&asked)});
    let said = other.post("/unlock", answer).await;
    other.cookie = format!(
        "{}; {}",
        other.cookie,
        said.cookies()[0].split(';').next().unwrap()
    );
    assert_eq!(other.tasks().await[0], asks);
    // An unlock that her door has forgotten shows nothing either.
    let kept = him.cookie.clone();
    him.post("/unlock", json!({"step": "lock"})).await;
    let gone = Him {
        at: him.at,
        cookie: kept,
    };
    assert_eq!(code(&gone.get("/tasks").await), (423, "locked".into()));
    for (cookie, status) in [(MEMBER, 404), (OTHER_ADMIN, 404)] {
        let him = Him {
            at: him.at,
            cookie: cookie.into(),
        };
        assert_ne!(him.get("/tasks").await.status, 200, "{status}");
    }
}

#[tokio::test]
async fn her_diary_leaves_only_the_state() {
    let (data, _door, _app, him) = begin().await;
    him.add("#diary Look something up").await;
    let ready = him.until("ready").await;
    assert_eq!(ready["kept"], false);
    assert!(ready["result"]
        .as_str()
        .unwrap()
        .starts_with("All good here."));
    assert!(!on_disk(data.path()).contains("All good here."));
}

#[tokio::test]
async fn a_block_that_isnt_right_is_her_answer_and_nothing_is_guessed() {
    let (_data, door, _app, him) = begin().await;
    him.add("#badask Plan the shelf").await;
    let ready = him.until("ready").await;
    assert_eq!(ready["question"], Value::Null);
    him.press("done", &ready).await;
    // The line breaks before she has said a word, and her door knows nothing of it.
    let task = him
        .post(
            "/tasks",
            json!({"message_id": uuid(), "text": "#cut #never #fail-away Plan the roof"}),
        )
        .await
        .json()["task"]
        .clone();
    let mine = |all: Vec<Value>| all.into_iter().find(|t| t["id"] == task["id"]).unwrap();
    let mut seen = BTreeSet::new();
    for _ in 0..200 {
        let now = mine(him.tasks().await);
        seen.insert(now["state"].as_str().unwrap().to_owned());
        if now["state"] == "failed" {
            assert_eq!(now["why"], "unknown");
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        seen.contains("checking") && seen.contains("failed") && !seen.contains("ready"),
        "{seen:?}"
    );
    // Once more: she has had that one, so it is a new message, and the task stays one.
    let again = json!({"do": "again", "task": task["id"], "message_id": uuid()});
    assert_eq!(
        him.post("/task", again).await.json()["task"]["state"],
        "working"
    );
    for _ in 0..100 {
        if sent(&door).len() == 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(sent(&door).len(), 3);
    assert_eq!(him.tasks().await.len(), 2);
}

#[tokio::test]
async fn a_command_waits_for_him_and_stop_ends_it() {
    let (_data, _door, _app, him) = begin().await;
    him.add("#command Clear the folder").await;
    let asks = him.until("needs_you").await;
    assert_eq!(
        (&asks["why"], &asks["question"]),
        (&json!("approval"), &Value::Null)
    );
    let card = him.get("/status").await.json()["approval"].clone();
    him.post("/approval", question(&card, "deny")).await;
    let ready = him.until("ready").await;
    him.press("done", &ready).await;

    let task = him.add("#tillstop Run it").await;
    for _ in 0..100 {
        if him.press("stop", &task).await.status == 200 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    for _ in 0..100 {
        if him
            .tasks()
            .await
            .iter()
            .any(|t| t["id"] == task["id"] && t["state"] == "stopped")
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{:?}", him.tasks().await);
}

#[tokio::test]
async fn off_there_is_nothing() {
    let (data, _door, him) = tab().await;
    assert_eq!(him.get("/tasks").await.status, 404);
    let body = json!({"message_id": uuid(), "text": "Plan the shelf"});
    assert_eq!(him.post("/tasks", body).await.status, 404);
    assert!(!data.path().join(FILE).exists());
    assert!(!him.at.to_string().is_empty());
}
