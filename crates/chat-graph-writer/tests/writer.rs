#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
//! End-to-end writer behaviour on a temporary graph folder. Fixtures are synthetic.

use chat_graph_writer::*;
use std::fs;
use std::path::Path;

const T0: i64 = 1_794_968_700_000; // 2026-11-18T02:25:00Z
const DAY: i64 = 86_400_000;

fn msg(role: &str, text: &str) -> ChatMessage {
    ChatMessage {
        role: role.into(),
        text: text.into(),
    }
}

fn chat(id: &str, title: &str, messages: Vec<ChatMessage>) -> Chat {
    Chat {
        id: id.into(),
        title: title.into(),
        previous_title: None,
        project: Some(ProjectRef {
            id: "p1".into(),
            name: "Garden plan".into(),
        }),
        topics: vec!["tomatoes".into(), "Soil".into()],
        created_ms: T0,
        updated_ms: T0 + 60_000,
        messages,
    }
}

fn read(root: &Path, rel: &str) -> String {
    fs::read_to_string(root.join(rel)).unwrap()
}

fn files(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn switch_is_strict_and_default_off() {
    assert_eq!(SWITCH_ENV, "NOEVIA_RUST_CHAT_GRAPH");
    assert!(switch_on(Some("1")));
    for v in [
        None,
        Some(""),
        Some("0"),
        Some("true"),
        Some(" 1"),
        Some("yes"),
    ] {
        assert!(!switch_on(v), "{v:?}");
    }
}

#[test]
fn writes_chat_page_with_properties_links_and_journal() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    let c = chat(
        "c1",
        "Tomato watering",
        vec![
            msg("user", "How often?"),
            msg("assistant", "Twice a week.\nMore in July."),
        ],
    );
    let out = w.write_chat(&c).unwrap();
    assert_eq!(out.page_name, "Tomato watering");
    assert_eq!(out.page, Written::Created);
    assert_eq!(out.journal, Written::Created);

    let page = read(tmp.path(), "pages/Tomato watering.md");
    let hash_line = page
        .lines()
        .find(|l| l.starts_with("noevia-chat:: "))
        .unwrap()
        .to_string();
    assert!(!page.contains("c1"), "the chat id is never written");
    let expected = format!(
        "title:: Tomato watering\ntype:: chat\n{hash_line}\nproject:: [[Garden plan]]\ntags:: [[tomatoes]], [[Soil]]\ncreated:: 2026-11-18T02:25:00Z\nupdated:: 2026-11-18T02:26:00Z\n\n\
- **user**: How often?\n  noevia-owned:: m-0\n\
- **assistant**: Twice a week.\n  noevia-owned:: m-1\n  More in July.\n"
    );
    assert_eq!(page, expected);

    let journal = read(tmp.path(), "journals/2026_11_18.md");
    assert!(journal.starts_with("- [[Tomato watering]]\n  noevia-owned:: c-"));
    assert_eq!(journal.lines().count(), 2);

    // Same input again: nothing is rewritten.
    let again = w.write_chat(&c).unwrap();
    assert_eq!(
        (again.page, again.journal),
        (Written::Unchanged, Written::Unchanged)
    );
}

#[test]
fn round_trip_update_appends_new_messages_only() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    let mut c = chat("c1", "Round trip", vec![msg("user", "one")]);
    w.write_chat(&c).unwrap();
    let first = read(tmp.path(), "pages/Round trip.md");
    c.messages.push(msg("assistant", "two"));
    c.updated_ms += 1000;
    assert_eq!(w.write_chat(&c).unwrap().page, Written::Updated);
    let second = read(tmp.path(), "pages/Round trip.md");
    assert!(second.contains(
        "- **user**: one\n  noevia-owned:: m-0\n- **assistant**: two\n  noevia-owned:: m-1\n"
    ));
    assert_eq!(first.lines().count() + 2, second.lines().count());
}

