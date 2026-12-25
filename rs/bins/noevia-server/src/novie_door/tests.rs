//! What the operator set, checked at the start. The door itself: tests/hermes_diary/novie_door.rs.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt as _;

const HER_KEY: &str = "-----BEGIN PUBLIC KEY-----\nMCowBQYDK2VwAyEAA6EHv/POEL4dcN0Y50vAmWfk1jCbpQ1fHdyGZBJVMbg=\n-----END PUBLIC KEY-----\n";

fn pem(kind: &str, der: &[u8]) -> String {
    format!(
        "-----BEGIN {kind}-----\n{}\n-----END {kind}-----\n",
        STANDARD.encode(der)
    )
}

struct Set {
    dir: tempfile::TempDir,
    env: HashMap<&'static str, String>,
}

impl Set {
    fn new() -> Set {
        let mut set = Set {
            dir: tempfile::tempdir().unwrap(),
            env: HashMap::from([
                (ENABLE_ENV, "1".to_owned()),
                (
                    ACCOUNT_ENV,
                    "00000000-0000-4000-8000-0000000000a1".to_owned(),
                ),
                (BIND_ENV, "127.0.0.1:8098".to_owned()),
                (CLIENT_ENV, "127.0.0.1".to_owned()),
            ]),
        };
        let cert = pem(
            "CERTIFICATE",
            include_bytes!("../../tests/fixtures/synthetic-tls/leaf.der"),
        );
        let key = pem(
            "PRIVATE KEY",
            include_bytes!("../../tests/fixtures/synthetic-tls/leaf.key.der"),
        );
        set.file(CERT_FILE_ENV, &cert, 0o444);
        set.file(KEY_FILE_ENV, &key, 0o400);
        set.file(HER_KEY_FILE_ENV, HER_KEY, 0o444);
        set
    }

    fn file(&mut self, name: &'static str, text: &str, mode: u32) {
        let path = self.dir.path().join(name);
        let _ = std::fs::remove_file(&path);
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        self.env.insert(name, path.display().to_string());
    }

    fn read(&self) -> Result<Option<Settings>, String> {
        Settings::read(|k| self.env.get(k).cloned())
    }

    fn with(mut self, name: &'static str, value: &str) -> Set {
        self.env.insert(name, value.to_owned());
        self
    }
}

#[test]
fn off_is_off_whatever_else_is_set() {
    for off in ["", "0", " "] {
        let set = Set::new().with(ENABLE_ENV, off).with(BIND_ENV, "nonsense");
        assert!(set.read().unwrap().is_none(), "{off:?}");
    }
    assert!(Settings::read(|_| None).unwrap().is_none());
    assert_eq!(Set::new().read().unwrap().unwrap().account().len(), 36);
}

#[test]
fn a_wrong_setting_is_refused_by_name_and_shows_no_value() {
    // 203.0.113.0/24 and 198.51.100.0/24 are for examples.
    for (name, bad) in [
        (ENABLE_ENV, "yes"),
        (ACCOUNT_ENV, ""),
        (ACCOUNT_ENV, "somebody"),
        (ACCOUNT_ENV, "../../../../../../../../../../../../"),
        (BIND_ENV, ""),
        (BIND_ENV, "0.0.0.0:8098"),
        (BIND_ENV, "203.0.113.7:8098"),
        (BIND_ENV, "127.0.0.1:0"),
        (BIND_ENV, "127.0.0.1"),
        (BIND_ENV, "door.example:8098"),
        (BIND_ENV, "auto:"),
        (BIND_ENV, "auto:x"),
        (CLIENT_ENV, ""),
        (CLIENT_ENV, "198.51.100.4"),
        (CLIENT_ENV, "127.0.0.0/8"),
        (CLIENT_ENV, "0.0.0.0"),
        (CERT_FILE_ENV, ""),
        (CERT_FILE_ENV, "server.pem"),
        (CERT_FILE_ENV, "/nowhere/server.pem"),
        (KEY_FILE_ENV, "/nowhere/key.pem"),
        (HER_KEY_FILE_ENV, "/nowhere/her.pem"),
    ] {
        let why = Set::new().with(name, bad).read().unwrap_err();
        assert!(why.starts_with(name), "{bad:?}: {why}");
        assert!(bad.len() < 6 || !why.contains(bad), "{why}");
    }
}

