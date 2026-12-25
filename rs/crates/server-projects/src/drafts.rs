//! What a person has typed into a project's instructions or memory and not saved yet, so that it survives a reload and can
//! go on on another device. Not project text before it is saved: no model, chat, search, export or refresh reads it.
//!
//! **Its own place:** `<data>/project-drafts/<account>/<sha256 of the project's id>.json`, beside `users/` and not in it. What
//! walks an account's folder never comes past here. It goes with the project ([`forget`]) and the account
//! ([`forget_account`]).
//!
//! `GET|PUT|DELETE /api/projects/{id}/draft?of=memory|instructions`:
//! - `GET` → `{saved, draft: {n, text, base, at} | null}`. `saved` is the fingerprint of the text the project holds now; the
//!   page gives it back as `base` when it begins to write, and by it knows whether that text has changed since.
//! - `PUT {text, base, edit, step, seen}` → `{n, at}`. `edit` is the page's own id for one round of writing, `step` counts
//!   its sends, `seen` is the number of the draft it goes on from, or null.
//!   - 409 `newer` with that `draft`: there is one this page hasn't seen. One draft a box; the page still has its own words.
//!   - 409 `ended`: that round was saved or cancelled. What a closing page sends can arrive after that.
//!   - An older `step` of the same round is answered and dropped.
//! - `DELETE ?edit=…&n=…` → `{ok: true}`: ends the round and removes its draft, or number `n` if that is still the one.
//! - Saving (`/config` with `draft: {of, edit}`) does the same as a delete, once the text is saved ([`saved`]).
//!
//! A draft is gone after [`KEPT_MS`], and when it says what is saved anyway. Nothing here is logged but a count.
use crate::uploads_ingest::sha_hex;
use crate::{js, lock, store, transcript, Ctx, Reply};
use js_json::{wtf16, JValue};
use std::path::{Path, PathBuf};

const ROOT: &str = "project-drafts";
/// Seven days after its last change a draft goes.
pub const KEPT_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// One text of 25,050 letters, each as `\uXXXX`, fits.
pub const BODY_LIMIT: usize = 256 * 1024;
/// The most letters of each box, as config.rs keeps them: 50 lines of 500, or 8000.
const MEMORY_MAX: usize = 50 * 501;
const INSTRUCTIONS_MAX: usize = 8000;
/// Ended rounds remembered a box.
const ENDED: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Of {
    Memory,
    Instructions,
}

impl Of {
    fn read(word: Option<&str>) -> Result<Of, Reply> {
        match word {
            Some("memory") => Ok(Of::Memory),
            Some("instructions") => Ok(Of::Instructions),
            _ => Err(Reply::error(400, "of must be memory or instructions")),
        }
    }

    fn word(self) -> &'static str {
        match self {
            Of::Memory => "memory",
            Of::Instructions => "instructions",
        }
    }

    fn max(self) -> usize {
        match self {
            Of::Memory => MEMORY_MAX,
            Of::Instructions => INSTRUCTIONS_MAX,
        }
    }

    /// What the project holds: its memory by lines, its instructions as one.
    fn saved(self, project: &JValue) -> Vec<String> {
        match (self, project.get("memories"), project.get("instructions")) {
            (Of::Memory, JValue::Arr(lines), _) => lines
                .iter()
                .filter_map(|l| l.as_str().map(str::to_owned))
                .collect(),
            (Of::Instructions, _, JValue::Str(text)) => vec![text.clone()],
            _ => Vec::new(),
        }
    }

    /// Whether saving `text` would change nothing.
    fn same(self, text: &str, saved: &[String]) -> bool {
        match self {
            Of::Memory => text
                .split('\n')
                .map(js::trim)
                .filter(|l| !l.is_empty())
                .eq(saved.iter().map(|l| js::trim(l)).filter(|l| !l.is_empty())),
            Of::Instructions => text == saved.first().map_or("", String::as_str),
        }
    }
}

