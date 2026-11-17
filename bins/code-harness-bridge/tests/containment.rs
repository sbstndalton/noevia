//! What the bridge holds the harness to, natively (the JS reference does none of this): the
//! session's folder stays inside the task workspace, nothing the harness spawned outlives the
//! session, and a client that stops reading pauses the harness instead of filling memory.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use code_harness_bridge::confine_cwd;
use serde_json::{json, Value};

const WAIT: Duration = Duration::from_secs(15);

struct Raw {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

/// The bridge started in `dir` (its workspace) with `harness` (a shell script) as the harness.
fn start(dir: &Path, harness: &str) -> Raw {
    let path = dir.join("harness.sh");
    std::fs::write(&path, harness).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_code-harness-bridge"))
        .env_clear()
        .current_dir(dir)
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", dir)
        .env("PI_COMMAND", &path)
        .env("MARK", dir.join("mark"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn the bridge");
    let stdin = child.stdin.take();
    let stdout = BufReader::new(child.stdout.take().unwrap());
    Raw {
        child,
        stdin,
        stdout,
    }
}

impl Raw {
    fn send(&mut self, v: &Value) {
        let stdin = self.stdin.as_mut().unwrap();
        stdin.write_all(format!("{v}\n").as_bytes()).unwrap();
        stdin.flush().unwrap();
    }

    /// Read client messages until the reply to `id`.
    fn reply(&mut self, id: i64) -> Value {
        let mut line = String::new();
        loop {
            line.clear();
            assert!(
                self.stdout.read_line(&mut line).unwrap() > 0,
                "no reply {id}"
            );
            let v: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
            if v.get("id") == Some(&json!(id)) && v.get("method").is_none() {
                return v;
            }
        }
    }

    fn call(&mut self, id: i64, method: &str, params: Value) -> Value {
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        self.reply(id)
    }

    fn exit_code(&mut self) -> Option<i32> {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.code();
            }
            if Instant::now() > deadline {
                let _ = self.child.kill();
                panic!("the bridge did not exit");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn wait_file(path: &Path) -> String {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Ok(text) = std::fs::read_to_string(path) {
            if text.ends_with('\n') {
                return text.trim().to_owned();
            }
        }
        assert!(
            Instant::now() < deadline,
            "{} never appeared",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Alive = listed in /proc and not a zombie.
fn alive(pid: &str) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|s| s.rsplit_once(") ").map(|(_, rest)| !rest.starts_with('Z')))
        .unwrap_or(false)
}

fn wait_dead(pid: &str, what: &str) {
    let deadline = Instant::now() + WAIT;
    while alive(pid) {
        if Instant::now() > deadline {
            let _ = Command::new("kill").args(["-KILL", pid]).status();
            panic!("{what} (pid {pid}) outlived the session");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A harness that leaves a grandchild in its process group and notes both pids.
const SPAWNS_A_GRANDCHILD: &str = r#"#!/bin/sh
sleep 300 &
printf '%s %s\n' "$$" "$!" > "$MARK"
IFS= read -r line
exit 0
"#;

fn open(run: &mut Raw, dir: &Path) {
    run.call(1, "initialize", json!({}));
    let reply = run.call(2, "session/new", json!({ "cwd": dir }));
    assert_eq!(
        reply.pointer("/result/sessionId"),
        Some(&json!("pi-1")),
        "{reply}"
    );
}

#[test]
fn a_grandchild_dies_when_the_harness_exits() {
    let dir = tempfile::tempdir().unwrap();
    let mut run = start(dir.path(), SPAWNS_A_GRANDCHILD);
    open(&mut run, dir.path());
    let pids = wait_file(&dir.path().join("mark"));
    let (harness, grandchild) = pids.split_once(' ').unwrap();
    assert!(alive(grandchild));
    // The harness reads the prompt and exits on its own; the grandchild stays behind in its group.
    run.send(
        &json!({ "jsonrpc": "2.0", "id": 3, "method": "session/prompt",
        "params": { "sessionId": "pi-1", "prompt": [{ "type": "text", "text": "hi" }] } }),
    );
    wait_dead(harness, "the harness");
    wait_dead(grandchild, "the harness's grandchild");
    assert_eq!(run.exit_code(), Some(0));
}

#[test]
fn a_grandchild_dies_when_the_client_leaves() {
    let dir = tempfile::tempdir().unwrap();
    let mut run = start(dir.path(), SPAWNS_A_GRANDCHILD);
    open(&mut run, dir.path());
    let pids = wait_file(&dir.path().join("mark"));
    let (harness, grandchild) = pids.split_once(' ').unwrap();
    run.stdin = None;
    wait_dead(harness, "the harness");
    wait_dead(grandchild, "the harness's grandchild");
    assert_eq!(run.exit_code(), Some(0));
}

#[test]
fn a_grandchild_dies_when_the_bridge_is_terminated() {
    let dir = tempfile::tempdir().unwrap();
    let mut run = start(dir.path(), SPAWNS_A_GRANDCHILD);
    open(&mut run, dir.path());
    let pids = wait_file(&dir.path().join("mark"));
    let (harness, grandchild) = pids.split_once(' ').unwrap();
    let bridge = run.child.id().to_string();
    assert!(Command::new("kill")
        .args(["-TERM", &bridge])
        .status()
        .unwrap()
        .success());
    assert_eq!(run.exit_code(), Some(143));
    wait_dead(harness, "the harness");
    wait_dead(grandchild, "the harness's grandchild");
}

/// A harness that notes the folder it was started in.
const NOTES_ITS_FOLDER: &str = r#"#!/bin/sh
pwd -P > "$MARK"
cat > /dev/null
"#;

#[test]
fn session_folders_outside_the_workspace_are_refused() {
    let outer = tempfile::tempdir().unwrap();
    let dir = outer.path().join("task");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::create_dir(outer.path().join("elsewhere")).unwrap();
    std::os::unix::fs::symlink(outer.path().join("elsewhere"), dir.join("link")).unwrap();
    std::os::unix::fs::symlink(dir.join("sub"), dir.join("inside")).unwrap();
    let mut run = start(&dir, NOTES_ITS_FOLDER);
    run.call(1, "initialize", json!({}));
    let escapes = [
        json!("/"),
        json!(".."),
        json!("sub/../.."),
        json!(outer.path().join("elsewhere")),
        json!("link"),
        json!("missing"),
    ];
    for (n, cwd) in (10..).zip(escapes) {
        let reply = run.call(n, "session/new", json!({ "cwd": cwd }));
        assert_eq!(
            reply.pointer("/error/code"),
            Some(&json!(-32602)),
            "{cwd}: {reply}"
        );
    }
    assert!(
        !dir.join("mark").exists(),
        "a refused folder started the harness"
    );
    // A refusal leaves the session open to a folder inside: through a symlink, made canonical.
    let reply = run.call(20, "session/new", json!({ "cwd": "inside" }));
    assert_eq!(
        reply.pointer("/result/sessionId"),
        Some(&json!("pi-1")),
        "{reply}"
    );
    let canonical = dir.join("sub").canonicalize().unwrap();
    assert_eq!(wait_file(&dir.join("mark")), canonical.to_string_lossy());
    run.stdin = None;
    assert_eq!(run.exit_code(), Some(0));
}

#[test]
fn confine_cwd_resolves_before_it_compares() {
    let outer = tempfile::tempdir().unwrap();
    let ws = outer.path().join("ws");
    std::fs::create_dir_all(ws.join("a")).unwrap();
    std::fs::create_dir(outer.path().join("wsx")).unwrap();
    let ws = ws.canonicalize().unwrap();
    assert_eq!(confine_cwd(&ws, "."), Some(ws.clone()));
    assert_eq!(confine_cwd(&ws, "a/"), Some(ws.join("a")));
    // A sibling sharing the prefix is not inside.
    assert_eq!(confine_cwd(&ws, "../wsx"), None);
    assert_eq!(confine_cwd(&ws, "a/../../ws/a"), Some(ws.join("a")));
}

/// A harness that answers the prompt and then writes ~64 MiB of text deltas.
const FLOODS: &str = r#"#!/bin/sh
IFS= read -r line
printf '%s\n' '{"type":"response","id":"p1","command":"prompt","success":true}'
d=$(head -c 16000 /dev/zero | tr '\0' a)
i=0
while [ "$i" -lt 4000 ]; do
  printf '{"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"%s"}}\n' "$d"
  i=$((i + 1))
done
printf 'done\n' > "$MARK"
cat > /dev/null
"#;

fn rss_kib(pid: u32) -> u64 {
    std::fs::read_to_string(format!("/proc/{pid}/status"))
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))
        .and_then(|v| v.split_whitespace().next()?.parse().ok())
        .unwrap_or(0)
}

#[test]
fn a_client_that_stops_reading_pauses_the_harness() {
    let dir = tempfile::tempdir().unwrap();
    let mut run = start(dir.path(), FLOODS);
    open(&mut run, dir.path());
    run.send(
        &json!({ "jsonrpc": "2.0", "id": 3, "method": "session/prompt",
        "params": { "sessionId": "pi-1", "prompt": [{ "type": "text", "text": "go" }] } }),
    );
    // Not reading: the harness must block long before its 64 MiB are out.
    std::thread::sleep(Duration::from_secs(3));
    let mark = dir.path().join("mark");
    assert!(
        !mark.exists(),
        "the harness wrote everything into an unread client"
    );
    let rss = rss_kib(run.child.id());
    assert!(
        rss > 0 && rss < 40 * 1024,
        "bridge RSS {rss} KiB while paused"
    );
    // Reading again lets it finish, with nothing lost.
    let mut deltas = 0usize;
    let mut line = String::new();
    let deadline = Instant::now() + Duration::from_secs(60);
    while deltas < 4000 {
        assert!(Instant::now() < deadline, "only {deltas} deltas arrived");
        line.clear();
        assert!(
            run.stdout.read_line(&mut line).unwrap() > 0,
            "eof after {deltas}"
        );
        if line.contains("agent_message_chunk") {
            deltas += 1;
        }
    }
    assert_eq!(wait_file(&mark), "done");
    run.stdin = None;
    let mut rest = Vec::new();
    let _ = run.stdout.read_to_end(&mut rest);
    assert_eq!(run.exit_code(), Some(0));
}
