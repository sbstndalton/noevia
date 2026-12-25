//! Homes changing hands (home.rs, step 3b), on made-up homes. In a file of their own because these tests read files, which
//! nothing in home.rs may. Most need root and say `SKIPPED (needs root)` without it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use super::*;

/// A home's every name with its owner, group, mode, inode, size and times: all that a change of hands could spoil,
/// short of the contents, which it does not open.
type Tree = BTreeMap<PathBuf, (u32, u32, u32, u64, u64, i64)>;

fn tree(top: &Path) -> Tree {
    let mut found = Tree::new();
    let mut todo = vec![top.to_path_buf()];
    while let Some(p) = todo.pop() {
        let m = std::fs::symlink_metadata(&p).unwrap();
        if m.is_dir() {
            todo.extend(std::fs::read_dir(&p).unwrap().map(|e| e.unwrap().path()));
        }
        let facts = (
            m.uid(),
            m.gid(),
            m.mode(),
            m.ino(),
            m.size(),
            m.mtime_nsec(),
        );
        found.insert(p, facts);
    }
    found
}

const BASE: u32 = 20000;
const ACCOUNT: u32 = 20001;

/// Homes as the runner before step 3b left them, with everything a program could put there.
fn homes_from_before(root: &Path) -> PathBuf {
    use std::os::unix::fs::{chown, lchown, symlink};
    std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o755)).unwrap();
    let homes = root.join("homes");
    ensure_root(&homes, &homes.join(".runner")).unwrap();
    let account = account_dir(&homes, ACCOUNT);
    for cli in ["claude", "codex"] {
        let home = account.join(cli);
        std::fs::create_dir_all(home.join("a/b/c")).unwrap();
        for file in ["sign-in", "a/b/c/file", "a/one"] {
            std::fs::write(home.join(file), cli).unwrap();
            std::fs::set_permissions(home.join(file), PermissionsExt::from_mode(0o600)).unwrap();
        }
        // A second name inside the home is nobody else's business.
        std::fs::hard_link(home.join("a/one"), home.join("a/b/two")).unwrap();
        std::fs::set_permissions(home.join("a/b/c"), PermissionsExt::from_mode(0o500)).unwrap();
        std::os::unix::net::UnixListener::bind(home.join("sock")).unwrap();
    }
    // What claude could do while codex's files were its own as well.
    std::fs::write(account.join("codex/taken"), "codex").unwrap();
    std::fs::hard_link(account.join("codex/taken"), account.join("claude/taken")).unwrap();
    std::fs::set_permissions(
        account.join("codex/taken"),
        PermissionsExt::from_mode(0o666),
    )
    .unwrap();
    symlink("../codex/sign-in", account.join("claude/led")).unwrap();
    std::fs::set_permissions(account.join("codex"), PermissionsExt::from_mode(0o777)).unwrap();
    for p in tree(&account).into_keys() {
        lchown(&p, Some(ACCOUNT), Some(ACCOUNT)).unwrap();
    }
    std::fs::set_permissions(&account, PermissionsExt::from_mode(0o700)).unwrap();
    chown(&account, Some(ACCOUNT), Some(ACCOUNT)).unwrap();
    homes
}

/// Whether `cli` of the account can read `file` (below `<homes>/<account>`).
fn reads(homes: &Path, cli: Cli, file: &str) -> bool {
    let path = account_dir(homes, ACCOUNT).join(file);
    as_account(Some(Owner::program(BASE, ACCOUNT, cli)), || {
        std::fs::read(&path)
    })
    .is_ok()
}

fn root_or_skip(test: &str) -> bool {
    let root = rustix::process::geteuid().is_root();
    if !root {
        eprintln!("SKIPPED (needs root): {test}");
    }
    root
}