fn fingerprint(of: Of, saved: &[String]) -> String {
    let lines = saved.iter().map(|l| JValue::from(l.as_str())).collect();
    let text = wtf16::stringify(&JValue::Arr(lines)).unwrap_or_default();
    sha_hex(format!("{}:{text}", of.word()).as_bytes())
}

/// `<data>/project-drafts/<account>`; `None` for what is no account id.
fn account(data_dir: &Path, user: &str) -> Option<PathBuf> {
    let own = store::user_dir(data_dir, user).ok()?;
    Some(data_dir.join(ROOT).join(own.file_name()?))
}

fn file_in(account: &Path, project: &str) -> PathBuf {
    account.join(format!("{}.json", sha_hex(project.as_bytes())))
}

fn private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    // Never through a link.
    if std::fs::symlink_metadata(dir)?.is_dir() {
        Ok(())
    } else {
        Err(std::io::ErrorKind::NotADirectory.into())
    }
}

/// One account's drafts are changed by one at a time. Makes the folder.
fn hold(data_dir: &Path, account: &Path) -> Result<lock::FileLock, Reply> {
    let made = private_dir(&data_dir.join(ROOT)).and_then(|()| private_dir(account));
    made.map_err(|_| Reply::internal())?;
    lock::acquire(account).map_err(|_| Reply::error(503, "The draft is busy; try again shortly."))
}

/// The file's boxes; an empty object when there is none.
fn read(file: &Path) -> Result<JValue, ()> {
    let there = match std::fs::symlink_metadata(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(JValue::Obj(Vec::new())),
        Err(_) => return Err(()),
        Ok(m) => m.is_file(),
    };
    let kept = std::fs::read_to_string(file).map_err(|_| ())?;
    let kept = wtf16::parse(&kept).map_err(|_| ())?;
    if there && kept.get("version").as_num() == Some(1.0) && kept.get("boxes").is_object() {
        Ok(kept.get("boxes").clone())
    } else {
        Err(())
    }
}

fn write(file: &Path, boxes: JValue) -> Result<(), ()> {
    let whole = JValue::obj([("version", JValue::Num(1.0)), ("boxes", boxes)]);
    let text = wtf16::stringify(&whole).ok_or(())?;
    transcript::write_atomic(file, &text).map_err(|_| ())
}

fn current(kept: &JValue, now: i64) -> Option<&JValue> {
    let draft = kept.get("draft");
    let at = draft.get("at").as_num()?;
    ((now as f64) - at < KEPT_MS as f64).then_some(draft)
}

fn ended(kept: &JValue) -> Vec<JValue> {
    match kept.get("ended") {
        JValue::Arr(ids) => ids.clone(),
        _ => Vec::new(),
    }
}

fn a_box(last: f64, draft: JValue, ended: Vec<JValue>) -> JValue {
    JValue::obj([
        ("last", JValue::Num(last)),
        ("draft", draft),
        ("ended", JValue::Arr(ended)),
    ])
}

/// What the page is told of a draft: not whose round it was.
fn told(draft: &JValue) -> JValue {
    JValue::obj(["n", "text", "base", "at"].map(|k| (k, draft.get(k).clone())))
}

fn answer(status: u16, body: &JValue) -> Reply {
    wtf16::stringify(body).map_or_else(Reply::internal, |text| Reply::json(status, text))
}

fn conflict(code: &str, draft: JValue) -> Reply {
    let body = JValue::obj([
        ("error", JValue::from("There is another state of this draft.")),
        ("code", JValue::from(code)),
        ("draft", draft),
    ]);
    answer(409, &body)
}

/// A round's id: 8 to 64 letters, digits, `-` and `_`.
fn round(v: &JValue) -> Option<&str> {
    v.as_str().filter(|s| {
        (8..=64).contains(&s.len())
            && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    })
}

