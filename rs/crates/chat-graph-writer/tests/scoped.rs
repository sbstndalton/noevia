#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
//! Scope roots (Brain v2, PR 2b): one folder per scope, nothing crosses. Synthetic graphs only.

use chat_graph_writer::root::{id_suffix, project_folder, slug, Brain, Place};
use chat_graph_writer::{
    Chat, ChatMessage, GraphError, ReadLimits, Relation, Target, DEFAULT_LOCK_WAIT,
};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

const T0: i64 = 1_794_968_700_000; // 2026-11-18T02:25:00Z (journal 2026_11_18)

fn put(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn brain() -> (tempfile::TempDir, Brain) {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("Noevia Brain");
    fs::create_dir(&dir).unwrap();
    let b = Brain::new(&dir);
    (t, b)
}

/// The folders (not the lock file) directly under `dir`.
fn dirs(dir: &Path) -> usize {
    fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_dir())
        .count()
}

fn project<'a>(id: &'a str, name: &'a str) -> Place<'a> {
    Place::Project { id, name }
}

fn page_names(b: &Brain, place: &Place<'_>, page: &str) -> Vec<(Relation, String)> {
    let ctx = b
        .reader(place)
        .unwrap()
        .read_context(
            &Target::Page { name: page.into() },
            T0,
            &ReadLimits::default(),
        )
        .unwrap();
    ctx.pages
        .into_iter()
        .map(|p| (p.relation, p.name))
        .collect()
}

fn chat(id: &str) -> Chat {
    Chat {
        id: id.into(),
        title: format!("Chat {id}"),
        previous_title: None,
        project: None,
        topics: Vec::new(),
        created_ms: T0,
        updated_ms: T0,
        messages: vec![ChatMessage {
            id: "m1".into(),
            role: "user".into(),
            text: "hello".into(),
        }],
    }
}

#[test]
fn folders_are_found_by_the_id_hash_and_survive_a_rename() {
    let (_t, b) = brain();
    let w = b.writer(&project("p-1", "Garden Shed!")).unwrap();
    let first = w.root().to_path_buf();
    assert!(first.ends_with(project_folder("p-1", "Garden Shed!")));
    assert!(first
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("garden-shed--"));
    // Another name for the same project id: the same folder, not a second one.
    let again = b.writer(&project("p-1", "Renamed")).unwrap();
    assert_eq!(again.root(), first);
    assert_eq!(b.reader(&project("p-1", "x")).unwrap().root(), first);
    let other = b.writer(&project("p-2", "Garden Shed!")).unwrap();
    assert_ne!(other.root(), first);
    assert_eq!(dirs(&b.dir().join("projects")), 2);
    // Global is its own folder; the reader makes nothing.
    assert!(b.reader(&Place::Global).is_err());
    assert!(!b.dir().join("global").exists());
    let g = b.writer(&Place::Global).unwrap();
    assert_eq!(g.root(), b.dir().join("global").canonicalize().unwrap());
    // The v1 place is the brain folder itself.
    assert_eq!(
        b.writer(&Place::Legacy).unwrap().root(),
        b.dir().canonicalize().unwrap()
    );
}

#[test]
fn a_name_cannot_put_a_path_in_the_way() {
    assert_eq!(slug("../../etc/passwd"), "etc-passwd");
    assert_eq!(slug(".."), "project");
    assert_eq!(slug(""), "project");
    assert_eq!(slug("  Ünï  Cödé "), "n-c-d");
    assert_eq!(slug(&"a".repeat(100)).len(), 40);
    let (_t, b) = brain();
    for name in ["../escape", "/abs/path", "a/b\\c", "..", "\0"] {
        let w = b.writer(&project("p-1", name)).unwrap();
        assert!(
            w.root()
                .starts_with(b.dir().canonicalize().unwrap().join("projects")),
            "{name}"
        );
    }
}

