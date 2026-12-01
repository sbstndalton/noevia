#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
//! End-to-end writer behaviour on a temporary graph folder. Fixtures are synthetic.

use chat_graph_writer::*;
use std::fs;
use std::path::Path;

const T0: i64 = 1_794_968_700_000; // 2026-11-18T02:25:00Z
const DAY: i64 = 86_400_000;

/// A message whose id is its text (tests that edit a message set the id themselves).
fn msg(role: &str, text: &str) -> ChatMessage {
    ChatMessage {
        id: text.into(),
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
- **user**: How often?\n  noevia-owned:: {k0}\n\
- **assistant**: Twice a week.\n  noevia-owned:: {k1}\n  More in July.\n",
        k0 = message_key("How often?"),
        k1 = message_key("Twice a week.\nMore in July."),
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
    assert!(second.contains(&format!(
        "- **user**: one\n  noevia-owned:: {}\n- **assistant**: two\n  noevia-owned:: {}\n",
        message_key("one"),
        message_key("two")
    )));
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
            &format!("  noevia-owned:: {}\n", message_key("q1")),
            &format!(
                "  noevia-owned:: {}\n\t- my child under q1\n\t\t- grandchild\n- my note between\n",
                message_key("q1")
            ),
        )
        + "- my closing note\n\t- with a child\n";
    fs::write(&path, &edited).unwrap();

    // Noevia updates: new answer text, one more message, new title time.
    c.messages[1].text = "a1 (revised)".into();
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
    assert!(after.contains(&format!(
        "- **user**: q1\n  noevia-owned:: {}\n\t- my child under q1\n",
        message_key("q1")
    )));
    assert!(after.contains(&format!(
        "- **assistant**: a1 (revised)\n  noevia-owned:: {}\n- **user**: q2\n  noevia-owned:: {}\n- my closing note",
        message_key("a1"),
        message_key("q2")
    )));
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
        &format!(
            "- **user**: keep me as I wrote\n  noevia-owned:: {}\n",
            message_key("keep me as I wrote")
        ),
        "- **user**: keep me, edited by me\n",
    );
    fs::write(&path, &edited).unwrap();
    w.write_chat(&c).unwrap();
    let after = read(tmp.path(), "pages/Disown.md");
    assert!(after.contains("- **user**: keep me, edited by me\n"));
    assert!(after.contains(&format!(
        "- **user**: keep me as I wrote\n  noevia-owned:: {}\n",
        message_key("keep me as I wrote")
    )));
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
    assert_eq!(top, vec![".noevia-graph.lock", "journals", "pages"]);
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

fn with_id(id: &str, role: &str, text: &str) -> ChatMessage {
    ChatMessage {
        id: id.into(),
        role: role.into(),
        text: text.into(),
    }
}

#[test]
fn outliner_block_properties_and_user_text_survive_updates() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    let mut c = chat(
        "c1",
        "Props",
        vec![with_id("1", "user", "q1"), with_id("2", "assistant", "a1")],
    );
    w.write_chat(&c).unwrap();
    let (k1, k2) = (message_key("1"), message_key("2"));
    let id_line = "  id:: 6571f0aa-1111-4222-8333-944445555666\n";
    // The outliner adds an id:: (block reference) and collapsed::; the user types a loose
    // column-0 line and a child.
    let edited = read(tmp.path(), "pages/Props.md")
        .replace(
            &format!("  noevia-owned:: {k1}\n"),
            &format!("  noevia-owned:: {k1}\n{id_line}"),
        )
        .replace(
            &format!("  noevia-owned:: {k2}\n"),
            &format!("  noevia-owned:: {k2}\n  collapsed:: true\nloose line of mine\n\t- child\n"),
        );
    fs::write(tmp.path().join("pages/Props.md"), &edited).unwrap();

    c.messages[0].text = "q1 edited upstream".into();
    c.messages[1].text = "a1 v2\nsecond line".into();
    c.updated_ms += 1;
    assert_eq!(w.write_chat(&c).unwrap().page, Written::Updated);
    let after = read(tmp.path(), "pages/Props.md");
    assert!(
        after.contains(&format!(
            "- **user**: q1 edited upstream\n  noevia-owned:: {k1}\n{id_line}- **assistant**: a1 v2\n  noevia-owned:: {k2}\n  collapsed:: true\n  second line\nloose line of mine\n\t- child\n"
        )),
        "{after}"
    );
    assert_eq!(w.write_chat(&c).unwrap().page, Written::Unchanged);

    // Journal blocks keep their id:: too, also when the link is rewritten (rename).
    let jp = tmp.path().join("journals/2026_11_18.md");
    let j = read(tmp.path(), "journals/2026_11_18.md");
    let j = j.replacen(
        "  noevia-owned:: c-",
        &format!("{id_line}  noevia-owned:: c-"),
        1,
    );
    fs::write(&jp, &j).unwrap();
    c.title = "Props renamed".into();
    w.write_chat(&c).unwrap();
    let j = read(tmp.path(), "journals/2026_11_18.md");
    assert!(
        j.starts_with("- [[Props renamed]]\n  noevia-owned:: c-"),
        "{j}"
    );
    assert_eq!(j.matches(id_line).count(), 1, "{j}");
    assert_eq!(j.lines().count(), 3);
}