fn count(v: &JValue) -> Option<f64> {
    v.as_num().filter(|n| *n >= 0.0 && n.fract() == 0.0 && *n <= 9e15)
}

/// The account's own project, one the app shows him. Nothing in it is healed or saved here.
fn project(ctx: Ctx<'_>, raw: &str) -> Result<(String, JValue), Reply> {
    let gone = || Reply::error(404, "no such project");
    let id = js::decode_uri_component(raw).ok_or_else(Reply::internal)?;
    if store::internal_project_id(&id) || policy_leaves::diary_scope::is_diary_space(&id) {
        return Err(gone());
    }
    let dir = store::user_dir(ctx.data_dir, ctx.user_id).map_err(|_| Reply::internal())?;
    let all = store::read(&dir).map_err(|_| Reply::internal())?;
    let found = store::find(&all, &id).cloned().ok_or_else(gone)?;
    Ok((id, found))
}

struct Open {
    file: PathBuf,
    boxes: JValue,
    saved: Vec<String>,
    of: Of,
    _held: lock::FileLock,
}

impl Open {
    /// Takes the lock first and looks at the project under it, so a project deleted meanwhile leaves nothing behind.
    fn new(ctx: Ctx<'_>, raw: &str, of: Option<&str>) -> Result<Open, Reply> {
        let of = Of::read(of)?;
        project(ctx, raw)?;
        let account = account(ctx.data_dir, ctx.user_id).ok_or_else(Reply::internal)?;
        let held = hold(ctx.data_dir, &account)?;
        let (id, project) = project(ctx, raw)?;
        let file = file_in(&account, &id);
        let boxes = read(&file).map_err(|()| Reply::internal())?;
        Ok(Open {
            saved: of.saved(&project),
            file,
            boxes,
            of,
            _held: held,
        })
    }

    fn kept(&self) -> &JValue {
        self.boxes.get(self.of.word())
    }

    /// The draft, if it still counts: not too old and not what is saved.
    fn draft(&self, now: i64) -> Option<JValue> {
        current(self.kept(), now)
            .filter(|d| {
                let text = d.get("text").as_str().unwrap_or("");
                !self.of.same(text, &self.saved)
            })
            .cloned()
    }

    fn keep(&mut self, kept: JValue) -> Result<(), Reply> {
        let mut boxes = self.boxes.clone();
        store::set(&mut boxes, self.of.word(), kept);
        write(&self.file, boxes).map_err(|()| Reply::internal())
    }

    fn last(&self) -> f64 {
        self.kept().get("last").as_num().unwrap_or(0.0)
    }

    /// Ends `edit` and removes its draft, or number `n`.
    fn end(&mut self, edit: Option<&str>, n: Option<f64>) -> Result<(), Reply> {
        let mut done = ended(self.kept());
        if let Some(edit) = edit.map(JValue::from).filter(|e| !done.contains(e)) {
            done.push(edit);
            let over = done.len().saturating_sub(ENDED);
            done.drain(..over);
        }
        let draft = self.kept().get("draft").clone();
        let its = edit.is_some() && draft.get("edit").as_str() == edit;
        let named = n.is_some() && draft.get("n").as_num() == n;
        let left = if its || named { JValue::Null } else { draft };
        self.keep(a_box(self.last(), left, done))
    }
}

pub fn get(ctx: Ctx<'_>, raw: &str, of: Option<&str>) -> Reply {
    let look = || -> Result<Reply, Reply> {
        let mut open = Open::new(ctx, raw, of)?;
        let draft = open.draft(ctx.now_ms);
        if draft.is_none() && open.kept().get("draft").is_object() {
            let done = ended(open.kept());
            open.keep(a_box(open.last(), JValue::Null, done))?;
        }
        let body = JValue::obj([
            ("saved", JValue::Str(fingerprint(open.of, &open.saved))),
            ("draft", draft.as_ref().map_or(JValue::Null, told)),
        ]);
        Ok(answer(200, &body))
    };
    look().unwrap_or_else(|refused| refused)
}