#[test]
fn homes_go_to_their_programs_and_back_and_twice_is_once() {
    if !root_or_skip("homes_go_to_their_programs_and_back_and_twice_is_once") {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let homes = homes_from_before(t.path());
    let mut at_first = tree(&homes);
    assert!(show_all(&homes, BASE).unwrap());
    assert!(tree(&homes) == at_first, "looking changed something");
    assert!(own_all(&homes, BASE).unwrap());
    let own = tree(&homes);
    for (cli, name) in [(Cli::Claude, "claude"), (Cli::Codex, "codex")] {
        let uid = Owner::program(BASE, ACCOUNT, cli).uid;
        let home = cli_dir(&homes, ACCOUNT, name);
        for (path, facts) in own.iter().filter(|(p, _)| p.starts_with(&home)) {
            // The file with a name in both homes is given to neither.
            let want = if path.ends_with("taken") {
                ACCOUNT
            } else {
                uid
            };
            assert_eq!((facts.0, facts.1), (want, ACCOUNT), "{path:?}");
        }
        assert_eq!(own[&home].2 & 0o7777, 0o700);
        assert!(reads(&homes, cli, &format!("{name}/sign-in")));
        assert!(reads(&homes, cli, &format!("{name}/a/b/two")));
    }
    for link in ["claude/led", "claude/taken", "codex/sign-in"] {
        assert!(!reads(&homes, Cli::Claude, link), "{link}");
    }
    assert!(own_all(&homes, BASE).unwrap());
    assert!(tree(&homes) == own, "the second time changed something");
    for _ in 0..2 {
        assert!(share_all(&homes, BASE).unwrap());
        // Only what claude had opened is closed.
        for (path, mode) in [
            ("codex", 0o40700),
            ("codex/taken", 0o100600),
            ("claude/taken", 0o100600),
        ] {
            let path = account_dir(&homes, ACCOUNT).join(path);
            at_first.get_mut(&path).unwrap().2 = mode;
        }
        assert_eq!(tree(&homes), at_first);
    }
}

/// Stopped before any single change, there or back: nobody gets in who shouldn't, and it goes on from there in
/// either direction to the same end.
#[test]
fn a_change_of_hands_stopped_anywhere_goes_on_or_back() {
    if !root_or_skip("a_change_of_hands_stopped_anywhere_goes_on_or_back") {
        return;
    }
    let own = |cli| Owner::program(BASE, ACCOUNT, cli);
    let shared = Owner::shared(BASE, ACCOUNT);
    let mut stops = 0;
    for back in [false, true] {
        for stop_at in 0.. {
            let mut finished = false;
            for on in [false, true] {
                let t = tempfile::tempdir().unwrap();
                let homes = homes_from_before(t.path());
                let before = tree(&homes);
                assert!(own_all(&homes, BASE).unwrap());
                let after = tree(&homes);
                if !back {
                    assert!(share_all(&homes, BASE).unwrap());
                }
                let root = open_dir(CWD, &homes).unwrap();
                let dir = ensure_account(root.as_fd(), ACCOUNT, true, false).unwrap();
                let to = if back { shared } else { own(Cli::Codex) };
                let mut done = 0;
                let stopped = change_hands(dir.as_fd(), c"codex", to, &mut || {
                    done += 1;
                    if done > stop_at {
                        return Err(io::Error::other("stopped"));
                    }
                    Ok(())
                });
                finished = stopped.is_ok();
                if !finished && stop_at > 0 {
                    // The home is nobody's.
                    for cli in Cli::ALL {
                        assert!(!reads(&homes, cli, "codex/sign-in"), "{cli:?} at {stop_at}");
                    }
                    assert!(as_account(Some(shared), || {
                        std::fs::read_dir(cli_dir(&homes, ACCOUNT, "codex"))
                    })
                    .is_err());
                }
                if on {
                    assert!(own_all(&homes, BASE).unwrap());
                    assert_eq!(owners(&tree(&homes)), owners(&after), "on from {stop_at}");
                    assert!(reads(&homes, Cli::Codex, "codex/sign-in"));
                } else {
                    assert!(share_all(&homes, BASE).unwrap());
                    assert_eq!(
                        owners(&tree(&homes)),
                        owners(&before),
                        "back from {stop_at}"
                    );
                }
            }
            if finished {
                break;
            }
            stops += 1;
        }
    }
    // Six directories change twice, the other names once, less what is left alone.
    assert!(stops > 20, "{stops}");
}

/// Names (without the test's own directory), owners and groups.
fn owners(tree: &Tree) -> Vec<(PathBuf, u32, u32)> {
    let homes = tree.keys().next().unwrap();
    tree.iter()
        .map(|(p, f)| (p.strip_prefix(homes).unwrap().to_path_buf(), f.0, f.1))
        .collect()
}

#[test]
fn what_is_somebody_elses_is_not_given_away() {
    use std::os::unix::fs::chown;
    if !root_or_skip("what_is_somebody_elses_is_not_given_away") {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let homes = homes_from_before(t.path());
    let account = account_dir(&homes, ACCOUNT);
    chown(account.join("claude"), Some(20002), Some(20002)).unwrap();
    chown(account.join("codex/a/b"), Some(20002), Some(20002)).unwrap();
    // The home of another is refused and says so, and does not hold up the next.
    assert!(!own_all(&homes, BASE).unwrap());
    let owner = |p: &str| std::fs::symlink_metadata(account.join(p)).unwrap().uid();
    assert_eq!((owner("claude"), owner("claude/sign-in")), (20002, ACCOUNT));
    assert_eq!(
        owner("codex/sign-in"),
        Owner::program(BASE, ACCOUNT, Cli::Codex).uid
    );
    assert_eq!((owner("codex/a/b"), owner("codex/a/b/c")), (20002, ACCOUNT));
}

#[test]
fn a_very_deep_home_changes_hands_and_is_removed() {
    if !root_or_skip("a_very_deep_home_changes_hands_and_is_removed") {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let homes = homes_from_before(t.path());
    let account = account_dir(&homes, ACCOUNT);
    let mut deep = account.join("claude");
    for _ in 0..1500 {
        deep.push("d");
    }
    std::fs::create_dir_all(&deep).unwrap();
    assert!(own_all(&homes, BASE).unwrap());
    let uid = Owner::program(BASE, ACCOUNT, Cli::Claude).uid;
    assert_eq!(std::fs::symlink_metadata(&deep).unwrap().uid(), uid);
    // With something a program left beside the homes, from when it could.
    std::fs::create_dir_all(account.join("beside/in")).unwrap();
    remove_account(&homes, ACCOUNT, Some(BASE)).unwrap();
    assert!(!account.exists());
}

#[test]
fn every_program_of_every_account_has_an_id_of_its_own() {
    let mut seen = std::collections::BTreeSet::new();
    for account in [BASE, BASE + 1, BASE + 2, BASE + ACCOUNTS] {
        let shared = Owner::shared(BASE, account);
        assert!(seen.insert(shared.uid));
        for cli in Cli::ALL {
            let owner = Owner::program(BASE, account, cli);
            assert!(seen.insert(owner.uid), "{owner:?}");
            assert!((BASE..BASE + IDS).contains(&owner.uid));
            assert_eq!(owner.account, account);
        }
    }
    assert!(!seen.contains(&Owner::shared(BASE, BASE).between()));
    // Homes on disk carry these: they never change.
    assert_eq!(
        Cli::ALL.map(|c| Owner::program(BASE, BASE + 1, c).uid),
        [30001, 40001, 50001, 60001]
    );
}