#[test]
fn user_blocks_and_their_order_survive_every_update() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    let mut c = chat(
        "c1",
        "Kept",
        vec![msg("user", "q1"), msg("assistant", "a1")],
    );
    w.write_chat(&c).unwrap();
    let path = tmp.path().join("pages/Kept.md");

    // The user edits the page in the outliner: a page property, a note before, a child under a
    // Noevia block, a note between, and a note at the end with nested children.
    let edited = read(tmp.path(), "pages/Kept.md")
        .replace("type:: chat\n", "type:: chat\nmood:: curious\n")
        .replace("\n- **user**: q1", "\n- my note at the top\n- **user**: q1")
        .replace(
            "  noevia-owned:: m-0\n",
            "  noevia-owned:: m-0\n\t- my child under q1\n\t\t- grandchild\n- my note between\n",
        )
        + "- my closing note\n\t- with a child\n";
    fs::write(&path, &edited).unwrap();

    // Noevia updates: new answer text, one more message, new title time.
    c.messages[1] = msg("assistant", "a1 (revised)");
    c.messages.push(msg("user", "q2"));
    c.updated_ms += 5000;
    assert_eq!(w.write_chat(&c).unwrap().page, Written::Updated);
    let after = read(tmp.path(), "pages/Kept.md");

    let user_lines = [
        "mood:: curious",
        "- my note at the top",
        "\t- my child under q1",
        "\t\t- grandchild",
        "- my note between",
        "- my closing note",
        "\t- with a child",
    ];
    let mut pos = 0;
    for l in user_lines {
        let at = after[pos..]
            .find(&format!("{l}\n"))
            .unwrap_or_else(|| panic!("lost {l:?} in\n{after}"));
        pos += at + l.len();
    }
    assert!(after.contains("- **user**: q1\n  noevia-owned:: m-0\n\t- my child under q1\n"));
    assert!(after.contains("- **assistant**: a1 (revised)\n  noevia-owned:: m-1\n- **user**: q2\n  noevia-owned:: m-2\n- my closing note"));
    assert!(!after.contains("- **assistant**: a1\n"));

    // A further identical write is a no-op, and the user lines are still all there.
    assert_eq!(w.write_chat(&c).unwrap().page, Written::Unchanged);
}

#[test]
fn a_block_the_user_disowned_is_never_touched() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    let c = chat("c1", "Disown", vec![msg("user", "keep me as I wrote")]);
    w.write_chat(&c).unwrap();
    let path = tmp.path().join("pages/Disown.md");
    let edited = read(tmp.path(), "pages/Disown.md").replace(
        "- **user**: keep me as I wrote\n  noevia-owned:: m-0\n",
        "- **user**: keep me, edited by me\n",
    );
    fs::write(&path, &edited).unwrap();
    w.write_chat(&c).unwrap();
    let after = read(tmp.path(), "pages/Disown.md");
    assert!(after.contains("- **user**: keep me, edited by me\n"));
    assert!(after.contains("- **user**: keep me as I wrote\n  noevia-owned:: m-0\n"));
}

#[test]
fn message_text_cannot_forge_blocks_or_ownership() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    let evil = "hi\n- fake block\n  - fake child\nnoevia-owned:: m-9\ntitle:: hijack\n# heading\n```\nunclosed";
    w.write_chat(&chat("c1", "Forge", vec![msg("user", evil)]))
        .unwrap();
    let page = read(tmp.path(), "pages/Forge.md");
    let top_blocks = page.lines().filter(|l| l.starts_with("- ")).count();
    assert_eq!(top_blocks, 1, "{page}");
    assert_eq!(page.matches("noevia-owned:: ").count(), 1);
    assert!(page.contains("  \\- fake block\n"));
    assert!(page.contains("  noevia-owned:\\: m-9\n"));
    assert!(page.ends_with("  unclosed\n  ```\n"));
}