pub fn put(ctx: Ctx<'_>, raw: &str, of: Option<&str>, body: &[u8], over: bool) -> Reply {
    let save = || -> Result<Reply, Reply> {
        let odd = || Reply::error(400, "text, base, edit, step and seen are needed");
        let too_long = || Reply::error(413, "The draft is too long");
        if over {
            return Err(too_long());
        }
        let body = wtf16::parse(&String::from_utf8_lossy(body)).map_err(|_| odd())?;
        let text = body.get("text").as_str().ok_or_else(odd)?;
        let edit = round(body.get("edit")).ok_or_else(odd)?;
        let step = count(body.get("step")).ok_or_else(odd)?;
        let base = body.get("base").as_str().filter(|b| {
            b.len() == 64 && b.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        });
        let base = base.ok_or_else(odd)?;
        let seen = match body.get("seen") {
            JValue::Null => None,
            n => Some(count(n).ok_or_else(odd)?),
        };
        let mut open = Open::new(ctx, raw, of)?;
        if wtf16::len(text) > open.of.max() {
            return Err(too_long());
        }
        let done = ended(open.kept());
        if done.iter().any(|e| e.as_str() == Some(edit)) {
            return Err(conflict("ended", JValue::Null));
        }
        if let Some(there) = open.draft(ctx.now_ms) {
            let (n, at) = (there.get("n").clone(), there.get("at").clone());
            if there.get("edit").as_str() == Some(edit) {
                if there.get("step").as_num() >= Some(step) {
                    return Ok(answer(200, &JValue::obj([("n", n), ("at", at)])));
                }
            } else if n.as_num() != seen {
                return Err(conflict("newer", told(&there)));
            }
        }
        // Never a number that was used, also after the file was gone.
        let n = (open.last() + 1.0).max(ctx.now_ms as f64);
        let at = JValue::Num(ctx.now_ms as f64);
        let draft = JValue::obj([
            ("n", JValue::Num(n)),
            ("text", JValue::from(text)),
            ("base", JValue::from(base)),
            ("at", at.clone()),
            ("edit", JValue::from(edit)),
            ("step", JValue::Num(step)),
        ]);
        open.keep(a_box(n, draft, done))?;
        Ok(answer(200, &JValue::obj([("n", JValue::Num(n)), ("at", at)])))
    };
    save().unwrap_or_else(|refused| refused)
}

pub fn delete(ctx: Ctx<'_>, raw: &str, of: Option<&str>, edit: Option<&str>, n: Option<&str>) -> Reply {
    let end = || -> Result<Reply, Reply> {
        let odd = || Reply::error(400, "edit or n is needed");
        let edit = match edit {
            None => None,
            Some(e) => Some(round(&JValue::from(e)).map(str::to_owned).ok_or_else(odd)?),
        };
        let n = match n {
            None => None,
            Some(n) => {
                let n = n.parse::<f64>().map_err(|_| odd())?;
                Some(count(&JValue::Num(n)).ok_or_else(odd)?)
            }
        };
        if edit.is_none() && n.is_none() {
            return Err(odd());
        }
        Open::new(ctx, raw, of)?.end(edit.as_deref(), n)?;
        Ok(answer(200, &JValue::obj([("ok", JValue::Bool(true))])))
    };
    end().unwrap_or_else(|refused| refused)
}

/// After a save through `/config`: ends the round its body names (`draft: {of, edit}`). The text is saved by now, so this
/// can't fail the save; a draft that stays says what is saved and goes at the next look.
pub fn saved(ctx: Ctx<'_>, raw: &str, body: &[u8]) {
    let Ok(body) = wtf16::parse(&String::from_utf8_lossy(body)) else {
        return;
    };
    let named = body.get("draft");
    if let Some(edit) = round(named.get("edit")) {
        let ended = Open::new(ctx, raw, named.get("of").as_str()).and_then(|mut o| o.end(Some(edit), None));
        if ended.is_err() {
            eprintln!("noevia-server: the draft of a saved project text stayed");
        }
    }
}