#[test]
fn deleting_or_regenerating_a_message_keeps_notes_on_the_right_message() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    let mut c = chat(
        "c1",
        "Notes",
        vec![
            with_id("1", "user", "first question"),
            with_id("2", "assistant", "answer"),
            with_id("3", "user", "follow-up"),
        ],
    );
    w.write_chat(&c).unwrap();
    let (k2, k3) = (message_key("2"), message_key("3"));
    let edited = read(tmp.path(), "pages/Notes.md")
        .replace(
            &format!("  noevia-owned:: {k2}\n"),
            &format!("  noevia-owned:: {k2}\n\t- note on answer\n"),
        )
        .replace(
            &format!("  noevia-owned:: {k3}\n"),
            &format!("  noevia-owned:: {k3}\n\t- note on follow-up\n"),
        );
    fs::write(tmp.path().join("pages/Notes.md"), &edited).unwrap();

    // Delete the first message: every note stays under its own message.
    c.messages.remove(0);
    w.write_chat(&c).unwrap();
    let after = read(tmp.path(), "pages/Notes.md");
    assert!(!after.contains("first question"));
    assert!(after.contains(&format!(
        "- **assistant**: answer\n  noevia-owned:: {k2}\n\t- note on answer\n- **user**: follow-up\n  noevia-owned:: {k3}\n\t- note on follow-up\n"
    )), "{after}");

    // Regenerate the answer (new id): the note stays with the old answer, now the user's; the
    // new answer has no note under it.
    c.messages[0] = with_id("2b", "assistant", "better answer");
    w.write_chat(&c).unwrap();
    let after = read(tmp.path(), "pages/Notes.md");
    assert!(after.contains(&format!(
        "- **assistant**: answer\n\t- note on answer\n- **assistant**: better answer\n  noevia-owned:: {}\n- **user**: follow-up\n  noevia-owned:: {k3}\n\t- note on follow-up\n",
        message_key("2b")
    )), "{after}");
    assert!(!after.contains(&k2));
}

#[test]
fn duplicate_or_missing_message_ids_still_give_unique_blocks() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    let c = chat(
        "c1",
        "Dups",
        vec![
            with_id("x", "user", "one"),
            with_id("x", "user", "two"),
            with_id("", "user", "three"),
        ],
    );
    w.write_chat(&c).unwrap();
    let page = read(tmp.path(), "pages/Dups.md");
    let kx = message_key("x");
    assert!(page.contains(&format!("  noevia-owned:: {kx}\n")));
    assert!(page.contains(&format!("  noevia-owned:: {kx}-2\n")));
    assert!(page.contains("  noevia-owned:: m-2\n"));
    assert_eq!(page.matches("noevia-owned::").count(), 3);
}

#[test]
fn concurrent_writers_lose_no_journal_links_and_never_share_a_page() {
    for round in 0..4 {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        let handles: Vec<_> = (0..10)
            .map(|i| {
                let root = root.clone();
                std::thread::spawn(move || {
                    let w = GraphWriter::open(&root).unwrap();
                    // Two of them race for the same new title.
                    let title = if i < 2 {
                        "Same".to_string()
                    } else {
                        format!("Chat {i}")
                    };
                    w.write_chat(&chat(&format!("c{i}"), &title, vec![msg("user", "hi")]))
                        .unwrap()
                })
            })
            .collect();
        let outs: Vec<ChatOutcome> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        let j = read(&root, "journals/2026_11_18.md");
        for o in &outs {
            assert_eq!(
                j.matches(&format!("[[{}]]\n", o.page_name)).count(),
                1,
                "round {round}: {j}"
            );
        }
        assert_eq!(j.matches("noevia-owned:: c-").count(), 10, "round {round}");
        let mut names: Vec<&str> = outs.iter().map(|o| o.page_name.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 10, "round {round}: {names:?}");
        let pages = files(&root.join("pages"));
        assert_eq!(pages.len(), 10, "round {round}: {pages:?}");
        assert!(pages.iter().all(|f| !f.starts_with('.')));
    }
}