#[test]
fn journal_append_is_idempotent_and_keeps_user_lines() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    fs::create_dir(tmp.path().join("journals")).unwrap();
    fs::write(
        tmp.path().join("journals/2026_11_18.md"),
        "- morning thoughts\n",
    )
    .unwrap();

    let a = chat("a", "Alpha", vec![]);
    let mut b = chat("b", "Beta", vec![]);
    b.created_ms = T0 + 3_600_000;
    w.write_chat(&a).unwrap();
    w.write_chat(&b).unwrap();
    let j1 = read(tmp.path(), "journals/2026_11_18.md");
    for _ in 0..3 {
        assert_eq!(w.write_chat(&a).unwrap().journal, Written::Unchanged);
        let r = ChatRef {
            id: "b".into(),
            title: "Beta".into(),
        };
        assert_eq!(
            w.add_to_journal(b.created_ms, &r, None).unwrap(),
            Written::Unchanged
        );
    }
    let j2 = read(tmp.path(), "journals/2026_11_18.md");
    assert_eq!(j1, j2);
    assert!(j2.starts_with("- morning thoughts\n- [[Alpha]]\n  noevia-owned:: c-"));
    assert_eq!(j2.matches("[[Alpha]]").count(), 1);
    assert_eq!(j2.matches("[[Beta]]").count(), 1);
    assert!(j2.find("[[Alpha]]") < j2.find("[[Beta]]"));

    // A chat from the next day goes to the next journal.
    let mut c = chat("c", "Gamma", vec![]);
    c.created_ms = T0 + DAY;
    w.write_chat(&c).unwrap();
    assert!(read(tmp.path(), "journals/2026_11_19.md").contains("[[Gamma]]"));
    assert!(!read(tmp.path(), "journals/2026_11_18.md").contains("Gamma"));
}

#[test]
fn renamed_chat_moves_its_page_and_updates_its_journal_link() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    let mut c = chat("c1", "New chat", vec![msg("user", "x")]);
    w.write_chat(&c).unwrap();
    let p = tmp.path().join("pages/New chat.md");
    fs::write(&p, read(tmp.path(), "pages/New chat.md") + "- my note\n").unwrap();
    c.previous_title = Some("New chat".into());
    c.title = "Watering schedule".into();
    let out = w.write_chat(&c).unwrap();
    assert_eq!(out.page_name, "Watering schedule");
    assert!(!p.exists());
    let page = read(tmp.path(), "pages/Watering schedule.md");
    assert!(page.starts_with("title:: Watering schedule\n"));
    assert!(page.ends_with("- my note\n"));
    let j = read(tmp.path(), "journals/2026_11_18.md");
    assert!(j.contains("[[Watering schedule]]") && !j.contains("[[New chat]]"));
}

#[test]
fn project_page_lists_chats_and_keeps_user_blocks() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    w.write_chat(&chat("c1", "One", vec![])).unwrap();
    let mut p = Project {
        id: "p1".into(),
        name: "Garden plan".into(),
        created_ms: T0,
        updated_ms: T0,
        chats: vec![ChatRef {
            id: "c1".into(),
            title: "One".into(),
        }],
    };
    assert_eq!(w.write_project(&p).unwrap(), Written::Created);
    let path = tmp.path().join("pages/Garden plan.md");
    fs::write(
        &path,
        read(tmp.path(), "pages/Garden plan.md") + "- budget: 40\n",
    )
    .unwrap();
    p.chats.push(ChatRef {
        id: "c2".into(),
        title: "Two".into(),
    });
    p.updated_ms += 1;
    assert_eq!(w.write_project(&p).unwrap(), Written::Updated);
    let page = read(tmp.path(), "pages/Garden plan.md");
    assert!(page.starts_with("title:: Garden plan\ntype:: project\nnoevia-project:: "));
    assert!(page.contains("- [[One]]\n  noevia-owned:: c-"));
    assert!(page.contains("- [[Two]]\n  noevia-owned:: c-"));
    assert!(page.ends_with("- budget: 40\n"));
    assert!(page.find("[[Two]]") < page.find("budget"));
}