/// The project is gone.
pub fn forget(ctx: Ctx<'_>, project: &str) {
    let Some(account) = account(ctx.data_dir, ctx.user_id) else {
        return;
    };
    let file = file_in(&account, project);
    if std::fs::symlink_metadata(&file).is_ok() {
        // Waits for one that is being written; removed even if that takes too long.
        let _held = lock::acquire(&account);
        remove(&file);
    }
}

/// The account is gone, its own folder first: then no draft can be made any more.
pub fn forget_account(data_dir: &Path, user: &str) -> std::io::Result<()> {
    let Some(account) = account(data_dir, user) else {
        return Ok(());
    };
    let gone = |done: std::io::Result<()>| match done {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    };
    let _held = lock::acquire(&account);
    match std::fs::symlink_metadata(&account) {
        Ok(m) if m.is_dir() => gone(std::fs::remove_dir_all(&account))?,
        Ok(_) => gone(std::fs::remove_file(&account))?,
        Err(e) => gone(Err(e))?,
    }
    gone(std::fs::remove_file(lock::path_for(&account)))
}

fn remove(file: &Path) {
    if let Err(e) = std::fs::remove_file(file) {
        if e.kind() != std::io::ErrorKind::NotFound {
            eprintln!("noevia-server: a draft could not be removed: {}", e.kind());
        }
    }
}

