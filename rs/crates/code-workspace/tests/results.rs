//! What is read out of a repository for its person, with a real git: exact bytes, exact names, nothing followed.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use code_workspace::folders::{File, Folders, DIR, MAIN};
use code_workspace::git::Git;
use code_workspace::results::{Kind, Object, Objects};
use js_json::JValue;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const ID: &str = "f_0123456789abcdef0123456789abcdef";

fn git(repo: &Path, args: &[&str], input: &[u8]) -> String {
    let mut git = Command::new("git")
        .args(["-c", "user.name=qa", "-c", "user.email=qa@example.invalid"])
        .args(args)
        .current_dir(repo)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    git.stdin.take().unwrap().write_all(input).unwrap();
    let out = git.wait_with_output().unwrap();
    assert!(out.status.success(), "{args:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn made(files: &[(&str, &[u8])]) -> (tempfile::TempDir, Folders, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let f = Folders::new(d.path(), Git::default());
    let files: Vec<File<'_>> = files.iter().map(|(path, bytes)| File { path, bytes }).collect();
    let facts = JValue::obj([("name", JValue::from("Garden"))]);
    f.create(ID, &files, &facts).unwrap();
    let repo = d.path().join(DIR).join(ID).join("repo.git");
    (d, f, repo)
}

/// A commit after `main` whose top holds these entries (`<mode> <type> <id>`, name) and no other.
fn commit(repo: &Path, entries: &[(String, &str)]) -> String {
    let tree: String = entries.iter().map(|(facts, name)| format!("{facts}\t{name}\0")).collect();
    let tree = git(repo, &["mktree", "-z"], tree.as_bytes());
    git(repo, &["commit-tree", &tree, "-p", MAIN, "-m", "qa"], b"")
}

fn blob(repo: &Path, mode: &str, bytes: &[u8]) -> String {
    format!("{mode} blob {}", git(repo, &["hash-object", "-w", "--stdin"], bytes))
}

fn paths(all: &[Object]) -> Vec<&str> {
    all.iter().map(|o| o.path.as_str()).collect()
}

fn read(objects: &Objects, all: &[Object]) -> Vec<Vec<u8>> {
    objects.read(&all.iter().collect::<Vec<_>>()).unwrap()
}

#[test]
fn a_folder_is_read_byte_for_byte() {
    let odd: Vec<u8> = (0..=255).chain(*b"\n\0\n").collect();
    let big = vec![b'x'; 3_000_000];
    let files: [(&str, &[u8]); 5] = [
        ("a b/\u{6f22} \"q\".md", b"beds\r\n"),
        ("big", &big),
        ("empty", b""),
        ("odd.bin", &odd),
        ("z", b"last"),
    ];
    let (_d, f, _) = made(&files);
    let objects = f.objects(ID).unwrap();
    let all = objects.list(&objects.tip(MAIN).unwrap()).unwrap();
    assert_eq!(paths(&all), files.map(|(p, _)| p));
    assert!(all.iter().all(|o| o.kind == Kind::File));
    assert_eq!(read(&objects, &all), files.map(|(_, b)| b.to_vec()));
    assert!(objects.list("main").is_err() && objects.tip("--all").is_err());
    // A size that isn't git's gets nothing.
    let mut wrong = all[4].clone();
    wrong.size += 1;
    assert!(objects.read(&[&wrong]).is_err());
}

#[test]
fn what_changed_and_what_is_gone_is_told_by_name() {
    let (_d, f, repo) = made(&[("a", b"1"), ("b", b"2"), ("c", b"3")]);
    let base = git(&repo, &["rev-parse", MAIN], b"");
    let head = commit(&repo, &[
        (blob(&repo, "100644", b"1"), "a"),
        (blob(&repo, "100755", b"new"), "b"),
        (blob(&repo, "120000", b"a"), "link"),
        (blob(&repo, "100644", b"4"), "\u{e9} d"),
    ]);
    let changed = f.objects(ID).unwrap().changed(&base, &head).unwrap();
    assert_eq!(paths(&changed.files), ["b", "link", "\u{e9} d"]);
    assert_eq!(changed.files[1].kind, Kind::Link);
    assert_eq!(changed.gone, ["c"]);
    assert!(changed.binary.is_empty());
    let head = commit(&repo, &[
        (blob(&repo, "100644", b"1"), "a"),
        (blob(&repo, "100644", b"text, and now \0 not"), "b"),
        (blob(&repo, "100644", b"-\t-\tb"), "c"),
        (blob(&repo, "100644", b"\x89PNG\0"), "p.png"),
    ]);
    let changed = f.objects(ID).unwrap().changed(&base, &head).unwrap();
    assert_eq!(changed.binary.into_iter().collect::<Vec<_>>(), ["b", "p.png"]);
}

#[test]
fn what_leads_out_is_seen_and_what_stays_in_is_not() {
    let (_d, f, repo) = made(&[("a", b"1")]);
    let objects = f.objects(ID).unwrap();
    let out = |entry: (String, &str)| {
        let head = commit(&repo, &[entry]);
        objects.leads_out(&objects.list(&head).unwrap()).unwrap()
    };
    assert!(!out((blob(&repo, "100644", b"/etc/passwd"), "a")));
    assert!(!out((blob(&repo, "120000", b"b"), "a")));
    assert!(out((blob(&repo, "120000", b"/etc/passwd"), "a")));
    assert!(out((blob(&repo, "120000", b"../a"), "a")));
    assert!(out((blob(&repo, "120000", &[b'x'; 5000]), "a")));
    let main = git(&repo, &["rev-parse", MAIN], b"");
    assert!(out((format!("160000 commit {main}"), "a")));
}