#[test]
fn project_a_cannot_read_project_b_through_links_backlinks_or_the_journal() {
    let (_t, b) = brain();
    let a = b
        .writer(&project("p-a", "Alpha"))
        .unwrap()
        .root()
        .to_path_buf();
    let bb = b
        .writer(&project("p-b", "Beta"))
        .unwrap()
        .root()
        .to_path_buf();
    for (root, who) in [(&a, "alpha"), (&bb, "beta")] {
        put(
            root,
            "pages/Shared.md",
            &format!("- shared page of {who}\n"),
        );
        put(
            root,
            "pages/Note.md",
            &format!("- {who} note about [[Shared]] #tag\n"),
        );
        put(
            root,
            "journals/2026_11_18.md",
            &format!("- journal of {who}\n"),
        );
    }
    put(&bb, "pages/Beta secret.md", "- hidden in beta [[Shared]]\n");
    let ctx = b
        .reader(&project("p-a", "Alpha"))
        .unwrap()
        .read_context(
            &Target::Page {
                name: "Note".into(),
            },
            T0,
            &ReadLimits::default(),
        )
        .unwrap();
    let text: String = ctx
        .pages
        .iter()
        .flat_map(|p| p.user_blocks.iter().chain(&p.noevia_blocks).cloned())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("alpha note"), "{text}");
    assert!(text.contains("journal of alpha"), "{text}");
    assert!(!text.contains("beta"), "{text}");
    assert!(!text.contains("Beta secret"), "{text}");
    let names = page_names(&b, &project("p-a", "Alpha"), "Shared");
    assert!(names.iter().all(|(_, n)| n != "Beta secret"), "{names:?}");
    // The other direction, and the global scope sees neither.
    let names = page_names(&b, &project("p-b", "Beta"), "Shared");
    assert!(names
        .iter()
        .any(|(r, n)| *r == Relation::Backlink && n == "Beta secret"));
    b.writer(&Place::Global).unwrap();
    assert!(page_names(&b, &Place::Global, "Shared").is_empty());
    // A project that has no folder is not readable (and the read makes nothing).
    assert!(b.reader(&project("p-none", "Nothing")).is_err());
    assert_eq!(dirs(&b.dir().join("projects")), 2);
}

#[test]
fn a_chat_written_to_a_project_lands_only_in_that_project() {
    let (_t, b) = brain();
    let w = b
        .writer(&project("p-a", "Alpha"))
        .unwrap()
        .with_lock_wait(DEFAULT_LOCK_WAIT);
    w.write_chat(&chat("c1")).unwrap();
    let other = b.writer(&project("p-b", "Beta")).unwrap();
    assert!(
        !other.root().join("pages").exists()
            || fs::read_dir(other.root().join("pages")).unwrap().count() == 0
    );
    assert!(w.root().join("pages").is_dir());
    assert!(w.root().join("journals/2026_11_18.md").is_file());
    assert!(!b.dir().join("pages").exists());
}

#[test]
fn symlinks_cannot_move_a_scope_to_another_folder() {
    let (t, b) = brain();
    let a = b
        .writer(&project("p-a", "Alpha"))
        .unwrap()
        .root()
        .to_path_buf();
    put(&a, "pages/Secret.md", "- alpha only\n");
    // `projects/<slug>--<hash of p-b>` is a link to Alpha's folder.
    let projects = b.dir().join("projects");
    symlink(&a, projects.join(project_folder("p-b", "Beta"))).unwrap();
    // The link is skipped when the folder is searched for (it holds no marker of p-b's id), and a writer
    // will not make a folder in its place.
    assert_eq!(
        b.reader(&project("p-b", "Beta")).unwrap_err(),
        GraphError::RootInvalid
    );
    assert_eq!(
        b.writer(&project("p-b", "Beta")).unwrap_err(),
        GraphError::PathEscape
    );
    // `global` is a link to a folder outside the brain.
    let outside = t.path().join("outside");
    fs::create_dir(&outside).unwrap();
    symlink(&outside, b.dir().join("global")).unwrap();
    assert_eq!(
        b.writer(&Place::Global).unwrap_err(),
        GraphError::PathEscape
    );
    assert!(b.reader(&Place::Global).is_err());
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    // `projects` itself a link: nothing is found or made through it.
    let (t2, b2) = brain();
    let outside2 = t2.path().join("outside2");
    fs::create_dir(&outside2).unwrap();
    symlink(&outside2, b2.dir().join("projects")).unwrap();
    assert_eq!(
        b2.writer(&project("p-a", "Alpha")).unwrap_err(),
        GraphError::PathEscape
    );
    assert_eq!(
        b2.reader(&project("p-a", "Alpha")).unwrap_err(),
        GraphError::PathEscape
    );
    assert_eq!(fs::read_dir(&outside2).unwrap().count(), 0);
}

#[test]
fn a_page_that_is_a_symlink_or_hard_link_into_another_scope_is_not_read() {
    let (_t, b) = brain();
    let a = b
        .writer(&project("p-a", "Alpha"))
        .unwrap()
        .root()
        .to_path_buf();
    let bb = b
        .writer(&project("p-b", "Beta"))
        .unwrap()
        .root()
        .to_path_buf();
    put(&bb, "pages/Beta secret.md", "- beta only\n");
    put(&bb, "pages/Beta hard.md", "- beta hard\n");
    fs::create_dir_all(a.join("pages")).unwrap();
    symlink(
        bb.join("pages/Beta secret.md"),
        a.join("pages/Looks mine.md"),
    )
    .unwrap();
    fs::hard_link(bb.join("pages/Beta hard.md"), a.join("pages/Hard mine.md")).unwrap();
    // Positive control: a regular page of Alpha's is read.
    put(&a, "pages/Regular.md", "- alpha regular\n");
    let ok = b
        .reader(&project("p-a", "Alpha"))
        .unwrap()
        .read_context(
            &Target::Page {
                name: "Regular".into(),
            },
            T0,
            &ReadLimits::default(),
        )
        .unwrap();
    assert!(format!("{ok:?}").contains("alpha regular"));
    for name in ["Looks mine", "Hard mine"] {
        let ctx = b
            .reader(&project("p-a", "Alpha"))
            .unwrap()
            .read_context(
                &Target::Page { name: name.into() },
                T0,
                &ReadLimits::default(),
            )
            .map(|c| format!("{c:?}"))
            .unwrap_or_default();
        assert!(
            !ctx.contains("beta only") && !ctx.contains("beta hard"),
            "{name}: {ctx}"
        );
    }
}

