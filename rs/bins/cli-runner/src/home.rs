//! The homes: `<homes>/<account>/{claude,agy,freebuff,codex}`. Each program of each account has a user id of its own
//! ([`Owner`]) and its home is that id's alone (0700), so the kernel refuses it the files, the memory and the
//! environment of every other program: another account's, and the same account's.
//!
//! `<homes>/<account>` is the runner's. Its group, the account's id, may pass through it and not list it (0710), so
//! another account cannot even enter, and no program can put anything beside or in place of a home.
//!
//! Until step 3b all of an account's programs shared the account's id, which owned everything here. [`own_all`] gives
//! such homes to the programs' ids and [`share_all`] gives them back, for the runner from before.
//!
//! This is the only file the credential guard (`tools/ci/no-cli-credential-access.sh`) allows near
//! the CLIs' own files, and it only creates, chowns and removes directories: nothing here opens,
//! reads, copies or lists a file's contents. Whole homes are removed with `remove_dir_all`, which
//! does not follow symbolic links (a link an account's CLI planted is removed, never its target).
//!
//! A program owns everything in its home: it can rename a directory there and put a link in its place
//! at any moment. So nothing in a home is reached by walking a path. Each step opens a directory
//! without following a link and works relative to that handle (T2 #4063 M2).
//!
//! The runner itself only makes, gives away and removes the homes. Everything in one is done with that
//! program's own file rights ([`as_account`]), so the runner needs no right over other users' files
//! (CAP_DAC_OVERRIDE), and a step that goes wrong can reach nothing the program could not.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::{CStr, CString};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use cli_runner_proto::Cli;
use rustix::fs::{AtFlags, FileType, Gid, Mode, OFlags, Stat, Uid, CWD};
use rustix::io::Errno;

/// The most accounts there can ever be (an id is never given out twice).
pub const ACCOUNTS: u32 = 5_000;
/// How far apart the ids of an account's programs are.
const STRIDE: u32 = 10_000;
/// The ids from `CLI_RUNNER_UID_BASE` on that are the runner's to give out.
pub const IDS: u32 = 5 * STRIDE;

/// Whom a home belongs to. Account `n` has the id `base + n`; its programs have `n` in a range of their own each. No
/// process runs as the account's id any more: it is the programs' group, which lets them through `<homes>/<account>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Owner {
    pub uid: u32,
    pub account: u32,
    base: u32,
}

impl Owner {
    /// `cli` of `account`. The ranges are fixed: homes on disk carry them.
    pub fn program(base: u32, account: u32, cli: Cli) -> Owner {
        let range = match cli {
            Cli::Claude => 1,
            Cli::Agy => 2,
            Cli::Freebuff => 3,
            Cli::Codex => 4,
        };
        Owner {
            uid: account + range * STRIDE,
            account,
            base,
        }
    }

    /// The account itself, as before step 3b.
    fn shared(base: u32, account: u32) -> Owner {
        Owner {
            uid: account,
            account,
            base,
        }
    }

    /// Owns directories while a home changes hands, and a file only while its mode is closed. Nothing runs as it, and a runner from before
    /// refuses a home that belongs to it.
    fn between(self) -> u32 {
        self.base + STRIDE - 1
    }

    /// Whether `uid` may own something in this account's homes: the account, its programs, the id in between, and the
    /// runner (a directory it made and did not get to give away).
    fn is_accounts(self, uid: u32) -> bool {
        uid == self.account
            || uid == self.between()
            || uid == rustix::process::getuid().as_raw()
            || Cli::ALL
                .iter()
                .any(|c| Owner::program(self.base, self.account, *c).uid == uid)
    }
}

/// `<homes>/<uid>`.
pub fn account_dir(homes: &Path, uid: u32) -> PathBuf {
    homes.join(uid.to_string())
}

/// `<homes>/<uid>/<cli>`.
pub fn cli_dir(homes: &Path, uid: u32, cli: &str) -> PathBuf {
    account_dir(homes, uid).join(cli)
}

/// Only a directory opens with these, so a handle made here can read no file (the credential guard holds this line
/// and the one open below, exactly as written).
#[rustfmt::skip]
const DIRECTORY_ONLY: OFlags = OFlags::DIRECTORY.union(OFlags::NOFOLLOW).union(OFlags::CLOEXEC);

/// A handle on the directory `name` under `parent`, which never goes through a link at `name`.
#[rustfmt::skip]
fn open_dir(parent: BorrowedFd<'_>, name: impl rustix::path::Arg) -> io::Result<OwnedFd> {
    Ok(rustix::fs::openat(parent, name, DIRECTORY_ONLY, Mode::empty())?) // guard:directory-only
}

/// Gives up the right to pass over file permissions (CAP_DAC_OVERRIDE, CAP_DAC_READ_SEARCH) for this thread and every
/// thread it starts from now on.
pub fn give_up_file_override() -> io::Result<()> {
    use rustix::thread::{capabilities, set_capabilities, CapabilitySet};
    let gone = CapabilitySet::DAC_OVERRIDE | CapabilitySet::DAC_READ_SEARCH;
    let mut sets = capabilities(None)?;
    for set in [
        &mut sets.effective,
        &mut sets.permitted,
        &mut sets.inheritable,
    ] {
        set.remove(gone);
    }
    Ok(set_capabilities(None, sets)?)
}

/// Runs `work` with the file rights of the program `owner` and nothing more (`None`, the unprivileged test mode: as
/// this process). It runs on a thread of its own, which ends with it: only that thread's effective ids change, so no
/// other work ever runs with them, and nothing has to be changed back. The thread's real and saved ids stay the
/// runner's, so the account's processes cannot signal it.
pub fn as_account<T: Send>(
    owner: Option<Owner>,
    work: impl FnOnce() -> io::Result<T> + Send,
) -> io::Result<T> {
    match owner {
        Some(owner) => with_ids(owner.uid, owner.account, false, work),
        None => work(),
    }
}

/// [`as_account`] for any ids. `give`: with the right to give files away (CAP_CHOWN), which the runner has.
fn with_ids<T: Send>(
    uid: u32,
    gid: u32,
    give: bool,
    work: impl FnOnce() -> io::Result<T> + Send,
) -> io::Result<T> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("account-files".to_owned())
            .spawn_scoped(scope, move || {
                rustix::thread::set_thread_groups(&[])?;
                rustix::thread::set_thread_res_gid(None::<Gid>, Gid::from_raw(gid), None::<Gid>)?;
                rustix::thread::set_thread_res_uid(None::<Uid>, Uid::from_raw(uid), None::<Uid>)?;
                if give {
                    // The change of id took every right out of use; this one comes back, for this thread.
                    use rustix::thread::{capabilities, set_capabilities, CapabilitySet};
                    let mut sets = capabilities(None)?;
                    sets.effective |= CapabilitySet::CHOWN;
                    set_capabilities(None, sets)?;
                }
                work()
            })?
            .join()
            .unwrap_or_else(|_| Err(io::Error::other("the work on a home did not finish")))
    })
}