#[test]
fn a_file_that_does_not_fit_is_refused() {
    let key = pem(
        "PRIVATE KEY",
        include_bytes!("../../tests/fixtures/synthetic-tls/leaf.key.der"),
    );
    let leaf = pem(
        "CERTIFICATE",
        include_bytes!("../../tests/fixtures/synthetic-tls/leaf.der"),
    );
    let other = pem(
        "CERTIFICATE",
        include_bytes!("../../tests/fixtures/synthetic-tls/ca.der"),
    );
    let two = format!("{leaf}{other}");
    for (name, text, mode, blamed) in [
        (KEY_FILE_ENV, key.as_str(), 0o440, KEY_FILE_ENV),
        (KEY_FILE_ENV, key.as_str(), 0o404, KEY_FILE_ENV),
        (KEY_FILE_ENV, "nonsense", 0o400, KEY_FILE_ENV),
        (CERT_FILE_ENV, leaf.as_str(), 0o666, CERT_FILE_ENV),
        (CERT_FILE_ENV, "nonsense", 0o444, CERT_FILE_ENV),
        (CERT_FILE_ENV, "", 0o444, CERT_FILE_ENV),
        (CERT_FILE_ENV, two.as_str(), 0o444, CERT_FILE_ENV),
        // Somebody else's certificate: the key isn't its key.
        (CERT_FILE_ENV, other.as_str(), 0o444, KEY_FILE_ENV),
        (HER_KEY_FILE_ENV, HER_KEY, 0o622, HER_KEY_FILE_ENV),
        (HER_KEY_FILE_ENV, key.as_str(), 0o444, HER_KEY_FILE_ENV),
    ] {
        let mut set = Set::new();
        set.file(name, text, mode);
        let why = set.read().unwrap_err();
        assert!(why.starts_with(blamed), "{name} {mode:o}: {why}");
        assert!(!why.contains("MC4") && !why.contains("nonsense"), "{why}");
    }
    // A link in the place of the file.
    let mut set = Set::new();
    let real = set.dir.path().join(CERT_FILE_ENV);
    let link = set.dir.path().join("link");
    std::os::unix::fs::symlink(real, &link).unwrap();
    set.env.insert(CERT_FILE_ENV, link.display().to_string());
    assert!(set.read().unwrap_err().starts_with(CERT_FILE_ENV));
}

#[test]
fn a_forwarded_request_is_known_by_its_headers() {
    for name in [
        "X-Forwarded-For",
        "x-forwarded-proto",
        "Forwarded",
        "X-Original-Forwarded-For",
        "Via",
        "X-Real-IP",
        "CF-Connecting-IP",
        "cf-ray",
        "True-Client-IP",
        "X-Client-IP",
    ] {
        let mut h = HeaderMap::new();
        h.insert(
            axum::http::HeaderName::from_bytes(name.as_bytes()).unwrap(),
            HeaderValue::from_static(""),
        );
        assert!(forwarded(&h), "{name}");
    }
    let mut h = HeaderMap::new();
    for name in ["host", "authorization", "accept-encoding", "x-novie-time"] {
        h.insert(name, HeaderValue::from_static("x"));
    }
    assert!(!forwarded(&h));
}

/// Goal, instructions, memory and a project's name are called his because only his own page's routes write them. Whoever
/// adds another writer (a tool, an import, Novie herself) has to come here and say who the author is then.
#[test]
fn only_his_own_routes_write_a_projects_goal_instructions_and_memory() {
    fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                sources(&p, out);
            } else if p.extension().is_some_and(|e| e == "rs") {
                out.push(p);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let crates = root.join("../../crates");
    let mut files = Vec::new();
    for dir in [root.join("src"), crates.join("server-projects/src")] {
        sources(&dir, &mut files);
    }
    let mut writers = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        // The code before the file's own tests.
        let code = text.split("#[cfg(test)]\n#[allow").next().unwrap();
        let name = file.file_name().unwrap().to_str().unwrap().to_owned();
        for call in ["config::post(", "lifecycle::create("] {
            let times = code.matches(call).count();
            if times > 0 && name != "tests.rs" {
                writers.push(format!("{name} {call} {times}"));
            }
        }
    }
    writers.sort();
    assert_eq!(
        writers,
        [
            "project_config_routes.rs config::post( 1",
            // The page's own "new project", and an import of conversations (a name out of his file, no other words).
            "project_routes.rs lifecycle::create( 2",
        ],
        "a new writer of a project's own words: say in door_read.rs who its author is"
    );
}

/// "Off" says that the connections are gone only when they are. After two seconds it ends by force what is left.
#[tokio::test(start_paused = true)]
async fn off_waits_two_seconds_then_ends_what_is_left_by_force() {
    let live = Arc::new(Live::new());
    let now = tokio::time::Instant::now;
    let since = now();
    assert!(live.all_gone(live.end_all()).await, "there is none");
    assert_eq!(since.elapsed(), Duration::ZERO);

    // One that ends when told, and one that comes afterwards, which isn't meant.
    let (mut cut, slow) = live.join().unwrap();
    let until = live.end_all();
    let (late, new) = live.join().unwrap();
    assert!(cut.has_changed().unwrap() && !late.has_changed().unwrap());
    cut.mark_unchanged();
    let since = now();
    let ending = async {
        tokio::time::sleep(Duration::from_millis(700)).await;
        drop(slow);
    };
    let (gone, ()) = tokio::join!(live.all_gone(until), ending);
    assert!(gone);
    assert!((700..720).contains(&since.elapsed().as_millis()));

    // One that never listens: ended at two seconds, not before.
    let (_deaf, open) = live.join().unwrap();
    let number = open.number;
    let task = egress::spawn_in_context(async move {
        let _open = open;
        std::future::pending::<()>().await;
    });
    live.can_be_ended(number, task.abort_handle());
    drop(new);
    let since = now();
    assert!(live.all_gone(live.end_all()).await);
    assert!((2000..2050).contains(&since.elapsed().as_millis()));
    assert!(task.await.unwrap_err().is_cancelled());

    // Only what even force doesn't end is "closing".
    let (_deaf, held) = live.join().unwrap();
    assert!(!live.all_gone(live.end_all()).await);
    drop(held);
    assert!(live.open.lock().unwrap().there.is_empty());
}