#[test]
fn folders_are_private_and_the_legacy_root_cannot_reach_a_project_by_name() {
    use std::os::unix::fs::PermissionsExt;
    let (_t, b) = brain();
    let w = b.writer(&project("p-b", "Beta")).unwrap();
    b.writer(&Place::Global).unwrap();
    put(w.root(), "pages/Beta secret.md", "- beta only\n");
    for dir in [
        b.dir().join("projects"),
        b.dir().join("global"),
        w.root().to_path_buf(),
    ] {
        let mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "{}", dir.display());
    }
    // The v1 place is the brain folder; a page name that walks down into a project's folder finds nothing.
    let folder = project_folder("p-b", "Beta");
    for name in [
        format!("projects/{folder}/pages/Beta secret"),
        format!("../Noevia Brain/projects/{folder}/pages/Beta secret"),
        format!("..%2Fprojects/{folder}/pages/Beta secret"),
    ] {
        let found = b
            .reader(&Place::Legacy)
            .unwrap()
            .read_context(&Target::Page { name }, T0, &ReadLimits::default())
            .map(|c| format!("{c:?}"))
            .unwrap_or_default();
        assert!(!found.contains("beta only"), "{found}");
    }
}

#[test]
fn two_first_writes_with_different_names_end_in_one_folder() {
    let (_t, b) = brain();
    // The state the race leaves: both names' folders exist.
    let first = b
        .writer(&project("p-1", "Alpha"))
        .unwrap()
        .root()
        .to_path_buf();
    fs::create_dir(b.dir().join("projects").join(project_folder("p-1", "Zed"))).unwrap();
    let again = b.writer(&project("p-1", "Zed")).unwrap();
    assert_eq!(again.root(), first);
    assert_eq!(b.reader(&project("p-1", "Zed")).unwrap().root(), first);
}

#[test]
fn the_folder_holds_its_id_and_an_empty_or_huge_id_names_no_project() {
    let (_t, b) = brain();
    let w = b.writer(&project("p-1", "Alpha")).unwrap();
    assert_eq!(
        fs::read_to_string(w.root().join(".noevia-project-id")).unwrap(),
        "p-1"
    );
    assert_eq!(id_suffix("p-1").len(), 32);
    assert_ne!(id_suffix("p-1"), id_suffix("p-2"));
    for id in ["".to_owned(), "x".repeat(2000)] {
        assert_eq!(
            b.writer(&project(&id, "Alpha")).unwrap_err(),
            GraphError::RootInvalid
        );
        assert_eq!(
            b.reader(&project(&id, "Alpha")).unwrap_err(),
            GraphError::RootInvalid
        );
    }
    assert_eq!(dirs(&b.dir().join("projects")), 1);
}

#[test]
fn a_folder_with_the_right_suffix_but_another_id_is_never_taken() {
    let (_t, b) = brain();
    let projects = b.dir().join("projects");
    fs::create_dir(&projects).unwrap();
    // A forced collision: the folder p-1 would get, holding another id's marker and a page.
    let planted = projects.join(project_folder("p-1", "Alpha"));
    put(&planted, "pages/Theirs.md", "- other id\n");
    fs::write(planted.join(".noevia-project-id"), "someone-else").unwrap();
    assert_eq!(
        b.writer(&project("p-1", "Alpha")).unwrap_err(),
        GraphError::ScopeMismatch
    );
    assert_eq!(
        b.reader(&project("p-1", "Alpha")).unwrap_err(),
        GraphError::RootInvalid
    );
    // Under another name p-1 gets its own folder and the planted one is untouched.
    let w = b.writer(&project("p-1", "Beta")).unwrap();
    assert_ne!(w.root(), planted.canonicalize().unwrap());
    assert!(planted.join("pages/Theirs.md").is_file());
    assert!(!w.root().join("pages/Theirs.md").exists());
    assert_eq!(b.reader(&project("p-1", "Alpha")).unwrap().root(), w.root());
    // A planted folder without a marker but with content is not claimed either.
    let unmarked = projects.join(project_folder("p-2", "Gamma"));
    put(&unmarked, "pages/Stray.md", "- stray\n");
    assert_eq!(
        b.writer(&project("p-2", "Gamma")).unwrap_err(),
        GraphError::ScopeMismatch
    );
    // ... but an empty one (a write that stopped before its marker) is.
    let empty = projects.join(project_folder("p-3", "Delta"));
    fs::create_dir(&empty).unwrap();
    assert!(b.writer(&project("p-3", "Delta")).is_ok());
    assert_eq!(
        fs::read_to_string(empty.join(".noevia-project-id")).unwrap(),
        "p-3"
    );
}