/// A handle that can only be asked about or given away: nothing can be listed or read through it.
#[rustfmt::skip]
const HANDLE_ONLY: OFlags = OFlags::PATH.union(OFlags::DIRECTORY).union(OFlags::NOFOLLOW).union(OFlags::CLOEXEC);

/// Such a handle on the directory `name` under `parent`, which its mode cannot refuse.
#[rustfmt::skip]
fn hold_dir(parent: BorrowedFd<'_>, name: impl rustix::path::Arg) -> io::Result<OwnedFd> {
    Ok(rustix::fs::openat(parent, name, HANDLE_ONLY, Mode::empty())?) // guard:handle-only
}

/// Work in a home met this directory, which is not the program's.
#[derive(Debug)]
struct NotOwn(OwnedFd);

impl std::fmt::Display for NotOwn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a directory in a home is not the program's")
    }
}

impl std::error::Error for NotOwn {}

/// [`as_account`] for work in a home. A directory there that is still the runner's (one that stopped between
/// making a directory and giving it away left it) is given to the program, and the work starts again.
fn in_home<T: Send>(
    owner: Option<Owner>,
    work: impl Fn() -> io::Result<T> + Sync,
) -> io::Result<T> {
    loop {
        let error = match as_account(owner, &work) {
            Err(e) => e,
            done => return done,
        };
        let dir = error.downcast::<NotOwn>()?.0;
        let meta = rustix::fs::fstat(&dir)?;
        let ours = meta.st_uid == rustix::process::geteuid().as_raw();
        let Some(owner) = owner.filter(|_| ours) else {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "a directory in a home is somebody else's",
            ));
        };
        let (uid, gid) = (Uid::from_raw(owner.uid), Gid::from_raw(owner.account));
        rustix::fs::chownat(&dir, "", Some(uid), Some(gid), AtFlags::EMPTY_PATH)?;
        eprintln!(
            "cli-runner: a directory left in a home of uid {} was given to it",
            owner.uid
        );
    }
}

/// [`open_dir`] for a directory of the caller's own: one it was left no access to (its owner may take that away from
/// itself) is opened up first, and one that is not its own is a [`NotOwn`] error.
fn open_own_dir(
    parent: BorrowedFd<'_>,
    name: impl rustix::path::Arg + Copy,
) -> io::Result<OwnedFd> {
    let opened = open_dir(parent, name);
    let shut = matches!(&opened, Err(e) if e.kind() == io::ErrorKind::PermissionDenied);
    let dir = if shut {
        hold_dir(parent, name)?
    } else {
        opened?
    };
    if rustix::fs::fstat(&dir)?.st_uid != rustix::process::geteuid().as_raw() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, NotOwn(dir)));
    }
    if !shut {
        return Ok(dir);
    }
    rustix::fs::chmodat(parent, name, Mode::RWXU, AtFlags::empty())?;
    open_dir(parent, name)
}

fn not_a_directory() -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        "a home path is not a directory",
    )
}

/// Make `name` under `parent` a real directory (never a link) of the caller's own with `mode`, and return a handle on
/// it.
fn ensure_at(
    parent: BorrowedFd<'_>,
    name: impl rustix::path::Arg + Copy,
    mode: u32,
) -> io::Result<OwnedFd> {
    match rustix::fs::mkdirat(parent, name, Mode::from_raw_mode(mode)) {
        Ok(()) | Err(Errno::EXIST) => {}
        Err(e) => return Err(e.into()),
    }
    let dir = open_own_dir(parent, name).map_err(|e| match e.kind() {
        io::ErrorKind::PermissionDenied => e,
        _ => not_a_directory(),
    })?;
    if rustix::fs::fstat(&dir)?.st_mode & 0o7777 != mode {
        rustix::fs::fchmod(&dir, Mode::from_raw_mode(mode))?;
    }
    Ok(dir)
}

/// Make `<homes>/<account>` a real directory of the runner's own that the account's group may pass through, and return a
/// handle on it (`shared`: the account's own, 0700, as before step 3b; `owned` false: the unprivileged test mode).
/// `homes` is the runner's, so nobody can change what the entry is between these steps. The mode is set while the
/// runner owns the directory: this needs CAP_CHOWN, never CAP_FOWNER.
fn ensure_account(
    homes: BorrowedFd<'_>,
    account: u32,
    owned: bool,
    shared: bool,
) -> io::Result<OwnedFd> {
    let name = account.to_string();
    let name = name.as_str();
    if !owned {
        return ensure_at(homes, name, 0o700);
    }
    match rustix::fs::mkdirat(homes, name, Mode::RWXU) {
        Ok(()) | Err(Errno::EXIST) => {}
        Err(e) => return Err(e.into()),
    }
    let nofollow = AtFlags::SYMLINK_NOFOLLOW;
    let meta = rustix::fs::statat(homes, name, nofollow)?;
    if FileType::from_raw_mode(meta.st_mode) != FileType::Directory {
        return Err(not_a_directory());
    }
    let me = rustix::process::geteuid();
    let (owner, mode) = if shared {
        (Uid::from_raw(account), 0o700)
    } else {
        (me, 0o710)
    };
    if meta.st_uid != owner.as_raw() || meta.st_gid != account || meta.st_mode & 0o7777 != mode {
        rustix::fs::chownat(
            homes,
            name,
            Some(me),
            Some(Gid::from_raw(account)),
            nofollow,
        )?;
        rustix::fs::chmodat(homes, name, Mode::from_raw_mode(mode), AtFlags::empty())?;
        rustix::fs::chownat(homes, name, Some(owner), None, nofollow)?;
    }
    hold_dir(homes, name)
}

/// What a change of hands did, or would meet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Files and directories in the home, itself included.
    pub entries: u64,
    /// Those left with the owner they have: somebody else's, and files with a second name outside this home.
    pub left: u64,
}

/// Asked before every single change (tests stop a change of hands there).
type Step<'a> = &'a mut (dyn FnMut() -> io::Result<()> + Send);

/// One home changes hands at a time.
static CHANGING: Mutex<()> = Mutex::new(());

