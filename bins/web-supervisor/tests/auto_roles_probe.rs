//! The Rust supervisor's auto-roles write probe under the hostile Core modules of noevia
//! deploy/tools/test-auto-roles-pairing.sh. That suite runs build/web-supervisor.sh's
//! `auto_roles_core_owner` (and the assembler's) over each module and wants a bounded "invalid";
//! this is the same proof for the native entrypoint, through the real FsCore and a real `node`,
//! so deleting the script does not drop it. Needs node on PATH: without it the test says so and
//! skips, except under CI (`CI` set), where it fails.

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};
use web_supervisor::env::Env;
use web_supervisor::pairing::{check, Features};
use web_supervisor::FsCore;

const BASE: &str = "code-net-guard rust-auth client-address-header rust-chatgpt-status rust-storage-reads rust-storage-browse rust-export rust-free-chats rust-usage rust-stats rust-routing-default rust-sampling-settings rust-reasoning-settings rust-routing-mode rust-projects rust-project-chats rust-project-writes project-store";
const MISMATCH: &str =
    "web-supervisor: auto-roles write route ownership mismatch or ambiguous capability marker; update the paired image";
/// The probe's own vm timeout is 2 s; a module it cannot bound would meet the 10 s process
/// limit (PROBE_TIMEOUT) instead. Well under that means the probe itself refused it.
const BOUNDED: Duration = Duration::from_secs(8);

fn have_node() -> bool {
    Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn features(extra: &str) -> Features {
    Features::parse(
        &format!("{BASE} {extra}")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// One Core directory with only server/rust-auto-roles-write.cjs, checked beside `front`.
fn pair(module: &str, front: &str) -> (Result<(), String>, Duration) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| unreachable!("{e}"));
    let server = dir.path().join("server");
    std::fs::create_dir_all(&server).unwrap_or_else(|e| unreachable!("{e}"));
    std::fs::write(server.join("rust-auto-roles-write.cjs"), module)
        .unwrap_or_else(|e| unreachable!("{e}"));
    let path = std::env::var("PATH").unwrap_or_default();
    let env = Env::from_pairs([("PATH", path.as_str())]);
    let core = FsCore {
        dir: dir.path().to_path_buf(),
        env: &env,
    };
    let started = Instant::now();
    let result = check(
        &env,
        "/usr/local/bin/noevia-server",
        &features(front),
        &core,
        &mut |_| {},
    )
    .map(|_| ())
    .map_err(|r| r.0);
    (result, started.elapsed())
}

fn skip() -> bool {
    if have_node() {
        return false;
    }
    assert!(
        std::env::var_os("CI").is_none(),
        "the auto-roles probe test needs node on PATH, and CI must run it"
    );
    eprintln!("skip - the auto-roles probe test needs node on PATH");
    true
}

#[test]
fn every_hostile_module_is_refused_within_the_probes_own_bound() {
    if skip() {
        return;
    }
    // test-auto-roles-pairing.sh's four Core modes, verbatim.
    let modes = [
        ("no-export", "module.exports = {};"),
        ("evaluation", "while (true) {}"),
        (
            "getter",
            "module.exports = {get RUST_AUTO_ROLES_WRITE_OWNED() {while (true) {}}};",
        ),
        (
            "proxy",
            "module.exports = new Proxy({}, {get() {while (true) {}}});",
        ),
    ];
    for (mode, module) in modes {
        for front in ["", "rust-auto-roles-write"] {
            let (result, took) = pair(&format!("{module}\n"), front);
            assert_eq!(result, Err(MISMATCH.to_owned()), "{mode} beside '{front}'");
            assert!(took < BOUNDED, "{mode} beside '{front}' took {took:?}");
        }
    }
}

#[test]
fn the_exact_export_pairs_only_with_exactly_one_capability_line() {
    if skip() {
        return;
    }
    let good = "module.exports = { RUST_AUTO_ROLES_WRITE_OWNED: 'rust-auto-roles-write' };\n";
    let (result, _) = pair(good, "rust-auto-roles-write");
    assert_eq!(result, Ok(()));
    // The Core half alone, a second marker in the source, another value, a doubled capability.
    let (result, _) = pair(good, "");
    assert_eq!(result, Err(MISMATCH.to_owned()));
    let twice = format!("{good}// 'rust-auto-roles-write-v2'\n");
    let (result, _) = pair(&twice, "rust-auto-roles-write");
    assert_eq!(result, Err(MISMATCH.to_owned()));
    let other = "module.exports = { RUST_AUTO_ROLES_WRITE_OWNED: 'rust-auto-roles-write-v2' };\n";
    let (result, _) = pair(other, "rust-auto-roles-write");
    assert_eq!(result, Err(MISMATCH.to_owned()));
    let (result, _) = pair(good, "rust-auto-roles-write rust-auto-roles-write");
    assert_eq!(result, Err(MISMATCH.to_owned()));
}

#[test]
fn the_module_is_never_given_a_real_require() {
    if skip() {
        return;
    }
    // A module that would leave a file behind with Node's require gets the stub instead.
    let dir = tempfile::tempdir().unwrap_or_else(|e| unreachable!("{e}"));
    let witness = dir.path().join("witness");
    let module = format!(
        "require('node:fs').writeFileSync({:?}, 'x');\nmodule.exports = {{ RUST_AUTO_ROLES_WRITE_OWNED: 'rust-auto-roles-write' }};\n",
        witness.to_string_lossy()
    );
    let (result, _) = pair(&module, "rust-auto-roles-write");
    assert_eq!(result, Ok(()));
    assert!(!Path::new(&witness).exists());
}