#[test]
fn a_planted_link_or_file_with_the_suffix_does_not_block_the_project() {
    let (t, b) = brain();
    let outside = t.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let projects = b.dir().join("projects");
    fs::create_dir(&projects).unwrap();
    let suffix = id_suffix("p-1");
    symlink(&outside, projects.join(format!("0--{suffix}"))).unwrap();
    fs::write(projects.join(format!("1--{suffix}")), "file").unwrap();
    let w = b.writer(&project("p-1", "Alpha")).unwrap();
    assert!(w
        .root()
        .starts_with(b.dir().canonicalize().unwrap().join("projects")));
    assert!(w.root().is_dir());
    assert_eq!(b.reader(&project("p-1", "Alpha")).unwrap().root(), w.root());
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
}

#[test]
fn a_symlinked_brain_folder_is_refused_for_global_and_project_scopes() {
    let t = tempfile::tempdir().unwrap();
    let real = t.path().join("real-brain");
    fs::create_dir(&real).unwrap();
    let link = t.path().join("Noevia Brain");
    symlink(&real, &link).unwrap();
    // The link as the server names it, with a trailing slash, and with a trailing `/.`.
    for spelling in [
        link.clone(),
        std::path::PathBuf::from(format!("{}/", link.display())),
        std::path::PathBuf::from(format!("{}/.", link.display())),
    ] {
        let b = Brain::new(&spelling);
        for place in [Place::Global, project("p-1", "Alpha")] {
            assert_eq!(
                b.writer(&place).unwrap_err(),
                GraphError::RootInvalid,
                "{spelling:?}"
            );
            assert_eq!(
                b.reader(&place).unwrap_err(),
                GraphError::RootInvalid,
                "{spelling:?}"
            );
        }
    }
    assert_eq!(fs::read_dir(&real).unwrap().count(), 0);
}

#[test]
fn concurrent_first_writes_of_one_project_end_in_one_folder() {
    for round in 0..20 {
        let (_t, b) = brain();
        let start = std::sync::Arc::new(std::sync::Barrier::new(4));
        let roots: Vec<_> = (0..4)
            .map(|i| {
                let b = b.clone();
                let start = start.clone();
                std::thread::spawn(move || {
                    start.wait();
                    b.writer(&project("p-1", &format!("Name {i}")))
                        .unwrap()
                        .root()
                        .to_path_buf()
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect();
        assert!(
            roots.iter().all(|r| *r == roots[0]),
            "round {round}: {roots:?}"
        );
        let dirs: Vec<_> = fs::read_dir(b.dir().join("projects"))
            .unwrap()
            .flatten()
            .filter(|e| e.path().is_dir())
            .collect();
        assert_eq!(dirs.len(), 1, "round {round}");
    }
}

#[test]
fn a_half_made_folder_and_a_stale_marker_temp_are_claimed_and_an_oversized_marker_is_refused() {
    let (_t, b) = brain();
    let projects = b.dir().join("projects");
    fs::create_dir(&projects).unwrap();
    // A write that stopped after writing its temp marker: only that file in the folder.
    let half = projects.join(project_folder("p-1", "Alpha"));
    fs::create_dir(&half).unwrap();
    fs::write(half.join(".noevia-project-id.tmp-1"), "p-1").unwrap();
    let w = b.writer(&project("p-1", "Alpha")).unwrap();
    assert_eq!(
        fs::read_to_string(w.root().join(".noevia-project-id")).unwrap(),
        "p-1"
    );
    assert!(!w.root().join(".noevia-project-id.tmp-1").exists());
    // A marker over the cap (a planted file) is never read whole and never trusted.
    let big = projects.join(project_folder("p-2", "Beta"));
    fs::create_dir(&big).unwrap();
    fs::write(big.join(".noevia-project-id"), "p".repeat(5000)).unwrap();
    assert_eq!(
        b.reader(&project("p-2", "Beta")).unwrap_err(),
        GraphError::RootInvalid
    );
    assert_eq!(
        b.writer(&project("p-2", "Beta")).unwrap_err(),
        GraphError::ScopeMismatch
    );
}