/// Gives the directory `name` of `<homes>/<account>` and all in it to `to`, or finds that it is theirs already or
/// not there.
///
/// No file is opened and no link followed: the work goes from directory to directory, as an id that owns nothing but
/// what it is working on and may give files away.
/// - First every directory, from the top, becomes that id's ([`Owner::between`]): from here on no program gets in, and
///   whoever finds the home like this starts over, so it can stop anywhere and go on in either direction.
/// - Then every file is given to `to`, and every directory after all that is in it, the top one last. So a home whose
///   top directory is somebody's is all theirs.
///
/// While they shared an id, a program could give another program's file a second name in its own home. Which of the two
/// is the real one cannot be told, so such a file goes to neither: it stays the account's, which no program is, and is
/// closed to everybody else.
fn change_hands(
    account: BorrowedFd<'_>,
    name: &CStr,
    to: Owner,
    step: Step<'_>,
) -> io::Result<Counts> {
    let _one = CHANGING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let meta = match rustix::fs::statat(account, name, AtFlags::SYMLINK_NOFOLLOW) {
        Err(Errno::NOENT) => return Ok(Counts::default()),
        meta => meta?,
    };
    if FileType::from_raw_mode(meta.st_mode) != FileType::Directory {
        return Err(not_a_directory());
    }
    if meta.st_uid == to.uid && meta.st_gid == to.account {
        return Ok(Counts::default());
    }
    if !to.is_accounts(meta.st_uid) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "a directory in a home is somebody else's",
        ));
    }
    with_ids(to.between(), to.account, true, || {
        let gid = Gid::from_raw(to.account);
        let mut give = |dir: BorrowedFd<'_>, name: &CStr, uid: u32| {
            step()?;
            let uid = Uid::from_raw(uid);
            rustix::fs::chownat(dir, name, Some(uid), Some(gid), AtFlags::SYMLINK_NOFOLLOW)?;
            Ok::<(), io::Error>(())
        };
        let mut counts = Counts::default();
        // The names each file has outside this home, once all in it are counted.
        let mut outside = BTreeMap::new();
        walk(account, name, &mut |met| {
            match met {
                Met::Before(dir, name, meta) => {
                    if !to.is_accounts(meta.st_uid) {
                        return Ok(false);
                    }
                    if meta.st_uid != to.between() {
                        give(dir, name, to.between())?;
                    }
                    // Its owner may have closed it to itself, or the top one opened it to others.
                    let mode = Mode::from_raw_mode(meta.st_mode);
                    let top = dir.as_raw_fd() == account.as_raw_fd();
                    let want = if top {
                        Mode::RWXU
                    } else {
                        mode | Mode::RUSR | Mode::XUSR
                    };
                    if want != mode {
                        rustix::fs::chmodat(dir, name, want, AtFlags::empty())?;
                    }
                }
                Met::File(_, _, meta) => {
                    let names = outside
                        .entry((meta.st_dev, meta.st_ino))
                        .or_insert(meta.st_nlink);
                    *names = names.saturating_sub(1);
                }
                Met::After(..) => {}
            }
            Ok(true)
        })?;
        walk(account, name, &mut |met| {
            match met {
                Met::Before(_, _, meta) => {
                    counts.entries += 1;
                    if meta.st_uid != to.between() {
                        counts.left += 1;
                        return Ok(false);
                    }
                }
                Met::File(dir, name, meta) => {
                    counts.entries += 1;
                    let elsewhere = outside.get(&(meta.st_dev, meta.st_ino)) != Some(&0);
                    if !to.is_accounts(meta.st_uid) {
                        counts.left += 1;
                    } else if elsewhere && to.uid != to.account {
                        counts.left += 1;
                        if meta.st_uid == rustix::process::getuid().as_raw() {
                            return Ok(true);
                        }
                        // Whoever gave it the second name may have opened it to its group as well, or to everybody.
                        let mode = Mode::from_raw_mode(meta.st_mode);
                        let link = FileType::from_raw_mode(meta.st_mode) == FileType::Symlink;
                        let open = !link && mode.intersects(Mode::RWXG | Mode::RWXO);
                        if open {
                            give(dir, name, to.between())?;
                            let shut = mode - (Mode::RWXG | Mode::RWXO);
                            rustix::fs::chmodat(dir, name, shut, AtFlags::empty())?;
                        }
                        if open || meta.st_uid != to.account {
                            give(dir, name, to.account)?;
                        }
                    } else if meta.st_uid != to.uid || meta.st_gid != to.account {
                        give(dir, name, to.uid)?;
                    }
                }
                Met::After(dir, name) => give(dir, name, to.uid)?,
            }
            Ok(true)
        })?;
        Ok(counts)
    })
}

/// What a [`walk`] met, as a name in an open directory: a directory before and after all that is in it, or anything
/// else.
enum Met<'a> {
    Before(BorrowedFd<'a>, &'a CStr, Stat),
    File(BorrowedFd<'a>, &'a CStr, Stat),
    After(BorrowedFd<'a>, &'a CStr),
}

/// Goes through the directory `name` of `parent` and all below it, however deep, with two directories open at a time.
/// `Before` answers whether to go in. Nothing else may change the tree meanwhile.
fn walk(
    parent: BorrowedFd<'_>,
    name: &CStr,
    met: &mut dyn FnMut(Met<'_>) -> io::Result<bool>,
) -> io::Result<()> {
    let look = |dir: BorrowedFd<'_>, name: &CStr| {
        rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW).map_err(io::Error::from)
    };
    if !met(Met::Before(parent, name, look(parent, name)?))? {
        return Ok(());
    }
    let mut dir = open_dir(parent, name)?;
    // The way down to `dir`: each directory's name, and the names in it that are left to do.
    let mut way = vec![(name.to_owned(), names(dir.as_fd())?)];
    while let Some((_, left)) = way.last_mut() {
        if let Some(name) = left.pop() {
            let meta = look(dir.as_fd(), &name)?;
            if FileType::from_raw_mode(meta.st_mode) != FileType::Directory {
                met(Met::File(dir.as_fd(), &name, meta))?;
            } else if met(Met::Before(dir.as_fd(), &name, meta))? {
                dir = open_dir(dir.as_fd(), name.as_c_str())?;
                way.push((name, names(dir.as_fd())?));
            }
        } else if let Some((name, _)) = way.pop() {
            if way.is_empty() {
                met(Met::After(parent, &name))?;
            } else {
                dir = open_dir(dir.as_fd(), c"..")?;
                met(Met::After(dir.as_fd(), &name))?;
            }
        }
    }
    Ok(())
}