#[test]
fn own_page_grown_past_the_read_cap_is_refused_not_duplicated() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    let c = chat("c1", "Huge", vec![msg("user", "x")]);
    w.write_chat(&c).unwrap();
    let path = tmp.path().join("pages/Huge.md");
    let grown = read(tmp.path(), "pages/Huge.md")
        + &format!(
            "- {}\n",
            "u".repeat(usize::try_from(MAX_EXISTING_BYTES).unwrap())
        );
    fs::write(&path, &grown).unwrap();
    assert_eq!(w.write_chat(&c), Err(GraphError::PageTooLarge));
    assert_eq!(w.chat_page_name("c1", "Huge").unwrap(), "Huge");
    assert_eq!(
        files(&tmp.path().join("pages")),
        vec!["Huge.md".to_string()]
    );
    assert_eq!(fs::metadata(&path).unwrap().len(), grown.len() as u64);
}

#[test]
fn renamed_chat_without_previous_title_is_found_by_its_id_property() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    let mut c = chat("c1", "Old name", vec![msg("user", "x")]);
    w.write_chat(&c).unwrap();
    let p = tmp.path().join("pages/Old name.md");
    fs::write(&p, read(tmp.path(), "pages/Old name.md") + "- my note\n").unwrap();
    c.title = "New name".into();
    assert!(c.previous_title.is_none());
    let out = w.write_chat(&c).unwrap();
    assert_eq!(out.page_name, "New name");
    assert_eq!(
        files(&tmp.path().join("pages")),
        vec!["New name.md".to_string()]
    );
    let page = read(tmp.path(), "pages/New name.md");
    assert!(page.starts_with("title:: New name\n") && page.ends_with("- my note\n"));
    let j = read(tmp.path(), "journals/2026_11_18.md");
    assert!(j.contains("[[New name]]") && !j.contains("[[Old name]]"));

    // A project page renamed the same way.
    let mut p = Project {
        id: "p9".into(),
        name: "Plan A".into(),
        created_ms: T0,
        updated_ms: T0,
        chats: vec![],
    };
    w.write_project(&p).unwrap();
    p.name = "Plan B".into();
    w.write_project(&p).unwrap();
    let pages = files(&tmp.path().join("pages"));
    assert!(pages.contains(&"Plan B.md".to_string()) && !pages.contains(&"Plan A.md".to_string()));
}

#[test]
fn case_only_title_differences_are_one_page() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    let mut c = chat("c1", "Foo", vec![msg("user", "x")]);
    w.write_chat(&c).unwrap();
    c.title = "foo".into();
    let out = w.write_chat(&c).unwrap();
    assert_eq!(out.page_name, "foo");
    assert_eq!(files(&tmp.path().join("pages")), vec!["Foo.md".to_string()]);
    assert!(read(tmp.path(), "pages/Foo.md").starts_with("title:: foo\n"));

    // Another chat titled "FOO" must not share it: it gets a suffixed name.
    let other = w.write_chat(&chat("c2", "FOO", vec![])).unwrap();
    assert!(other.page_name.starts_with("FOO ("), "{}", other.page_name);

    // A user page "bar" is not taken over by a chat titled "Bar".
    fs::write(tmp.path().join("pages/bar.md"), "- mine\n").unwrap();
    let b = w.write_chat(&chat("c3", "Bar", vec![])).unwrap();
    assert!(b.page_name.starts_with("Bar ("));
    assert_eq!(read(tmp.path(), "pages/bar.md"), "- mine\n");
}

#[test]
fn crlf_pages_stay_crlf() {
    let tmp = tempfile::tempdir().unwrap();
    let w = GraphWriter::open(tmp.path()).unwrap();
    let mut c = chat("c1", "Windows", vec![msg("user", "x")]);
    w.write_chat(&c).unwrap();
    let path = tmp.path().join("pages/Windows.md");
    let crlf = read(tmp.path(), "pages/Windows.md").replace('\n', "\r\n") + "- my note\r\n";
    fs::write(&path, &crlf).unwrap();
    c.messages.push(msg("assistant", "y"));
    w.write_chat(&c).unwrap();
    let after = read(tmp.path(), "pages/Windows.md");
    assert!(after.contains("**assistant**: y\r\n"));
    assert!(after.ends_with("- my note\r\n"));
    assert_eq!(after.matches('\n').count(), after.matches("\r\n").count());
}