/// Removes every draft older than [`KEPT_MS`], of all accounts, also of those nobody opens any more. Answers how many
/// files changed.
pub fn sweep(data_dir: &Path, now: i64) -> usize {
    let list = |dir: &Path| {
        let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
        entries.map(|e| e.path()).collect::<Vec<_>>()
    };
    let mut changed = 0;
    for account in list(&data_dir.join(ROOT)) {
        if !std::fs::symlink_metadata(&account).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let Ok(_held) = lock::acquire(&account) else {
            continue;
        };
        for file in list(&account) {
            let written = std::fs::symlink_metadata(&file)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .and_then(|d| i64::try_from(d.as_millis()).ok());
            // Nothing in it is younger than the file itself; what a crash left half written goes this way too.
            if written.is_some_and(|w| now - w >= KEPT_MS) {
                remove(&file);
                changed += 1;
                continue;
            }
            let Ok(mut boxes) = read(&file) else { continue };
            let mut old = false;
            for of in [Of::Memory, Of::Instructions] {
                let kept = boxes.get(of.word()).clone();
                if kept.get("draft").is_object() && current(&kept, now).is_none() {
                    let last = kept.get("last").as_num().unwrap_or(0.0);
                    store::set(&mut boxes, of.word(), a_box(last, JValue::Null, ended(&kept)));
                    old = true;
                }
            }
            if old && write(&file, boxes).is_ok() {
                changed += 1;
            }
        }
    }
    changed
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const ME: &str = "11111111-2222-4333-8444-555555555555";
    const OTHER: &str = "22222222-2222-4333-8444-555555555555";
    const NOW: i64 = 1_800_000_000_000;

    struct Rig(tempfile::TempDir);

    impl Rig {
        fn new() -> Rig {
            let r = Rig(tempfile::tempdir().unwrap());
            for user in [ME, OTHER] {
                std::fs::create_dir_all(r.0.path().join("users").join(user)).unwrap();
                r.hold(user, "old rule", r#"["one","two"]"#);
            }
            r
        }
        fn hold(&self, user: &str, instructions: &str, memories: &str) {
            let ids = ["p1", "cowork-diary-extras", "diary-x"];
            let all = ids.map(|id| format!(r#"{{"id":"{id}","instructions":"{instructions}","memories":{memories}}}"#));
            let text = format!(r#"{{"projects":[{}]}}"#, all.join(","));
            std::fs::write(self.0.path().join("users").join(user).join("projects.json"), text).unwrap();
        }
        fn at<'a>(&'a self, user: &'a str, now_ms: i64) -> Ctx<'a> {
            Ctx {
                data_dir: self.0.path(),
                user_id: user,
                switch: server_store::RustProjects::owned(),
                now_ms,
            }
        }
        fn get(&self, now: i64, of: &str) -> JValue {
            let r = get(self.at(ME, now), "p1", Some(of));
            assert_eq!(r.status, 200);
            json(&r)
        }
        /// Sends step `step` of round `edit`: the status, and the number or the code.
        fn put(&self, now: i64, of: &str, edit: &str, step: u32, seen: Option<f64>, text: &str) -> (u16, JValue) {
            let base = self.get(now, of).get("saved").as_str().unwrap().to_owned();
            let seen = seen.map_or("null".to_owned(), |n| n.to_string());
            let text = wtf16::stringify(&JValue::from(text)).unwrap();
            let body = format!(r#"{{"text":{text},"base":"{base}","edit":"{edit}","step":{step},"seen":{seen}}}"#);
            let r = put(self.at(ME, now), "p1", Some(of), body.as_bytes(), false);
            (r.status, json(&r))
        }
        fn text(&self, now: i64, of: &str) -> Option<String> {
            let got = self.get(now, of);
            got.get("draft").get("text").as_str().map(str::to_owned)
        }
        fn file(&self) -> PathBuf {
            file_in(&account(self.0.path(), ME).unwrap(), "p1")
        }
        fn on_disk(&self, word: &str) -> bool {
            std::fs::read_to_string(self.file()).is_ok_and(|t| t.contains(word))
        }
    }

    fn json(r: &Reply) -> JValue {
        match &r.body {
            crate::Body::Json(text) => wtf16::parse(text).unwrap(),
            crate::Body::Bytes { .. } => JValue::Null,
        }
    }

    fn code(r: &(u16, JValue)) -> (u16, Option<&str>) {
        (r.0, r.1.get("code").as_str())
    }

    #[test]
    fn a_draft_is_kept_apart_from_the_project_and_from_the_other_box() {
        let r = Rig::new();
        assert_eq!(r.get(NOW, "memory").get("draft"), &JValue::Null);
        let (status, put) = r.put(NOW, "memory", "round-one", 1, None, "one\ntwo\nthree");
        assert_eq!((status, put.get("at").as_num()), (200, Some(NOW as f64)));
        assert_eq!(r.text(NOW, "memory").as_deref(), Some("one\ntwo\nthree"));
        assert_eq!(r.text(NOW, "instructions"), None);
        let got = r.get(NOW, "memory");
        assert_eq!(got.get("saved"), got.get("draft").get("base"));
        assert_ne!(got.get("saved"), r.get(NOW, "instructions").get("saved"));
        assert!(matches!(got.get("draft"), JValue::Obj(items) if items.len() == 4), "no round, no step");
        // Nothing of it in the account's folder.
        let own = std::fs::read_dir(r.0.path().join("users").join(ME)).unwrap();
        assert_eq!(own.count(), 1);
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&r.file()), mode(r.file().parent().unwrap())), (0o600, 0o700));
        // Somebody else saved in between: the page can tell.
        r.hold(ME, "old rule", r#"["one","two","four"]"#);
        let got = r.get(NOW, "memory");
        assert_ne!(got.get("saved"), got.get("draft").get("base"));
    }

    #[test]
    fn two_devices_never_write_over_each_other_unseen() {
        let r = Rig::new();
        let n = r.put(NOW, "memory", "round-one", 1, None, "a").1.get("n").as_num();
        let second = r.put(NOW + 5, "memory", "round-two", 1, None, "b");
        assert_eq!(code(&second), (409, Some("newer")));
        assert_eq!(second.1.get("draft").get("text").as_str(), Some("a"));
        assert_eq!(r.text(NOW, "memory").as_deref(), Some("a"));
        // Having seen it, it goes on from there, and then the first one hasn't.
        assert_eq!(r.put(NOW + 6, "memory", "round-two", 2, n, "b").0, 200);
        assert_eq!(code(&r.put(NOW + 7, "memory", "round-one", 2, n, "c")), (409, Some("newer")));
        assert_eq!(r.text(NOW + 7, "memory").as_deref(), Some("b"));
    }

    #[test]
    fn what_arrives_late_changes_nothing() {
        let r = Rig::new();
        r.put(NOW, "memory", "round-one", 2, None, "newer words");
        assert_eq!(r.put(NOW, "memory", "round-one", 1, None, "older words").0, 200);
        assert_eq!(r.text(NOW, "memory").as_deref(), Some("newer words"));
        // Cancelled, then the page's last words come.
        assert_eq!(delete(r.at(ME, NOW), "p1", Some("memory"), Some("round-one"), None).status, 200);
        assert!(!r.on_disk("words"));
        assert_eq!(code(&r.put(NOW, "memory", "round-one", 3, None, "last words")), (409, Some("ended")));
        assert_eq!(r.text(NOW, "memory"), None);
        // Saved, the same.
        r.put(NOW, "memory", "round-two", 1, None, "mine");
        saved(r.at(ME, NOW), "p1", br#"{"memories":["mine"],"draft":{"of":"memory","edit":"round-two"}}"#);
        assert!(!r.on_disk("mine"));
        assert_eq!(code(&r.put(NOW, "memory", "round-two", 2, None, "mine too")), (409, Some("ended")));
    }

    #[test]
    fn cancelling_removes_his_own_draft_and_not_the_other_devices() {
        let r = Rig::new();
        let n = r.put(NOW, "memory", "round-one", 1, None, "a").1.get("n").as_num().unwrap();
        delete(r.at(ME, NOW), "p1", Some("memory"), Some("round-two"), None);
        delete(r.at(ME, NOW), "p1", Some("memory"), None, Some("7"));
        assert_eq!(r.text(NOW, "memory").as_deref(), Some("a"));
        // One he was offered and doesn't want goes by its number.
        let n = n.to_string();
        assert_eq!(delete(r.at(ME, NOW), "p1", Some("memory"), None, Some(&n)).status, 200);
        assert_eq!(r.text(NOW, "memory"), None);
        for (edit, n) in [(None, None), (Some("x"), None), (None, Some("-1")), (None, Some("NaN"))] {
            assert_eq!(delete(r.at(ME, NOW), "p1", Some("memory"), edit, n).status, 400);
        }
    }

    #[test]
    fn after_seven_days_it_is_gone_also_when_nobody_asks() {
        let r = Rig::new();
        r.put(NOW, "memory", "round-one", 1, None, "older draft");
        assert_eq!(r.text(NOW + KEPT_MS - 1, "memory").as_deref(), Some("older draft"));
        r.put(NOW + KEPT_MS - 1, "instructions", "round-two", 1, None, "younger draft");
        assert_eq!(sweep(r.0.path(), NOW + KEPT_MS - 1), 0);
        // The same file: one goes, the other stays.
        assert_eq!(sweep(r.0.path(), NOW + KEPT_MS), 1);
        assert!(!r.on_disk("older draft") && r.on_disk("younger draft"));
        let real = std::fs::metadata(r.file()).unwrap().modified().unwrap();
        let real = real.duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
        assert_eq!(sweep(r.0.path(), real + KEPT_MS), 1);
        assert!(!r.file().exists());
        // By a look, without the sweep.
        r.put(NOW, "memory", "round-three", 1, None, "older draft");
        assert_eq!(r.text(NOW + KEPT_MS, "memory"), None);
        assert!(!r.on_disk("older draft"));
    }

    #[test]
    fn a_draft_that_says_what_is_saved_is_none() {
        let r = Rig::new();
        r.put(NOW, "memory", "round-one", 1, None, " one \n\ntwo\nthree");
        r.hold(ME, "old rule", r#"["one","two","three"]"#);
        assert_eq!(r.text(NOW, "memory"), None);
        assert!(!r.on_disk("three"));
        r.put(NOW, "instructions", "round-two", 1, None, "old rule");
        assert_eq!(r.text(NOW, "instructions"), None);
        // An emptied box is something he hasn't saved.
        r.put(NOW, "instructions", "round-two", 2, None, "");
        assert_eq!(r.text(NOW, "instructions").as_deref(), Some(""));
    }

    #[test]
    fn only_his_own_visible_projects_have_drafts() {
        let r = Rig::new();
        r.put(NOW, "memory", "round-one", 1, None, "a");
        let theirs = json(&get(r.at(OTHER, NOW), "p1", Some("memory")));
        assert_eq!(theirs.get("draft"), &JValue::Null);
        for id in ["nobody", "cowork-diary-extras", "diary-x", ".."] {
            assert_eq!(get(r.at(ME, NOW), id, Some("memory")).status, 404, "{id}");
        }
        for of in [None, Some("goal"), Some("")] {
            assert_eq!(get(r.at(ME, NOW), "p1", of).status, 400);
        }
        assert_ne!(get(r.at("../x", NOW), "p1", Some("memory")).status, 200);
    }

    #[test]
    fn a_body_that_says_too_little_or_too_much_is_refused() {
        let r = Rig::new();
        let base = "a".repeat(64);
        let send = |body: &str, over: bool| put(r.at(ME, NOW), "p1", Some("instructions"), body.as_bytes(), over).status;
        let good = format!(r#"{{"text":"x","base":"{base}","edit":"round-one","step":1,"seen":null}}"#);
        for (a, b) in [
            (r#""x""#, "7"), ("round-one", "short"), ("round-one", "round one!"), (r#""step":1"#, r#""step":-1"#),
            (r#""seen":null"#, r#""seen":"1""#), (r#","seen":null"#, ""), (&base[..1], "Z"), ("{", ""),
        ] {
            assert_eq!(send(&good.replacen(a, b, 1), false), 400, "{b}");
        }
        assert_eq!(send(&good, true), 413);
        let long = |n: usize| good.replacen(r#""x""#, &format!("\"{}\"", "y".repeat(n)), 1);
        assert_eq!(send(&long(INSTRUCTIONS_MAX + 1), false), 413);
        assert!(!r.file().exists());
        assert_eq!(send(&long(INSTRUCTIONS_MAX), false), 200);
    }

    #[test]
    fn it_goes_with_the_project_and_with_the_account() {
        let r = Rig::new();
        r.put(NOW, "memory", "round-one", 1, None, "a");
        forget(r.at(OTHER, NOW), "p1");
        assert!(r.file().exists());
        forget(r.at(ME, NOW), "p1");
        assert!(!r.file().exists());
        r.put(NOW, "memory", "round-two", 1, None, "a");
        forget_account(r.0.path(), ME).unwrap();
        forget_account(r.0.path(), ME).unwrap();
        assert_eq!(std::fs::read_dir(r.0.path().join(ROOT)).unwrap().count(), 0);
    }

    #[test]
    fn a_link_in_its_place_is_not_followed() {
        let r = Rig::new();
        let aside = r.0.path().join("aside");
        std::fs::create_dir(&aside).unwrap();
        std::fs::create_dir(r.0.path().join(ROOT)).unwrap();
        std::os::unix::fs::symlink(&aside, account(r.0.path(), ME).unwrap()).unwrap();
        assert_eq!(get(r.at(ME, NOW), "p1", Some("memory")).status, 500);
        forget_account(r.0.path(), ME).unwrap();
        assert!(aside.exists());
    }
}