/// The names in the open directory `dir`.
fn names(dir: BorrowedFd<'_>) -> io::Result<Vec<CString>> {
    let mut names = Vec::new();
    let entries = rustix::fs::Dir::read_from(dir)?; // guard:names-only
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        if name != c"." && name != c".." {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

fn c_name(cli: Cli) -> &'static CStr {
    match cli {
        Cli::Claude => c"claude",
        Cli::Agy => c"agy",
        Cli::Freebuff => c"freebuff",
        Cli::Codex => c"codex",
    }
}

/// The accounts that have a directory in `homes`.
fn accounts(homes: BorrowedFd<'_>, base: u32) -> io::Result<Vec<u32>> {
    let mut found: Vec<u32> = names(homes)?
        .iter()
        .filter_map(|n| n.to_str().ok()?.parse().ok())
        .filter(|n| (base..=base.saturating_add(ACCOUNTS)).contains(n))
        .collect();
    found.sort_unstable();
    Ok(found)
}

/// Calls `each` for every home of every account there is, and says on stderr what came of it. Returns whether all of
/// them went well: one that did not stays closed to its program, and the others go on.
fn each_home(
    homes: &Path,
    base: u32,
    mut account: impl FnMut(BorrowedFd<'_>, u32) -> io::Result<OwnedFd>,
    mut each: impl FnMut(BorrowedFd<'_>, u32, Cli) -> io::Result<Option<String>>,
    mut done: impl FnMut(BorrowedFd<'_>, u32) -> io::Result<()>,
) -> io::Result<bool> {
    let root = open_dir(CWD, homes)?;
    let mut well = true;
    for id in accounts(root.as_fd(), base)? {
        let mut all = true;
        let result = account(root.as_fd(), id).and_then(|dir| {
            for cli in Cli::ALL {
                match each(dir.as_fd(), id, cli) {
                    Ok(None) => {}
                    Ok(Some(text)) => {
                        eprintln!("cli-runner: account {id} {}: {text}", cli.as_str())
                    }
                    Err(e) => {
                        all = false;
                        eprintln!("cli-runner: account {id} {}: FAILED: {e}", cli.as_str());
                    }
                }
            }
            if all {
                done(root.as_fd(), id)?;
            }
            Ok(())
        });
        if let Err(e) = result {
            all = false;
            eprintln!("cli-runner: account {id}: FAILED: {e}");
        }
        well &= all;
    }
    Ok(well)
}

fn said(counts: Counts, now: &str) -> Option<String> {
    (counts.entries > 0)
        .then(|| format!("{now} ({} entries, {} left)", counts.entries, counts.left))
}

/// Gives every home that still has its account's id to its program's own. Done twice, the second time finds nothing to
/// do; stopped halfway, the next time goes on.
pub fn own_all(homes: &Path, base: u32) -> io::Result<bool> {
    each_home(
        homes,
        base,
        |root, id| ensure_account(root, id, true, false),
        |dir, id, cli| {
            let to = Owner::program(base, id, cli);
            let counts = change_hands(dir, c_name(cli), to, &mut || Ok(()))?;
            Ok(said(counts, "now has its own id"))
        },
        |_, _| Ok(()),
    )
}

/// The way back: every home is its account's again, as the runner from before step 3b expects.
pub fn share_all(homes: &Path, base: u32) -> io::Result<bool> {
    each_home(
        homes,
        base,
        |root, id| ensure_account(root, id, true, false),
        |dir, id, cli| {
            let to = Owner::shared(base, id);
            let counts = change_hands(dir, c_name(cli), to, &mut || Ok(()))?;
            Ok(said(counts, "has its account's id again"))
        },
        |root, id| ensure_account(root, id, true, true).map(drop),
    )
}

/// Says whose every home is, and changes nothing.
pub fn show_all(homes: &Path, base: u32) -> io::Result<bool> {
    each_home(
        homes,
        base,
        |root, id| hold_dir(root, id.to_string().as_str()),
        |_, id, cli| {
            let path = cli_dir(homes, id, cli.as_str());
            show(base, id, cli, &path)
        },
        |_, _| Ok(()),
    )
}

fn show(base: u32, id: u32, cli: Cli, path: &Path) -> io::Result<Option<String>> {
    let own = Owner::program(base, id, cli);
    // `<homes>/<account>` lets in its owner (before) or its group (now): the account's own ids do for both.
    let meta = match with_ids(id, id, false, || std::fs::symlink_metadata(path)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        meta => meta?,
    };
    let state = match meta.uid() {
        _ if !meta.is_dir() => return Err(not_a_directory()),
        uid if uid == own.uid => "has its own id",
        uid if uid == id => "shares its account's id",
        uid if own.is_accounts(uid) => return Ok(Some("stopped halfway".to_owned())),
        _ => return Err(io::Error::other("is somebody else's")),
    };
    // Counted as its owner, who may have closed a directory to itself: then there is no count.
    let counts = with_ids(meta.uid(), id, false, || {
        let mut counts = Counts::default();
        let mut outside = BTreeMap::new();
        let Some(name) = path.file_name() else {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        };
        let name = CString::new(name.as_encoded_bytes())?;
        let parent = hold_dir(CWD, path.parent().unwrap_or(path))?;
        walk(parent.as_fd(), &name, &mut |met| {
            let (Met::Before(_, _, stat) | Met::File(_, _, stat)) = &met else {
                return Ok(true);
            };
            counts.entries += 1;
            if stat.st_uid != meta.uid() {
                counts.left += 1;
                return Ok(false);
            }
            if let Met::File(..) = met {
                let names = outside
                    .entry((stat.st_dev, stat.st_ino))
                    .or_insert(stat.st_nlink);
                *names = names.saturating_sub(1);
            }
            Ok(true)
        })?;
        let shared = outside.values().filter(|n| **n != 0).count();
        counts.left += u64::try_from(shared).unwrap_or(u64::MAX);
        Ok(counts)
    });
    Ok(Some(match counts {
        Ok(c) => format!(
            "{state} ({} entries, {} of them not only its own)",
            c.entries, c.left
        ),
        Err(e) => format!("{state} (not counted: {})", e.kind()),
    }))
}

/// Held by whoever works on the homes: a second runner, or a change of hands beside a running one, is refused.
pub fn claim(homes: &Path) -> io::Result<OwnedFd> {
    let root = open_dir(CWD, homes)?;
    rustix::fs::flock(&root, rustix::fs::FlockOperation::NonBlockingLockExclusive).map_err(
        |e| match e {
            Errno::WOULDBLOCK => io::Error::other("a runner is using the homes: stop it first"),
            e => e.into(),
        },
    )?;
    Ok(root)
}

/// The homes root (`0711`: anyone may pass through to their own home, nobody may list it) and the
/// runner's own state directory (`0700`, the runner's uid).
pub fn ensure_root(homes: &Path, state: &Path) -> io::Result<()> {
    std::fs::create_dir_all(homes)?;
    std::fs::set_permissions(homes, std::fs::Permissions::from_mode(0o711))?;
    let (Some(parent), Some(name)) = (state.parent(), state.file_name()) else {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    };
    ensure_at(open_dir(CWD, parent)?.as_fd(), name, 0o700)?;
    Ok(())
}

/// The nearest directory at or above `path` (itself included) that holds a `.git` entry (a directory, or the file a
/// worktree or submodule leaves), or `None`. The pinned agy reads the git remote of the repository it runs in and
/// contacts that remote's host before it asks the model anything (found against the pinned 1.5.31: a workspace inside a
/// checkout whose `origin` is github.com made it CONNECT to github.com:443). Only the name `.git` is looked for in each
/// ancestor, nothing is read inside one, and nothing under `path` is opened. Any other error than "no such entry" is
/// returned, so a directory that cannot be looked at is not taken for clean.
pub fn git_ancestor(path: &Path) -> io::Result<Option<PathBuf>> {
    let start = match std::fs::canonicalize(path) {
        Ok(p) => p,
        Err(_) => std::path::absolute(path)?,
    };
    for dir in start.ancestors() {
        match std::fs::symlink_metadata(dir.join(".git")) {
            Ok(_) => return Ok(Some(dir.to_path_buf())),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(None)
}

/// One cli's home of an account (plus its `.tmp`), 0700 and that program's own when the runner can chown (`owner` is
/// `None` only in the unprivileged test mode). One that still is the account's is given to the program first.
pub fn ensure_cli_home(
    homes: &Path,
    uid: u32,
    cli: &str,
    owner: Option<Owner>,
) -> io::Result<PathBuf> {
    open_cli_home(homes, uid, cli, owner)?;
    Ok(cli_dir(homes, uid, cli))
}

/// [`ensure_cli_home`], returning a handle on the cli directory's `.tmp`.
fn open_cli_home(homes: &Path, uid: u32, cli: &str, owner: Option<Owner>) -> io::Result<OwnedFd> {
    let root = open_dir(CWD, homes)?;
    let account = ensure_account(root.as_fd(), uid, owner.is_some(), false)?;
    if let Some(owner) = owner {
        match rustix::fs::mkdirat(&account, cli, Mode::RWXU) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(e) => return Err(e.into()),
        }
        change_hands(account.as_fd(), &CString::new(cli)?, owner, &mut || Ok(()))?;
    }
    in_home(owner, || {
        let dir = ensure_at(account.as_fd(), cli, 0o700)?;
        ensure_at(dir.as_fd(), ".tmp", 0o700)
    })
}

/// Whether the account has a `cli` home. One that cannot be looked at counts as there, so that a sign-out still tries to
/// end the sign-in in it.
pub fn has_cli_home(homes: &Path, uid: u32, cli: &str, owner: Option<Owner>) -> bool {
    let dir = cli_dir(homes, uid, cli);
    as_account(owner, || match std::fs::symlink_metadata(&dir) {
        Ok(meta) => Ok(meta.is_dir()),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(false)
        }
        Err(e) => Err(e),
    })
    .unwrap_or(true)
}

/// What a Codex home keeps between turns: the sign-in and the installation id.
const CODEX_KEPT: [&str; 2] = ["auth.json", "installation_id"];

/// Empties a Codex home of everything but [`CODEX_KEPT`], by name: nothing in it is opened. `codex app-server` reads
/// its config (MCP servers it would start), `.env` and more from there and has no switch to ignore them, so only the
/// sign-in carries over into a turn, or out of it. A link is removed, never followed. `dir` is `<homes>/<uid>/codex`:
/// its parents are the runner's homes root and a name in it, neither of which an account can replace.
pub fn sweep_codex_home(dir: &Path, owner: Option<Owner>) -> io::Result<()> {
    in_home(owner, || {
        let home = open_own_dir(CWD, dir)?;
        empty(home.as_fd(), &CODEX_KEPT, MAX_DEPTH, None)
    })
}

/// Where agy keeps its sign-in (`--app-data-dir`), and what of it a turn may find there: the sign-in and the two
/// state files the pinned build writes beside it while signing in (names as listed in a signed-in home). History,
/// logs, settings, hooks, MCP servers and plugins never carry over into a turn, or out of it.
const AGY_STORE: &str = "antigravity-acp";
const AGY_STORE_KEPT: [&str; 2] = ["antigravity-oauth-token", "cache"];
const AGY_CACHE_KEPT: [&str; 2] = ["acp-auth-state.json", "onboarding.json"];

/// Empties an agy home of everything but the sign-in, by name: nothing in it is opened. A link is removed, never
/// followed; a link where a kept directory belongs fails the sweep. `dir` is `<homes>/<uid>/agy`.
pub fn sweep_agy_home(dir: &Path, owner: Option<Owner>) -> io::Result<()> {
    in_home(owner, || {
        let home = open_own_dir(CWD, dir)?;
        empty(home.as_fd(), &[AGY_STORE], MAX_DEPTH, None)?;
        let Some(store) = kept_dir(home.as_fd(), AGY_STORE)? else {
            return Ok(());
        };
        empty(store.as_fd(), &AGY_STORE_KEPT, MAX_DEPTH, None)?;
        if let Some(cache) = kept_dir(store.as_fd(), "cache")? {
            empty(cache.as_fd(), &AGY_CACHE_KEPT, MAX_DEPTH, None)?;
        }
        Ok(())
    })
}

/// A handle on a directory a sweep keeps, if it is there.
fn kept_dir(parent: BorrowedFd<'_>, name: &str) -> io::Result<Option<OwnedFd>> {
    match open_own_dir(parent, name) {
        Ok(dir) => Ok(Some(dir)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// How deep a home may nest before a sweep gives up (codex's own layout is a few levels). Each level holds two
/// descriptors, so a removal goes no deeper at a time either.
const MAX_DEPTH: usize = 64;

/// Where a removal puts what lies deeper than [`MAX_DEPTH`]: up in the directory it empties, for its next round.
struct Aside<'a> {
    top: BorrowedFd<'a>,
    moved: Cell<u32>,
}

impl Aside<'_> {
    /// Moves the directory `name` of `dir` up, under a name that is free there.
    fn take(&self, dir: BorrowedFd<'_>, name: &CStr) -> io::Result<()> {
        // A directory that changes places is written to (its `..`).
        make_writable(open_own_dir(dir, name)?.as_fd())?;
        loop {
            let n = self.moved.get();
            self.moved.set(n + 1);
            match rustix::fs::renameat(dir, name, self.top, format!(".deep-{n}")) {
                Err(Errno::EXIST | Errno::NOTEMPTY | Errno::NOTDIR) => {}
                done => return Ok(done?),
            }
        }
    }
}

/// Removes everything in the caller's own open directory `dir`, however deep it nests.
fn clear(dir: BorrowedFd<'_>) -> io::Result<()> {
    loop {
        let aside = Aside {
            top: dir,
            moved: Cell::new(0),
        };
        empty(dir, &[], MAX_DEPTH, Some(&aside))?;
        if aside.moved.get() == 0 {
            return Ok(());
        }
    }
}

/// Its owner may have made a directory read-only.
fn make_writable(dir: BorrowedFd<'_>) -> io::Result<()> {
    let mode = Mode::from_raw_mode(rustix::fs::fstat(dir)?.st_mode);
    if !mode.contains(Mode::RWXU) {
        rustix::fs::fchmod(dir, Mode::RWXU)?;
    }
    Ok(())
}

/// Removes everything in the caller's own open directory `dir` but the names in `keep`, at most `depth` levels down:
/// what lies deeper goes `aside`, or is an error.
fn empty(
    dir: BorrowedFd<'_>,
    keep: &[&str],
    depth: usize,
    aside: Option<&Aside<'_>>,
) -> io::Result<()> {
    make_writable(dir)?;
    let entries = rustix::fs::Dir::read_from(dir)?; // guard:names-only
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let bytes = name.to_bytes();
        if bytes != b"." && bytes != b".." && !keep.iter().any(|k| k.as_bytes() == bytes) {
            remove_at(dir, name, depth, aside)?;
        }
    }
    Ok(())
}

/// Removes the entry `name` of `dir`: a file or link itself, a directory with all in it.
fn remove_at(
    dir: BorrowedFd<'_>,
    name: &CStr,
    depth: usize,
    aside: Option<&Aside<'_>>,
) -> io::Result<()> {
    match rustix::fs::unlinkat(dir, name, AtFlags::empty()) {
        Ok(()) | Err(Errno::NOENT) => return Ok(()),
        // It is a directory (Linux: EISDIR; the standard also allows EPERM).
        Err(Errno::ISDIR | Errno::PERM) => {}
        Err(e) => return Err(e.into()),
    }
    let Some(depth) = depth.checked_sub(1) else {
        return match aside {
            Some(aside) => aside.take(dir, name),
            None => Err(io::Error::other("a home is nested too deeply")),
        };
    };
    let sub = open_own_dir(dir, name)?;
    empty(sub.as_fd(), &[], depth, aside)?;
    rustix::fs::unlinkat(dir, name, AtFlags::REMOVEDIR)?;
    Ok(())
}

/// A Codex or agy home made ready for one turn.
pub struct TurnDirs {
    pub cli_home: PathBuf,
    /// The turn's working directory: empty.
    pub work: PathBuf,
    /// Its database and logs.
    pub scratch: PathBuf,
}

/// The account's Codex home, swept, with an empty scratch and working directory.
pub fn fresh_codex_home(homes: &Path, uid: u32, owner: Option<Owner>) -> io::Result<TurnDirs> {
    let home = ensure_cli_home(homes, uid, "codex", owner)?;
    sweep_codex_home(&home, owner)?;
    turn_dirs(homes, uid, "codex", owner, home)
}

/// The scratch and working directory of a turn, made new in a swept home.
fn turn_dirs(
    homes: &Path,
    uid: u32,
    cli: &str,
    owner: Option<Owner>,
    home: PathBuf,
) -> io::Result<TurnDirs> {
    let tmp = open_cli_home(homes, uid, cli, owner)?;
    in_home(owner, || ensure_at(tmp.as_fd(), "work", 0o700))?;
    let scratch = home.join(".tmp");
    Ok(TurnDirs {
        work: scratch.join("work"),
        cli_home: home,
        scratch,
    })
}

/// The account's agy home, swept, with an empty scratch and working directory.
pub fn fresh_agy_home(homes: &Path, uid: u32, owner: Option<Owner>) -> io::Result<TurnDirs> {
    let home = ensure_cli_home(homes, uid, "agy", owner)?;
    sweep_agy_home(&home, owner)?;
    turn_dirs(homes, uid, "agy", owner, home)
}

/// Delete one cli's directory of an account, without reading it. Missing is done.
pub fn remove_cli_home(homes: &Path, uid: u32, cli: &str, owner: Option<Owner>) -> io::Result<()> {
    if entry(&account_dir(homes, uid))?.is_none() {
        return Ok(());
    }
    let root = open_dir(CWD, homes)?;
    let account = ensure_account(root.as_fd(), uid, owner.is_some(), false)?;
    remove(account.as_fd(), &cli_dir(homes, uid, cli), owner)
}

/// Delete an account's whole home (account deletion), without reading it. Missing is done. `base`: the first id, or
/// `None` in the unprivileged test mode.
pub fn remove_account(homes: &Path, uid: u32, base: Option<u32>) -> io::Result<()> {
    let dir = account_dir(homes, uid);
    match entry(&dir)? {
        None => return Ok(()),
        Some(kind) if kind.is_dir() => {}
        // A link or file where a directory should be: remove the entry itself, never its target.
        Some(_) => return std::fs::remove_file(&dir),
    }
    let root = open_dir(CWD, homes)?;
    let account = ensure_account(root.as_fd(), uid, base.is_some(), false)?;
    let program = |cli| base.map(|base| Owner::program(base, uid, cli));
    for cli in Cli::ALL {
        remove(account.as_fd(), &dir.join(cli.as_str()), program(cli))?;
    }
    // What else the account's programs left here while the directory was theirs.
    let shared = base.map(|base| Owner::shared(base, uid));
    for name in names(open_dir(root.as_fd(), uid.to_string().as_str())?.as_fd())? {
        remove(
            account.as_fd(),
            &dir.join(std::ffi::OsStr::from_bytes(name.to_bytes())),
            shared,
        )?;
    }
    std::fs::remove_dir(&dir)
}

/// Removes `path`, an entry of the open `<homes>/<account>`. What is in it goes with its owner's rights, the entry
/// itself with the runner's.
fn remove(account: BorrowedFd<'_>, path: &Path, owner: Option<Owner>) -> io::Result<()> {
    match entry(path)? {
        None => Ok(()),
        Some(kind) if kind.is_dir() => {
            if let (Some(owner), Some(name)) = (owner, path.file_name()) {
                let name = CString::new(name.as_encoded_bytes())?;
                change_hands(account, &name, owner, &mut || Ok(()))?;
            }
            in_home(owner, || clear(open_own_dir(CWD, path)?.as_fd()))?;
            std::fs::remove_dir(path)
        }
        // A link or file where a directory should be: remove the entry itself, never its target.
        Some(_) => std::fs::remove_file(path),
    }
}

/// What is at `path` itself (never what a link there leads to), if anything is.
fn entry(path: &Path) -> io::Result<Option<std::fs::FileType>> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta.file_type())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The owner of an existing home directory (tests and the startup check).
pub fn owner_of(path: &Path) -> io::Result<u32> {
    Ok(std::fs::symlink_metadata(path)?.uid())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn homes_are_0700_dirs_and_removal_needs_no_read_access() {
        let t = tempfile::tempdir().unwrap();
        let homes = t.path().join("homes");
        ensure_root(&homes, &homes.join(".runner")).unwrap();
        let dir = ensure_cli_home(&homes, 20001, "claude", None).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&homes), 0o711);
        assert_eq!(mode(&account_dir(&homes, 20001)), 0o700);
        assert_eq!(mode(&dir), 0o700);
        // A file nobody may read, and a FIFO a reader would block on: removal reads neither.
        let secret = dir.join("unreadable");
        std::fs::write(&secret, b"x").unwrap();
        std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o000)).unwrap();
        remove_cli_home(&homes, 20001, "claude", None).unwrap();
        assert!(!dir.exists());
        assert!(account_dir(&homes, 20001).exists());
        remove_account(&homes, 20001, None).unwrap();
        assert!(!account_dir(&homes, 20001).exists());
        remove_account(&homes, 20001, None).unwrap();
    }

    #[test]
    fn a_git_ancestor_is_found_at_or_above_the_path_and_never_below_it() {
        let t = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(t.path()).unwrap();
        let deep = base.join("a/b/c");
        std::fs::create_dir_all(&deep).unwrap();
        assert_eq!(git_ancestor(&deep).unwrap(), None);
        // Below the path does not count: only its ancestors and itself are asked.
        std::fs::create_dir_all(deep.join("below/.git")).unwrap();
        assert_eq!(git_ancestor(&deep).unwrap(), None);
        // A checkout's directory.
        std::fs::create_dir(base.join("a/.git")).unwrap();
        assert_eq!(git_ancestor(&deep).unwrap(), Some(base.join("a")));
        // The path itself.
        std::fs::create_dir(deep.join(".git")).unwrap();
        assert_eq!(git_ancestor(&deep).unwrap(), Some(deep.clone()));
        std::fs::remove_dir(deep.join(".git")).unwrap();
        // A worktree or submodule leaves a file, a link to a repo something too.
        std::fs::remove_dir(base.join("a/.git")).unwrap();
        std::fs::write(base.join("a/b/.git"), "gitdir: /elsewhere\n").unwrap();
        assert_eq!(git_ancestor(&deep).unwrap(), Some(base.join("a/b")));
        std::fs::remove_file(base.join("a/b/.git")).unwrap();
        std::os::unix::fs::symlink("/nonexistent", base.join("a/.git")).unwrap();
        assert_eq!(git_ancestor(&deep).unwrap(), Some(base.join("a")));
        // A path that does not exist yet is read through its existing ancestors.
        assert_eq!(
            git_ancestor(&deep.join("not/yet")).unwrap(),
            Some(base.join("a"))
        );
        std::fs::remove_file(base.join("a/.git")).unwrap();
        assert_eq!(git_ancestor(&deep.join("not/yet")).unwrap(), None);
    }

    #[test]
    fn a_codex_home_keeps_only_the_sign_in() {
        let t = tempfile::tempdir().unwrap();
        let homes = t.path().join("homes");
        ensure_root(&homes, &homes.join(".runner")).unwrap();
        let other = ensure_cli_home(&homes, 20002, "codex", None).unwrap();
        std::fs::write(other.join("keep"), b"other account").unwrap();
        let dir = ensure_cli_home(&homes, 20001, "codex", None).unwrap();
        for name in CODEX_KEPT {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        std::fs::write(dir.join("config.toml"), b"[mcp_servers.x]").unwrap();
        std::fs::write(dir.join(".env"), b"HTTPS_PROXY=").unwrap();
        std::fs::create_dir_all(dir.join("rules")).unwrap();
        std::fs::write(dir.join("rules/a"), b"x").unwrap();
        std::os::unix::fs::symlink(&other, dir.join("skills")).unwrap();
        let dirs = fresh_codex_home(&homes, 20001, None).unwrap();
        assert!(dirs.work.is_dir() && dirs.scratch.is_dir());
        for name in CODEX_KEPT {
            assert!(dirs.cli_home.join(name).exists(), "{name}");
        }
        for name in ["config.toml", ".env", "rules", "skills"] {
            assert!(!dirs.cli_home.join(name).exists(), "{name}");
        }
        assert!(
            other.join("keep").exists(),
            "the link's target is untouched"
        );
        sweep_codex_home(&dirs.cli_home, None).unwrap();
        assert!(!dirs.scratch.exists(), "nothing of a turn stays");
    }

    #[test]
    fn an_agy_home_keeps_only_the_sign_in() {
        let t = tempfile::tempdir().unwrap();
        let homes = t.path().join("homes");
        ensure_root(&homes, &homes.join(".runner")).unwrap();
        let dir = ensure_cli_home(&homes, 20001, "agy", None).unwrap();
        let store = dir.join(AGY_STORE);
        let kept = [
            "antigravity-oauth-token",
            "cache/acp-auth-state.json",
            "cache/onboarding.json",
        ];
        let dropped = [
            "config/hooks.json",
            "config/mcp_config.json",
            "antigravity-acp/log/acp-login.log",
            "antigravity-acp/conversation_summaries.db",
            "antigravity-acp/settings.json",
            "antigravity-acp/cache/other.json",
        ];
        for path in kept
            .iter()
            .map(|k| store.join(k))
            .chain(dropped.iter().map(|d| dir.join(d)))
        {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"x").unwrap();
        }
        let dirs = fresh_agy_home(&homes, 20001, None).unwrap();
        assert!(dirs.work.is_dir() && dirs.scratch.is_dir());
        for name in kept {
            assert!(store.join(name).exists(), "{name}");
        }
        for name in dropped {
            assert!(!dir.join(name).exists(), "{name}");
        }
        // A home that never signed in sweeps too.
        std::fs::remove_dir_all(&store).unwrap();
        sweep_agy_home(&dir, None).unwrap();
        // A link where the store belongs is not gone through.
        let other = ensure_cli_home(&homes, 20002, "agy", None).unwrap();
        std::fs::write(other.join("keep"), b"other account").unwrap();
        std::os::unix::fs::symlink(&other, &store).unwrap();
        assert!(sweep_agy_home(&dir, None).is_err());
        assert!(
            other.join("keep").exists(),
            "the link's target is untouched"
        );
    }

    #[test]
    fn a_link_in_place_of_a_home_is_refused_and_removed_without_following_it() {
        let t = tempfile::tempdir().unwrap();
        let homes = t.path().join("homes");
        ensure_root(&homes, &homes.join(".runner")).unwrap();
        let other = ensure_cli_home(&homes, 20002, "claude", None).unwrap();
        std::fs::write(other.join("keep"), b"other account").unwrap();
        std::fs::create_dir_all(account_dir(&homes, 20001)).unwrap();
        std::os::unix::fs::symlink(&other, cli_dir(&homes, 20001, "claude")).unwrap();
        assert!(ensure_cli_home(&homes, 20001, "claude", None).is_err());
        remove_cli_home(&homes, 20001, "claude", None).unwrap();
        assert!(
            other.join("keep").exists(),
            "the link's target is untouched"
        );
    }

    /// An account's Codex home and another account's, both holding files a sweep removes.
    fn two_codex_homes(homes: &Path) -> (PathBuf, PathBuf) {
        ensure_root(homes, &homes.join(".runner")).unwrap();
        let mine = ensure_cli_home(homes, 20001, "codex", None).unwrap();
        let other = ensure_cli_home(homes, 20002, "codex", None).unwrap();
        for dir in [&mine, &other] {
            std::fs::create_dir_all(dir.join("sessions/a")).unwrap();
            std::fs::write(dir.join("sessions/a/b"), b"x").unwrap();
            std::fs::write(dir.join("config.toml"), b"x").unwrap();
        }
        (mine, other)
    }

    fn untouched(dir: &Path) -> bool {
        dir.join("config.toml").exists() && dir.join("sessions/a/b").exists()
    }

    /// T2 #4063 M2: the sweep has the home open when the account swaps it for a link to another account's: it keeps
    /// working in the home it opened.
    #[test]
    fn a_home_swapped_for_a_link_during_a_sweep_leads_it_nowhere() {
        let t = tempfile::tempdir().unwrap();
        let homes = t.path().join("homes");
        let (mine, other) = two_codex_homes(&homes);
        let held = open_dir(CWD, &mine).unwrap();
        let moved = account_dir(&homes, 20001).join("moved");
        std::fs::rename(&mine, &moved).unwrap();
        std::os::unix::fs::symlink(&other, &mine).unwrap();
        empty(held.as_fd(), &CODEX_KEPT, MAX_DEPTH, None).unwrap();
        assert!(untouched(&other));
        assert!(!moved.join("config.toml").exists() && !moved.join("sessions").exists());
        // Found already swapped: refused.
        assert!(sweep_codex_home(&mine, None).is_err());
        assert!(untouched(&other));
    }

    /// The same, raced: sweeps run while the home keeps turning into a link to another account's.
    #[test]
    fn sweeps_raced_by_link_swaps_never_reach_another_account() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let t = tempfile::tempdir().unwrap();
        let homes = t.path().join("homes");
        let (mine, other) = two_codex_homes(&homes);
        let done = AtomicBool::new(false);
        let aside = account_dir(&homes, 20001).join("aside");
        std::thread::scope(|s| {
            s.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    let _ = std::fs::rename(&mine, &aside);
                    let _ = std::os::unix::fs::symlink(&other, &mine);
                    let _ = std::fs::remove_file(&mine);
                    let _ = std::fs::rename(&aside, &mine);
                }
            });
            for _ in 0..20000 {
                // A lost race is an error (the turn is refused); reaching the other home would not be.
                let _ = sweep_codex_home(&mine, None);
            }
            done.store(true, Ordering::Relaxed);
        });
        assert!(untouched(&other));
    }

    #[test]
    fn a_home_is_removed_however_deep_it_nests() {
        let t = tempfile::tempdir().unwrap();
        let homes = t.path().join("homes");
        let (mine, other) = two_codex_homes(&homes);
        for whole in [false, true] {
            let mut deep = mine.clone();
            for level in 0..1000 {
                deep.push("d");
                std::fs::create_dir_all(&deep).unwrap();
                // Beside the way down: files, and names a removal would like to use itself.
                if level % 50 == 0 {
                    std::fs::write(deep.join("file"), b"x").unwrap();
                    std::fs::create_dir_all(deep.join("e/e")).unwrap();
                }
            }
            std::fs::write(mine.join(".deep-0"), b"x").unwrap();
            std::fs::create_dir_all(mine.join(".deep-1/in")).unwrap();
            // Read-only where a round ends, and closed further down.
            for (levels, mode) in [(65, 0o500), (300, 0o000)] {
                let dir = mine.join(vec!["d"; levels].join("/"));
                std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
            }
            if whole {
                remove_account(&homes, 20001, None).unwrap();
                assert!(!account_dir(&homes, 20001).exists());
            } else {
                remove_cli_home(&homes, 20001, "codex", None).unwrap();
                assert!(!mine.exists() && account_dir(&homes, 20001).exists());
            }
        }
        assert!(untouched(&other));
    }

    #[test]
    fn a_home_that_cannot_be_looked_at_counts_as_there() {
        let t = tempfile::tempdir().unwrap();
        let homes = t.path().join("homes");
        ensure_root(&homes, &homes.join(".runner")).unwrap();
        assert!(!has_cli_home(&homes, 20001, "claude", None));
        ensure_cli_home(&homes, 20001, "claude", None).unwrap();
        assert!(has_cli_home(&homes, 20001, "claude", None));
        // Any other answer than "not there": here, a name too long to look up.
        assert!(has_cli_home(&homes, 20001, &"x".repeat(300), None));
    }

    #[test]
    fn a_home_nested_past_any_real_layout_fails_the_sweep() {
        let t = tempfile::tempdir().unwrap();
        let homes = t.path().join("homes");
        let (mine, _) = two_codex_homes(&homes);
        let mut deep = mine.clone();
        for _ in 0..=MAX_DEPTH + 1 {
            deep.push("d");
        }
        std::fs::create_dir_all(&deep).unwrap();
        assert!(sweep_codex_home(&mine, None).is_err());
        // Sign-out still removes it.
        remove_cli_home(&homes, 20001, "codex", None).unwrap();
        assert!(!mine.exists());
    }
}

#[cfg(test)]
#[path = "home_hands_tests.rs"]
mod hands_tests;