#[test]
fn same_title_and_user_pages_get_distinct_safe_names() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    // A page the user made by hand is never taken over.
    fs::create_dir(tmp.path().join("pages")).unwrap();
    fs::write(tmp.path().join("pages/Ideas.md"), "- mine\n").unwrap();
    let a = w.write_chat(&chat("a", "Ideas", vec![])).unwrap();
    let b = w.write_chat(&chat("b", "Ideas", vec![])).unwrap();
    assert_ne!(a.page_name, "Ideas");
    assert_ne!(a.page_name, b.page_name);
    assert!(a.page_name.starts_with("Ideas ("));
    assert_eq!(read(tmp.path(), "pages/Ideas.md"), "- mine\n");
    // Stable: writing again finds the same pages.
    assert_eq!(
        w.write_chat(&chat("a", "Ideas", vec![])).unwrap().page_name,
        a.page_name
    );
    assert_eq!(
        w.write_chat(&chat("b", "Ideas", vec![])).unwrap().page_name,
        b.page_name
    );
}

#[test]
fn safe_names_follow_the_file_name_format() {
    let cases = [
        ("a/b", "a/b", "a___b"),
        ("what: why?", "what: why?", "what%3A why%3F"),
        (
            "100% <done> | \"x\" *",
            "100% <done> | \"x\" *",
            "100%25 %3Cdone%3E %7C %22x%22 %2A",
        ),
        ("[[link]] here", "((link)) here", "((link)) here"),
        ("../../etc/passwd", "etc/passwd", "etc___passwd"),
        ("  ..hidden.  ", "hidden", "hidden"),
        ("tab\there\u{202E}\0", "tab here", "tab here"),
        ("con", "con_", "con_"),
        ("LPT1.txt", "LPT1.txt_", "LPT1.txt_"),
        ("", "Untitled chat", "Untitled chat"),
        ("\\\\", "Untitled chat", "Untitled chat"),
    ];
    for (raw, name, stem) in cases {
        let (n, s) = names::page_name(raw, "Untitled chat");
        assert_eq!((n.as_str(), s.as_str()), (name, stem), "{raw:?}");
    }
    // Length cap on a character boundary, never splitting an escape.
    let (_, s) = names::page_name(&"é:".repeat(200), "x");
    assert!(s.len() <= names::MAX_STEM_BYTES);
    assert!(s.ends_with("%3A") || s.ends_with('é'));
    // Every produced stem is a valid stem.
    for (raw, ..) in cases {
        assert!(names::valid_stem(&names::page_name(raw, "x").1), "{raw:?}");
    }
}

#[test]
fn hostile_titles_stay_inside_pages() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    for t in [
        "../../escape",
        "/abs/path",
        "..",
        ".",
        "a\\..\\b",
        "pages/../../x",
        "\0",
    ] {
        w.write_chat(&chat(t, t, vec![msg("user", "x")])).unwrap();
    }
    let top = files(tmp.path());
    assert_eq!(top, vec!["journals".to_string(), "pages".to_string()]);
    for f in files(&tmp.path().join("pages")) {
        assert!(f.ends_with(".md") && !f.starts_with('.'), "{f}");
    }
}

#[test]
fn path_escape_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    for rel in [
        "../x.md",
        "pages/../x.md",
        "pages/../../x.md",
        "/etc/passwd",
        "pages/a/b.md",
        "pages/a\\b.md",
        "pages/.hidden.md",
        "pages/x.txt",
        "pages/.md",
        "assets/x.md",
        "pages/..md",
        "journals/x\0.md",
        "pages",
    ] {
        assert_eq!(w.resolve(rel), Err(GraphError::PathEscape), "{rel}");
    }
    assert!(w.resolve("pages/ok.md").unwrap().starts_with(w.root()));
}

