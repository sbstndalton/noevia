//! A person's own Code folders with a real git: made whole or not at all, and a task's tree that stands alone.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use code_workspace::folders::{valid_id, File, Folders, DIR};
use code_workspace::git::Git;
use code_workspace::{Claim, Options, Workspaces};
use js_json::JValue;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

const ID: &str = "f_0123456789abcdef0123456789abcdef";
const TASK: &str = "00000000-0000-4000-8000-000000000001";

fn git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn facts() -> JValue {
    JValue::obj([("name", JValue::from("Garden"))])
}

fn made(files: &[(&str, &[u8])]) -> (tempfile::TempDir, Folders) {
    let d = tempfile::tempdir().unwrap();
    let f = Folders::new(d.path(), Git::default());
    let files: Vec<File<'_>> = files
        .iter()
        .map(|(path, bytes)| File { path, bytes })
        .collect();
    f.create(ID, &files, &facts()).unwrap();
    (d, f)
}

fn left_over(d: &Path) -> Vec<String> {
    let names = std::fs::read_dir(d.join(DIR)).unwrap();
    names
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn a_folder_holds_exactly_its_files_in_one_commit() {
    let odd: &[u8] = b"line\r\n\x00\xff";
    let (d, f) = made(&[
        ("a.md", b"a"),
        ("src/b c.txt", odd),
        ("src/\u{e4}/*.md", b"star"),
        ("run.sh", b"#!/bin/sh"),
    ]);
    let repo = f.repo(ID).unwrap();
    assert_eq!(git(&repo, &["rev-list", "--count", "--all"]), "1");
    assert_eq!(git(&repo, &["symbolic-ref", "HEAD"]), "refs/heads/main");
    let modes = git(&repo, &["ls-tree", "-r", "main"]);
    assert_eq!(modes.lines().count(), 4);
    assert!(
        modes.lines().all(|l| l.starts_with("100644 blob ")),
        "{modes}"
    );
    let raw = Command::new("git")
        .args(["cat-file", "blob", "main:src/b c.txt"])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert_eq!(raw.stdout, odd, "bytes changed on the way");
    assert!(!repo.join("hooks").exists() && git(&repo, &["remote"]).is_empty());
    assert_eq!(left_over(d.path()), [ID]);
    assert_eq!(f.ids().unwrap(), [ID]);
    assert_eq!(f.facts(ID).unwrap().get("name").as_str(), Some("Garden"));
}

#[test]
fn an_empty_folder_has_a_commit_to_start_from() {
    let (_d, f) = made(&[]);
    let repo = f.repo(ID).unwrap();
    assert_eq!(git(&repo, &["ls-tree", "-r", "main"]), "");
    assert_eq!(git(&repo, &["rev-list", "--count", "main"]), "1");
}

#[test]
fn what_cannot_be_made_whole_leaves_nothing() {
    let d = tempfile::tempdir().unwrap();
    let f = Folders::new(d.path(), Git::default());
    for bad in [
        &["ok.md", "../up.md"][..],
        &["ok.md", "/abs"],
        &["a", "a/b"],
        &["a.md", "a.md"],
        &["x//y"],
        // git takes no such name: what it stored is then not what was asked for.
        &["ok.md", ".git/config"],
    ] {
        let files: Vec<File<'_>> = bad.iter().map(|path| File { path, bytes: b"x" }).collect();
        assert!(f.create(ID, &files, &facts()).is_err(), "{bad:?}");
        assert!(
            left_over(d.path()).is_empty(),
            "{bad:?}: {:?}",
            left_over(d.path())
        );
        assert!(!d.path().join("up.md").exists());
    }
    // A git that fails, too.
    let broken = Git {
        program: "false".into(),
        ..Git::default()
    };
    let f = Folders::new(d.path(), broken);
    assert!(f.create(ID, &[], &facts()).is_err());
    assert!(left_over(d.path()).is_empty());
}

#[test]
fn a_link_in_the_place_of_the_folders_is_not_followed() {
    let d = tempfile::tempdir().unwrap();
    let away = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(away.path(), d.path().join(DIR)).unwrap();
    let f = Folders::new(d.path(), Git::default());
    assert!(f.create(ID, &[], &facts()).is_err());
    assert_eq!(std::fs::read_dir(away.path()).unwrap().count(), 0);
}

#[test]
fn ids_are_ids_and_nothing_else_is_looked_up() {
    let (_d, f) = made(&[]);
    for bad in [
        "",
        "f_",
        "..",
        "f_../../x",
        "F_0123456789abcdef0123456789abcdef",
        "f_0123456789abcdef0123456789abcdeg",
    ] {
        assert!(
            !valid_id(bad)
                && f.repo(bad).is_err()
                && f.facts(bad).is_err()
                && f.take_out(bad).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn taken_out_is_gone_at_once_and_deleted_after_a_week() {
    let (d, f) = made(&[("a.md", b"a")]);
    f.take_out(ID).unwrap();
    assert!(f.repo(ID).is_err() && f.ids().unwrap().is_empty());
    let days = |n: u64| SystemTime::now() + Duration::from_secs(n * 86_400);
    f.sweep(days(6));
    assert_eq!(left_over(d.path()).len(), 1);
    f.sweep(days(8));
    assert!(left_over(d.path()).is_empty());
}

fn spaces(d: &Path, trees: &Path) -> Workspaces {
    Workspaces::new(Options {
        dir: d.to_string_lossy().into_owned(),
        tree_root: Some(trees.to_string_lossy().into_owned()),
        owner: None,
        noevia: None,
        mode: None,
        epoch: "qa".into(),
        change_max_buffer: None,
    })
}

fn claim(ws: &Workspaces, repo: &Path) -> PathBuf {
    let repo = repo.to_string_lossy().into_owned();
    let record = ws
        .claim(Claim {
            task_id: TASK,
            repo_path: &repo,
            branch: None,
            capabilities: &[],
            domains: &[],
            pinned: &[],
        })
        .unwrap();
    PathBuf::from(record.get("path").as_str().unwrap())
}

#[test]
fn a_tasks_tree_stands_alone_and_its_work_comes_back() {
    let (d, f) = made(&[("a.md", b"a")]);
    let trees = tempfile::tempdir().unwrap();
    let repo = f.repo(ID).unwrap();
    // Work of an earlier task nobody accepted yet.
    let main = git(&repo, &["rev-parse", "main"]);
    git(&repo, &["branch", "noevia/task-earlier", &main]);
    let ws = spaces(d.path(), trees.path());
    let tree = claim(&ws, &repo);
    assert!(!tree.join(".git/objects/info/alternates").exists());
    let config = std::fs::read_to_string(tree.join(".git/config")).unwrap();
    let account = d.path().to_string_lossy().into_owned();
    assert!(!config.contains(&account), "{config}");
    let everything = Command::new("grep")
        .args(["-rlF", &account, "."])
        .current_dir(&tree)
        .output()
        .unwrap();
    assert!(
        everything.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&everything.stdout)
    );
    assert_eq!(
        git(&tree, &["branch", "--all", "--format=%(refname:short)"])
            .lines()
            .filter(|b| b.contains("earlier"))
            .count(),
        0
    );
    std::fs::write(tree.join("a.md"), "changed").unwrap();
    let released = ws.release(TASK, false).unwrap();
    assert_eq!(
        released.get("status").as_str(),
        Some("released"),
        "{released:?}"
    );
    let branch = format!("noevia/task-{TASK}");
    assert_eq!(git(&repo, &["show", &format!("{branch}:a.md")]), "changed");
    assert_eq!(
        git(&repo, &["rev-parse", "main"]),
        main,
        "main moves only when it is accepted"
    );
}

#[test]
fn a_tree_that_starts_to_borrow_is_not_taken_back() {
    let (d, f) = made(&[("a.md", b"a")]);
    let trees = tempfile::tempdir().unwrap();
    let repo = f.repo(ID).unwrap();
    let ws = spaces(d.path(), trees.path());
    let tree = claim(&ws, &repo);
    // Even the line another kind of tree may have.
    let info = tree.join(".git/objects/info");
    std::fs::create_dir_all(&info).unwrap();
    std::fs::write(
        info.join("alternates"),
        format!("{}/objects\n", repo.display()),
    )
    .unwrap();
    let released = ws.release(TASK, false).unwrap();
    assert_eq!(
        released.get("status").as_str(),
        Some("stuck"),
        "{released:?}"
    );
}

#[test]
fn a_name_as_long_as_the_disk_allows_can_be_made() {
    let name = format!("{}.md", "\u{6f22}".repeat(84));
    assert_eq!(name.len(), 255);
    made(&[("ok.md", b"ok"), (&name, b"x")]);
}

#[test]
fn half_made_goes_at_the_start_and_otherwise_after_an_hour() {
    let (d, f) = made(&[("a.md", b"a")]);
    let half = d.path().join(DIR).join(format!(".new-{ID}"));
    std::fs::create_dir(&half).unwrap();
    f.sweep(SystemTime::now());
    assert!(half.exists(), "somebody may be at it");
    std::thread::sleep(Duration::from_millis(20));
    f.sweep_at_start();
    assert_eq!(left_over(d.path()), [ID]);
}