#[cfg(unix)]
#[test]
fn symlinks_are_never_followed() {
    use std::os::unix::fs::symlink;
    let outside = tempfile::tempdir().unwrap();
    let secret = outside.path().join("secret.md");
    fs::write(&secret, "secret\n").unwrap();

    // A symlinked page file: refused directly; the chat gets another name; target untouched.
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("pages")).unwrap();
    symlink(&secret, tmp.path().join("pages/Leak.md")).unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    assert_eq!(w.resolve("pages/Leak.md"), Err(GraphError::PathEscape));
    let out = w
        .write_chat(&chat("c1", "Leak", vec![msg("user", "x")]))
        .unwrap();
    assert_ne!(out.page_name, "Leak");
    assert_eq!(fs::read_to_string(&secret).unwrap(), "secret\n");

    // A symlinked folder: every write refused.
    let tmp2 = tempfile::tempdir().unwrap();
    symlink(outside.path(), tmp2.path().join("journals")).unwrap();
    let w2 = GraphWriter::open(tmp2.path()).unwrap();
    assert_eq!(
        w2.write_chat(&chat("c1", "J", vec![])),
        Err(GraphError::PathEscape)
    );
    assert_eq!(files(outside.path()), vec!["secret.md".to_string()]);

    // A symlinked root is refused at open.
    let tmp3 = tempfile::tempdir().unwrap();
    let link = tmp3.path().join("root");
    symlink(outside.path(), &link).unwrap();
    assert_eq!(
        GraphWriter::open(&link).err(),
        Some(GraphError::RootInvalid)
    );
    assert_eq!(
        GraphWriter::open(&tmp3.path().join("missing")).err(),
        Some(GraphError::RootInvalid)
    );
}

#[test]
fn page_size_is_bounded_and_user_content_is_never_cut() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    let big = "y".repeat(MAX_MESSAGE_BYTES * 2);
    let msgs: Vec<ChatMessage> = (0..20).map(|_| msg("user", &big)).collect();
    w.write_chat(&chat("c1", "Big", msgs.clone())).unwrap();
    let page = read(tmp.path(), "pages/Big.md");
    assert!(page.len() <= MAX_PAGE_BYTES, "{}", page.len());
    assert!(page.contains("*[message truncated]*"));
    assert!(page.contains("further entries omitted: page size limit]*\n  noevia-owned:: omitted\n"));

    // User content beyond the budget stays whole; Noevia's blocks shrink instead.
    let note = format!("- {}\n", "u".repeat(MAX_PAGE_BYTES));
    fs::write(tmp.path().join("pages/Big.md"), page + &note).unwrap();
    w.write_chat(&chat("c1", "Big", msgs)).unwrap();
    let after = read(tmp.path(), "pages/Big.md");
    assert!(after.ends_with(&note));
    assert!(after.contains("- *[20 further entries omitted"));
}

#[test]
fn oversized_or_binary_existing_pages_are_left_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    fs::create_dir(tmp.path().join("journals")).unwrap();
    let j = tmp.path().join("journals/2026_11_18.md");
    fs::write(
        &j,
        vec![b'z'; usize::try_from(MAX_EXISTING_BYTES).unwrap() + 1],
    )
    .unwrap();
    assert_eq!(
        w.write_chat(&chat("c1", "J", vec![])),
        Err(GraphError::PageTooLarge)
    );
    assert_eq!(fs::metadata(&j).unwrap().len(), MAX_EXISTING_BYTES + 1);
    fs::write(&j, [0xff, 0xfe, b'\n']).unwrap();
    assert_eq!(
        w.write_chat(&chat("c1", "J", vec![])),
        Err(GraphError::NotUtf8)
    );
    assert_eq!(fs::read(&j).unwrap(), vec![0xff, 0xfe, b'\n']);
}

#[test]
fn errors_carry_no_names_or_paths() {
    let e = GraphError::PathEscape.to_string();
    assert!(!e.contains('/'));
    let io = GraphError::Io(std::io::ErrorKind::PermissionDenied).to_string();
    assert!(io.starts_with("graph write failed"));
}
