//! A person's own Code folders (`NOEVIA_CODE_FOLDERS=1`, off): a chat project's files, or nothing at all, as a folder a
//! Code task works in without a chat project. Off, every address here is Node's 404.
//!
//! - `GET /api/code/folders`: the person's folders, and the operator's repositories.
//! - `POST /api/code/folders/preview`: what of a project would go in. Changes nothing; its token names exactly that.
//! - `POST /api/code/folders`: brings it in, or makes an empty folder. All is looked at again; anything else than what was
//!   shown is `preview_changed`. Longer than [`WAIT`]: 202 with a job, `GET /api/code/folders/jobs/{job}`.
//! - `GET|POST /api/code/folders/{id}/assistant`: which assistant a task there would go to now, and the person's yes to
//!   exactly that one when it is outside the house.
//! - `POST /api/code/tasks`: starts a task in a folder. `GET /api/code/tasks/{task}` and `/changes`, `POST …/approve`, `…/cancel`.
//!
//! Who: an administrator, signed in to the app itself (no device or service token), their own account. Anything of another
//! account's is not found. After a Diary read these stay shut with the account's other ways out (egress.rs).
//!
//! What goes in is server-projects `code_import`'s to say, asked in the preview and again in the import. Where it goes is
//! asked here: a model outside the house needs the person's yes for exactly that one (`cloudOk`), and none is ever given for
//! a project (or account) whose work stays here. Both are asked again at every start, once the engine is chosen, because
//! the assistant can change after the import; a yes ends as soon as another one is seen there. Such a task gets no goal, instructions, memories or chat titles, no Planner and
//! no reviewer, and the sandbox to itself (code-harness `Project::folder`).
//!
//! A refusal is a fixed code. No name, path or content goes into an error or a log line.
use crate::code_facts::Place;
use crate::code_routes::{self, answer, fail, read_json, text_of};
use crate::task_routes::{self, Facts};
use crate::{identity::Rejection, reply, App};
use axum::{
    body::Body,
    http::{Response, StatusCode},
    response::IntoResponse,
};
use code_harness::executor::Fail;
use code_harness::service::{Repo, Resolved};
use code_workspace::folders::{self, Folders};
use code_workspace::results::{Kind, Object, Objects};
use js_json::JValue;
use server_projects::code_import::{self, Guards, Picked, Refused, Selection};
use server_projects::task_journals::{self as journals, Surface};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

pub const SWITCH: &str = "NOEVIA_CODE_FOLDERS";
/// With this off core saves project files itself again.
const FRONT_WRITES: &str = "NOEVIA_RUST_PROJECT_WRITE";
/// Retired: nothing asks it, and the supervisor passes it on to nobody. Whoever sets it to anything but 1 wants core's
/// writers back, so that counts as off too; unset is the rule.
const FRONT_PROJECTS: &str = "NOEVIA_RUST_PROJECTS";
const FOLDERS: &str = "/api/code/folders";
const TASKS: &str = "/api/code/tasks";
/// Folders an account may have, and the bytes brought into them all.
const MAX_FOLDERS: usize = 20;
const MAX_ACCOUNT_BYTES: f64 = 1024.0 * 1024.0 * 1024.0;
/// What stays free on the disk.
const KEEP_FREE: u64 = 5 * 1024 * 1024 * 1024;
/// Previews and imports at once on this server; one more is `busy`.
pub(crate) const AT_ONCE: usize = 2;
/// How long a preview's token counts.
const TOKEN_MS: i64 = 10 * 60 * 1000;
/// An import that takes longer is answered with its job.
const WAIT: Duration = Duration::from_secs(5);
/// How long a finished job can be asked for.
const JOB_KEPT: Duration = Duration::from_secs(60 * 60);
const MAX_NAME: usize = 80;
/// The project a task in one of the operator's repositories belongs to, when it was started here. No chat project's id
/// has a colon.
const REPO: &str = "repo:";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    List,
    Preview,
    Make,
    Job(String),
    /// Which assistant a folder's tasks go to.
    Assistant(String),
    /// The person's yes to that one.
    Agree(String),
    Start,
    Task(String),
    Changes(String),
    /// One file of a change from a place on: the commit, the file's number, the place.
    Part(String, String, usize, usize),
    /// Takes a task's work into its folder.
    Accept(String),
    /// A ZIP of what a task or a folder holds, or only what would be in it.
    Files(Held, bool),
    Decide(String),
    Cancel(String),
    NotAllowed,
    Unknown,
}

/// Whose files are handed out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Held {
    Task(String),
    Folder(String),
}

/// The addresses that are this module's while the switch is on. `GET /api/code/tasks` stays task_routes.rs's.
pub fn parse(method: &str, path: &str) -> Option<Ask> {
    let get = method == "GET";
    let post = method == "POST";
    let only = |ok: bool, ask: Ask| Some(if ok { ask } else { Ask::NotAllowed });
    if path == TASKS {
        return if get { None } else { only(post, Ask::Start) };
    }
    if path == FOLDERS {
        return if get {
            Some(Ask::List)
        } else {
            only(post, Ask::Make)
        };
    }
    if let Some(rest) = path.strip_prefix(FOLDERS).and_then(|r| r.strip_prefix('/')) {
        return match rest.split_once('/') {
            None if rest == "preview" => only(post, Ask::Preview),
            Some(("jobs", job)) if !job.is_empty() => only(get, Ask::Job(job.to_owned())),
            Some((id, "assistant")) if folders::valid_id(id) => match method {
                "GET" => Some(Ask::Assistant(id.to_owned())),
                _ => only(post, Ask::Agree(id.to_owned())),
            },
            Some((id, what @ ("files" | "files/about"))) if folders::valid_id(id) => {
                only(get, Ask::Files(Held::Folder(id.to_owned()), what == "files"))
            }
            _ => Some(Ask::Unknown),
        };
    }
    let rest = path.strip_prefix(TASKS)?.strip_prefix('/')?;
    let (task, what) = rest.split_once('/').map_or((rest, ""), |(t, w)| (t, w));
    if !journals::valid_id(task) {
        return Some(Ask::Unknown);
    }
    let task = task.to_owned();
    match what {
        "" => only(get, Ask::Task(task)),
        "changes" => only(get, Ask::Changes(task)),
        "accept" => only(post, Ask::Accept(task)),
        "files" | "files/about" => only(get, Ask::Files(Held::Task(task), what == "files")),
        "approve" => only(post, Ask::Decide(task)),
        "cancel" => only(post, Ask::Cancel(task)),
        part if part.starts_with("changes/") => {
            let place: Vec<&str> = part.split('/').skip(1).collect();
            match place.as_slice() {
                [head, file, from] => match (file.parse(), from.parse()) {
                    (Ok(file), Ok(from)) => {
                        only(get, Ask::Part(task, (*head).to_owned(), file, from))
                    }
                    _ => Some(Ask::Unknown),
                },
                _ => Some(Ask::Unknown),
            }
        }
        _ => Some(Ask::Unknown),
    }
}

/// A refusal: status, code, and the sentence for one who reads the answer itself. The page writes its own.
type No = (u16, &'static str, &'static str);

const GONE: No = (404, "gone", "Not found");
const BUSY: No = (
    409,
    "busy",
    "Something else is being done with this right now. Try again shortly.",
);
const FAILED: No = (500, "failed", "Code request failed");
const UNAVAILABLE: No = (
    503,
    "unavailable",
    "Code folders are unavailable right now. Try again shortly.",
);
const NAME: No = (400, "name", "That name cannot be used.");
const NAME_TAKEN: No = (409, "name_taken", "Another folder has that name.");
const CHANGED: No = (
    409,
    "preview_changed",
    "This is no longer what was shown. Look at it again.",
);
const ALREADY: No = (
    409,
    "already_imported",
    "This project already has a Code folder.",
);
const LOCAL_ONLY: No = (
    409,
    "local_only",
    "This work stays on this server, and the coding assistant or a site would take it outside.",
);
const CLOUD_YES: No = (
    409,
    "cloud_needs_yes",
    "The coding assistant runs outside this server, and nobody has agreed to that for this folder.",
);
const OTHER_ASSISTANT: No = (
    409,
    "assistant_changed",
    "This is no longer the coding assistant that was shown. Look at it again.",
);
const EMPTY: No = (409, "empty", "Nothing of this project can go in.");
const TOO_LARGE: No = (
    409,
    "too_large",
    "This is more than a Code folder can hold.",
);
const TOO_MANY: No = (
    409,
    "too_many",
    "These are more files than a Code folder can hold.",
);
const FOLDERS_FULL: No = (
    409,
    "too_many_folders",
    "There is no room for another Code folder.",
);
const DISK_FULL: No = (
    507,
    "disk_full",
    "There is not enough free space on this server.",
);
const CLOSED: No = (
    409,
    "protected",
    "A file in this folder is protected now, so it can no longer be opened.",
);
const NO_PLANNER: No = (
    409,
    "planner_unavailable",
    "The Planner cannot work in this folder yet.",
);
const TOO_MUCH: No = (
    413,
    "too_large",
    "These files are more than one download can hold.",
);
const TOO_MANY_OUT: No = (
    413,
    "too_many",
    "These are more files than one download can hold.",
);
const NOTHING: No = (409, "none", "There is nothing in this that can be downloaded.");
const NOT_READY: No = (
    409,
    "not_released",
    "This task's own copy could not be put away cleanly, so its work can't be used.",
);
const RUNS: No = (
    409,
    "busy",
    "A task is working in this folder. Wait until it has ended.",
);
const OTHER_HEAD: No = (
    409,
    "changed",
    "This is no longer the change that was shown. Look at it again.",
);
const MOVED: No = (
    409,
    "moved",
    "The folder has changed since this task began, so nothing was taken over.",
);
const LEADS_OUT: No = (
    409,
    "unsafe",
    "This change holds a link that leads out of the folder, or another repository. Nothing was taken over.",
);
const NO_CHANGE: No = (409, "none", "This task changed nothing.");
const NOT_HERE: No = (
    409,
    "not_allowed",
    "Work can only be taken into a folder of your own.",
);
const NOT_TAKEN: No = (409, "refused", "The folder did not take this work. Nothing was changed.");
const BAD: No = (400, "invalid", "This request cannot be read.");
/// All a start's own check may refuse with: it goes through the service as its sentence.
const OF_A_START: [No; 5] = [LOCAL_ONLY, CLOUD_YES, CLOSED, UNAVAILABLE, GONE];

/// Whether all project files are written by this front, where who writes them is noted. If not, Code folders stay off
/// whatever [`SWITCH`] says: what an import goes by would have gaps nobody sees.
pub(crate) fn only_the_front_writes(get: &dyn Fn(&str) -> Option<String>) -> bool {
    let off = if get(FRONT_WRITES).as_deref() != Some("1") {
        FRONT_WRITES
    } else if get(FRONT_PROJECTS).is_some_and(|v| v != "1") {
        FRONT_PROJECTS
    } else {
        return true;
    };
    if get(SWITCH).as_deref() == Some("1") {
        eprintln!("noevia-server: {SWITCH} stays off: it needs {off}=1");
    }
    false
}

fn no((status, code, words): No) -> Response<Body> {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    answer(
        status,
        &JValue::obj([("error", JValue::from(words)), ("code", JValue::from(code))]),
    )
}

/// A service refusal as this module's, with a code. Words of git or the file system stay here.
fn refused(e: &Fail) -> Response<Body> {
    use code_harness::service::BUSY_ELSEWHERE;
    let words = e.public_message.as_deref().unwrap_or("");
    if let Some(known) = OF_A_START.iter().find(|n| n.2 == words) {
        return no(*known);
    }
    // What the service itself calls it.
    if let (Some(409), Some(code)) = (e.status, e.result.get("code").as_str()) {
        return answer(
            StatusCode::CONFLICT,
            &JValue::obj([("error", JValue::from(words)), ("code", JValue::from(code))]),
        );
    }
    let code = match (words, e.status) {
        (BUSY_ELSEWHERE, _) => "busy_elsewhere",
        ("This project already has a task running.", _) => "busy",
        ("", _) | (_, None) => return no(FAILED),
        (_, Some(404)) => return no(GONE),
        (_, Some(503)) => "unavailable",
        _ => "refused",
    };
    let status = e.status.and_then(|s| StatusCode::from_u16(s).ok());
    answer(
        status.unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        &JValue::obj([("error", JValue::from(words)), ("code", JValue::from(code))]),
    )
}

/// The account a request is for.
#[derive(Clone)]
struct Mine {
    app: Arc<App>,
    data_dir: PathBuf,
    dir: PathBuf,
    user: String,
}

impl Mine {
    fn folders(&self) -> Folders {
        Folders::new(&self.dir, code_workspace::git::Git::default())
    }

    fn projects(&self) -> Result<Vec<JValue>, No> {
        server_projects::store::read(&self.dir).map_err(|_| FAILED)
    }

    /// Whether the folder can't be opened any more, or not now: a file of it is the Diary's, or its storage can't be asked.
    fn closed(&self, id: &str, facts: &JValue) -> bool {
        let mark = self
            .dir
            .join(folders::DIR)
            .join(id)
            .join(code_import::CLOSED);
        // Only a mark that isn't there is none.
        !matches!(std::fs::symlink_metadata(mark), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
            || crate::project_routes::diary_folder(&self.app, &self.user)
                .is_none_or(|diary| code_import::now_private(&diary, facts))
    }

    /// A folder that can be worked in, with its facts.
    fn open(&self, id: &str) -> Result<JValue, No> {
        let facts = self.folders().facts(id).map_err(|_| GONE)?;
        if self.closed(id, &facts) {
            return Err(CLOSED);
        }
        Ok(facts)
    }

    /// Whether the person's yes for this folder was for the assistant that is there now. One for another ends here, so it
    /// doesn't count again should that one come back.
    fn agreed(&self, id: &str, facts: &JValue, place: &Place) -> bool {
        let given = facts.get("cloudFor");
        let now = given.as_str() == Some(&agreed_to(place));
        if !now && given.truthy() && self.agree_to(id, None).is_err() {
            eprintln!("[code] an old yes to an assistant could not be taken back");
        }
        now
    }

    fn agree_to(&self, id: &str, to: Option<String>) -> Result<(), No> {
        self.set_fact(id, "cloudFor", to.map_or(JValue::Null, JValue::Str))
    }

    /// Changes one fact of a folder and no other, one writer at a time.
    fn set_fact(&self, id: &str, name: &str, fact: JValue) -> Result<(), No> {
        static ONE: Mutex<()> = Mutex::new(());
        let _held = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let all = self.folders();
        let mut facts = all.facts(id).map_err(|_| GONE)?;
        server_projects::store::set(&mut facts, name, fact);
        all.set_facts(id, &facts).map_err(|_| FAILED)
    }

    /// Whether anything of the account ever touched the Diary, or that can't be ruled out. Blocking. With the Diary on, an
    /// agent may read it without any chat.
    fn diary_used(&self) -> bool {
        let on = self.app.writes.writer().ok().and_then(|writer| {
            let ask = "SELECT diary_enabled FROM user_features WHERE user_id=?1";
            writer
                .read(|r| r.row(ask, [&self.user], |row| row.get::<_, i64>(0)))
                .ok()
        });
        // No row: never on. No answer: maybe.
        on.is_none_or(|on| on.is_some_and(|v| v != 0))
            || crate::chat_graph::any_diary_chat(&self.data_dir, &self.user)
    }

    /// Whether the work in this folder may leave the house. One with a file that went in on the person's word never may,
    /// whatever the project, the mode or a yes say.
    fn leaves(&self, facts: &JValue) -> bool {
        !stays_home(facts) && self.may_leave(of_project(facts))
    }

    /// Whether what is in this folder may leave the house: only if the routing mode in force for its project, or for the
    /// account, says so. A project that is gone can't be asked.
    fn may_leave(&self, project: Option<&str>) -> bool {
        let project = match project {
            None => None,
            Some(id) => match self.projects() {
                Ok(all) => match server_projects::store::find(&all, id) {
                    Some(p) => Some(p.clone()),
                    None => return false,
                },
                Err(_) => return false,
            },
        };
        crate::chat_prepare_native::may_leave_the_house(&self.app, &self.user, project.as_ref())
    }
}

/// Kept in folder.json from the import on, and never taken back. Only a plain no is one.
fn stays_home(facts: &JValue) -> bool {
    facts.get("staysHome") != &JValue::Bool(false)
}

fn of_project(facts: &JValue) -> Option<&str> {
    facts.get("project").as_str()
}

/// What a yes to a cloud assistant was said for.
/// A yes to one is none to another, also when only its name or only its address is another.
fn agreed_to(place: &Place) -> String {
    hash(format!("{}\n{}", place.at.join("\n"), place.name).as_bytes())
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub async fn serve(
    app: &Arc<App>,
    authn: server_auth::Identity,
    data_dir: PathBuf,
    ask: Ask,
    body: Body,
) -> Response<Body> {
    let admin = authn.user.role == server_auth::Role::Admin;
    let user = authn.user.id.as_str().to_owned();
    match task_routes::code_flag(app, &user, admin).await {
        None => return task_routes::unreachable(),
        Some(Facts::Off) => {
            return reply::error(
                StatusCode::NOT_FOUND,
                "Code mode is not enabled on this server.",
                true,
            )
        }
        Some(Facts::Member) => {
            return reply::error(StatusCode::FORBIDDEN, "Administrator required", true)
        }
        Some(Facts::Front) => {}
        Some(Facts::Admin(_)) => return no(UNAVAILABLE),
    }
    // identity.rs gives a device token the member role; this holds for a service token too.
    if !matches!(authn.credential, server_auth::Credential::Session { .. }) {
        return reply::error(StatusCode::FORBIDDEN, "Administrator required", true);
    }
    match ask {
        Ask::Unknown => return no(GONE),
        Ask::NotAllowed => {
            return reply::error(StatusCode::METHOD_NOT_ALLOWED, "method not allowed", true)
        }
        // Stopping takes nothing out.
        Ask::Cancel(_) => {}
        _ => {
            if let Some(refused) = crate::egress::refuse_if_tenant_tainted(app, &user).await {
                return refused;
            }
        }
    }
    let Ok(dir) = server_projects::store::user_dir(&data_dir, &user) else {
        return no(FAILED);
    };
    let me = Mine {
        app: Arc::clone(app),
        data_dir,
        dir,
        user,
    };
    let body = match ask {
        Ask::Preview
        | Ask::Make
        | Ask::Agree(_)
        | Ask::Start
        | Ask::Accept(_)
        | Ask::Decide(_) => {
            match read_json(body).await {
                Ok(b) if b.is_object() => b,
                Ok(_) => return no(BAD),
                Err(r) => return *r,
            }
        }
        _ => JValue::Null,
    };
    let done = match ask {
        Ask::List => list(&me).await,
        Ask::Preview => preview(&me, &body).await,
        Ask::Make => make(&me, &body).await,
        Ask::Job(job) => job_of(&me, &job),
        Ask::Assistant(id) => assistant(&me, id).await,
        Ask::Agree(id) => agree(&me, id, &body).await,
        Ask::Start => start(&me, body).await,
        Ask::Task(task) => view(&me, task).await,
        Ask::Changes(task) => changes(&me, task).await,
        Ask::Part(task, head, file, from) => part(&me, task, head, file, from).await,
        Ask::Accept(task) => accept(&me, task, &body).await,
        Ask::Files(held, whole) => files(&me, held, whole).await,
        Ask::Decide(task) => decide(&me, task, &body).await,
        Ask::Cancel(task) => cancel(&me, task).await,
        Ask::NotAllowed | Ask::Unknown => Err(GONE),
    };
    done.unwrap_or_else(no)
}

type Done = Result<Response<Body>, No>;

async fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, No> + Send + 'static,
) -> Result<T, No> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or(Err(FAILED))
}

// ── the list ────────────────────────────────────────────────────────────────────────────────

/// The names of the account's own folders, for the task lists (task_routes.rs). Blocking.
pub(crate) fn names(dir: &Path) -> Vec<(String, JValue)> {
    let folders = Folders::new(dir, code_workspace::git::Git::default());
    let ids = folders.ids().unwrap_or_default();
    ids.into_iter()
        .filter_map(|id| {
            let name = folders.facts(&id).ok()?.get("name").clone();
            Some((id, name))
        })
        .collect()
}

/// The folder a task belongs to, as the task answers name it: `None` for a task of a chat project.
pub(crate) fn folder_of(names: &[(String, JValue)], project: &str) -> Option<JValue> {
    if let Some(repo) = project.strip_prefix(REPO) {
        return Some(named(repo, &JValue::from(repo)));
    }
    if !folders::valid_id(project) {
        return None;
    }
    let name = names.iter().find(|(id, _)| id == project);
    Some(name.map_or(JValue::Null, |(id, name)| named(id, name)))
}

fn named(id: &str, name: &JValue) -> JValue {
    JValue::obj([("id", JValue::from(id)), ("name", name.clone())])
}

/// One folder as the page reads it.
fn shown(
    me: &Mine,
    id: &str,
    facts: &JValue,
    projects: &[JValue],
    jobs: &[journals::Job],
) -> JValue {
    let files = match facts.get("files") {
        JValue::Arr(files) => files.as_slice(),
        _ => &[],
    };
    let project = of_project(facts)
        .and_then(|p| server_projects::store::find(projects, p))
        .map_or(JValue::Null, |p| {
            named(p.get("id").as_str().unwrap_or(""), p.get("name"))
        });
    let own = || jobs.iter().filter(|j| j.project_id.as_str() == Some(id));
    let service = code_routes::service(&me.app);
    let apart = own()
        .filter(|j| {
            let (base, head) = (j.checkpoint.get("baseSha"), j.checkpoint.get("headSha"));
            j.status.as_str() == Some("completed")
                && head.truthy()
                && head != base
                && whereabouts(&service, &me.dir, j) != Some("taken")
        })
        .count();
    // What it holds since a task's work was taken, else what was brought in.
    let now = facts.get("now");
    let files = now.get("files").as_num().unwrap_or(files.len() as f64);
    let closed = me.closed(id, facts);
    JValue::obj([
        ("id", JValue::from(id)),
        ("name", facts.get("name").clone()),
        ("kind", facts.get("kind").clone()),
        ("project", project),
        ("files", JValue::Num(files)),
        ("bytes", JValue::Num(size_of(facts))),
        ("importedAt", facts.get("importedAt").clone()),
        ("staysHome", JValue::Bool(stays_home(facts))),
        // Not cheap to know.
        ("newer", JValue::Null),
        (
            "running",
            JValue::Bool(own().any(|j| !journals::terminal(&j.status))),
        ),
        ("unaccepted", JValue::Num(apart as f64)),
        (
            "closed",
            if closed {
                JValue::from("protected")
            } else {
                JValue::Null
            },
        ),
        ("can", can(!closed && files > 0.0 && files <= FILES_OUT as f64 && size_of(facts) <= BYTES_OUT as f64)),
    ])
}

/// What the page may offer for one folder: `download` only when it would be given, by what is known without looking into
/// the repository.
fn can(download: bool) -> JValue {
    JValue::obj([("download", JValue::Bool(download))])
}

fn size_of(facts: &JValue) -> f64 {
    if let Some(bytes) = facts.get("now").get("bytes").as_num() {
        return bytes;
    }
    match facts.get("files") {
        JValue::Arr(files) => files.iter().filter_map(|f| f.get("size").as_num()).sum(),
        _ => 0.0,
    }
}

async fn list(me: &Mine) -> Done {
    let service = code_routes::service(&me.app);
    let me = me.clone();
    let body = off_thread(move || {
        // Recovers the tasks of a process that is gone, so none of them is shown as running.
        let dir = me.dir.to_str().ok_or(FAILED)?;
        let facts = service.facts(dir).map_err(|_| UNAVAILABLE)?;
        let projects = me.projects()?;
        let jobs = journals::list(&me.data_dir, &me.user, Surface::Code, None, false)
            .map_err(|_| FAILED)?;
        let all = me.folders();
        let mut rows = Vec::new();
        for id in all.ids().map_err(|_| FAILED)? {
            // One that can't be read is not shown as something it may not be.
            if let Ok(facts) = all.facts(&id) {
                rows.push(shown(&me, &id, &facts, &projects, &jobs));
            }
        }
        if let JValue::Arr(repos) = facts.get("repositories") {
            for id in repos.iter().filter_map(|r| r.get("id").as_str()) {
                rows.push(JValue::obj([
                    ("id", JValue::from(id)),
                    ("name", JValue::from(id)),
                    ("kind", JValue::from("server")),
                    ("can", can(false)),
                ]));
            }
        }
        let sandboxed = facts.get("sandboxed").as_bool() == Some(true);
        let can = JValue::obj([
            ("import", JValue::Bool(sandboxed)),
            ("empty", JValue::Bool(sandboxed)),
            ("refresh", JValue::Bool(false)),
            ("rename", JValue::Bool(false)),
            ("remove", JValue::Bool(false)),
        ]);
        Ok(JValue::obj([("can", can), ("folders", JValue::Arr(rows))]))
    })
    .await?;
    Ok(answer(StatusCode::OK, &body))
}

// ── preview and import ──────────────────────────────────────────────────────────────────────

/// What was found of a project, and where a task would send it.
struct Found {
    name: String,
    project_folder: JValue,
    chosen: Selection,
    leaves: bool,
}

/// Looks at the project's files with every guard. Blocking. Nothing else may change them meanwhile.
fn look(me: &Mine, project: &str, his: &code_import::Mine) -> Result<Found, No> {
    // Asked before anything of it is read; `select` asks again.
    if server_projects::store::internal_project_id(project)
        || crate::chat_graph::is_diary_space(project)
    {
        return Err(GONE);
    }
    let lock = server_projects::project_documents::source_lock(&me.user, project);
    let _held = lock.lock().unwrap_or_else(PoisonError::into_inner);
    let record =
        task_routes::project_record(&me.data_dir, &me.user, me.app.config.rust_projects, project)
            .map_err(|()| FAILED)?
            .ok_or(GONE)?;
    let diary = crate::project_routes::diary_folder(&me.app, &me.user).ok_or(UNAVAILABLE)?;
    let private = |name: &str| {
        let name = JValue::from(name);
        crate::brain_path_deny::brain_path_refusal(Some(false), Some(&me.dir), &name).is_some()
    };
    let pins: Vec<String> = ["opencode", "claude-code", "qwen-code", "pi", "deepseek"]
        .into_iter()
        .flat_map(|harness| code_harness_config::cwd_pin_paths(Some(harness)))
        .map(str::to_owned)
        .collect();
    let guards = Guards {
        diary: &diary,
        diary_used: me.diary_used(),
        mine: his,
        private: &private,
        pins: &pins,
    };
    let chosen = code_import::select(&me.dir, &record, &guards).map_err(|r| match r {
        Refused::Gone => GONE,
        Refused::Empty => EMPTY,
        Refused::TooMany => TOO_MANY,
        Refused::TooLarge => TOO_LARGE,
    })?;
    Ok(Found {
        name: record.get("name").as_str().unwrap_or("").to_owned(),
        project_folder: record.get("projectFolder").clone(),
        leaves: !chosen.stays_home && me.may_leave(Some(project)),
        chosen,
    })
}

/// Names one preview: this account, project, files, assistant and rule, until `until`. Only this process can make one.
fn token(me: &Mine, project: &str, found: &Found, place: &Place, until: i64) -> String {
    static SECRET: OnceLock<String> = OnceLock::new();
    let secret = SECRET.get_or_init(|| [new_id(), new_id()].concat());
    let mut all = Sha256::new();
    let mut add = |part: &str| {
        all.update((part.len() as u64).to_be_bytes());
        all.update(part.as_bytes());
    };
    for part in [
        secret,
        &me.user,
        project,
        &agreed_to(place),
        &until.to_string(),
    ] {
        add(part);
    }
    add(if place.cloud { "cloud" } else { "local" });
    add(if found.leaves { "may leave" } else { "stays" });
    add(if found.chosen.stays_home { "for good" } else { "" });
    for file in &found.chosen.files {
        add(&file.path);
        add(&file.sha256);
    }
    for (why, left) in &found.chosen.left {
        add(why.word());
        add(&left.count.to_string());
    }
    format!("{until}.{:x}", all.finalize())
}

fn new_id() -> String {
    server_projects::source_jobs::new_id()
}

fn goes_to(place: &Place) -> JValue {
    let kind = if place.cloud { "cloud" } else { "local" };
    let names = Some(&place.name).filter(|n| !n.is_empty());
    JValue::obj([
        ("kind", JValue::from(kind)),
        (
            "assistants",
            JValue::Arr(
                names
                    .into_iter()
                    .map(|n| JValue::from(n.as_str()))
                    .collect(),
            ),
        ),
    ])
}

async fn preview(me: &Mine, body: &JValue) -> Done {
    let project = body.get("projectId").as_str().ok_or(BAD)?.to_owned();
    let his = mine_of(body)?;
    let permit = Arc::clone(&me.app.code_folder_places)
        .try_acquire_owned()
        .map_err(|_| BUSY)?;
    let place = crate::code_facts::place(&me.app, &me.user)
        .await
        .ok_or(UNAVAILABLE)?;
    let me = me.clone();
    let body = off_thread(move || {
        let _held = permit;
        let none = Selection::default();
        let (found, why) = match look(&me, &project, &his) {
            Ok(found) => (Some(found), None),
            Err(n) if [EMPTY, TOO_LARGE, TOO_MANY].contains(&n) => (None, Some(n)),
            Err(n) => return Err(n),
        };
        let there = imported(&me, &project);
        let nothing = found.as_ref().is_some_and(|f| f.chosen.files.is_empty());
        let why = why
            .or_else(|| there.is_some().then_some(ALREADY))
            .or_else(|| nothing.then_some(EMPTY))
            .or_else(|| {
                found
                    .as_ref()
                    .is_some_and(|f| place.cloud && !f.leaves)
                    .then_some(LOCAL_ONLY)
            });
        let chosen = found.as_ref().map_or(&none, |f| &f.chosen);
        let left = chosen.left.iter().map(|(why, left)| {
            JValue::obj([
                ("reason", JValue::from(why.word())),
                ("count", JValue::Num(left.count as f64)),
                (
                    "names",
                    JValue::Arr(
                        left.names
                            .iter()
                            .map(|n| JValue::from(n.as_str()))
                            .collect(),
                    ),
                ),
            ])
        });
        let unsure = chosen.unsure.iter().map(|u| {
            JValue::obj([
                ("name", JValue::from(u.name.as_str())),
                ("fingerprint", JValue::from(u.sha256.as_str())),
                ("size", JValue::Num(u.size as f64)),
                ("taken", JValue::Bool(u.taken)),
            ])
        });
        let until = crate::identity::now_ms() + TOKEN_MS;
        let token = found
            .as_ref()
            .filter(|_| why.is_none())
            .map_or(JValue::Null, |f| {
                JValue::Str(token(&me, &project, f, &place, until))
            });
        Ok(JValue::obj([
            ("projectId", JValue::from(project.as_str())),
            (
                "name",
                found
                    .as_ref()
                    .map_or(JValue::Null, |f| JValue::from(f.name.as_str())),
            ),
            ("files", JValue::Num(chosen.files.len() as f64)),
            ("bytes", JValue::Num(chosen.bytes as f64)),
            ("leftOut", JValue::Arr(left.collect())),
            ("unsure", JValue::Arr(unsure.collect())),
            ("staysHome", JValue::Bool(chosen.stays_home)),
            ("goesTo", goes_to(&place)),
            ("allowed", JValue::Bool(why.is_none())),
            ("code", why.map_or(JValue::Null, |n| JValue::from(n.1))),
            // The one this project was brought into.
            ("folder", there.map_or(JValue::Null, JValue::Str)),
            ("token", token),
        ]))
    })
    .await?;
    Ok(answer(StatusCode::OK, &body))
}

/// The files the person says are theirs, as the last preview named them. Any other than one it asks about counts for
/// nothing (`code_import`).
fn mine_of(body: &JValue) -> Result<code_import::Mine, No> {
    let all: &[JValue] = match body.get("mine") {
        JValue::Undefined | JValue::Null => &[],
        JValue::Arr(all) if all.len() <= code_import::MAX_FILES => all.as_slice(),
        _ => return Err(BAD),
    };
    all.iter()
        .map(|f| {
            let (name, print) = (f.get("name").as_str()?, f.get("fingerprint").as_str()?);
            Some((name.to_owned(), print.to_owned()))
        })
        .collect::<Option<_>>()
        .ok_or(BAD)
}

/// The folder this project was brought into. One that can't be read counts for none; its name stays taken by its id only.
fn imported(me: &Mine, project: &str) -> Option<String> {
    let all = me.folders();
    let ids = all.ids().ok()?;
    ids.into_iter()
        .find(|id| all.facts(id).is_ok_and(|f| of_project(&f) == Some(project)))
}

/// 1 to [`MAX_NAME`] characters on one line, without control or direction characters and without `/`.
fn name_ok(name: &str) -> bool {
    let odd = |c: char| {
        c.is_control()
            || c == '/'
            || matches!(c, '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
            || js_json::wtf16::lone_unit(c).is_some()
    };
    let n = name.chars().count();
    (1..=MAX_NAME).contains(&n) && name.trim() == name && !name.chars().any(odd)
}

enum Job {
    Running,
    Done(Result<JValue, No>),
}

struct Kept {
    user: String,
    at: Instant,
    job: Job,
}

/// The imports that run, and those that ended a while ago, by job.
#[derive(Default)]
pub struct Jobs(Mutex<HashMap<String, Kept>>);

impl Jobs {
    fn all(&self) -> std::sync::MutexGuard<'_, HashMap<String, Kept>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn made(folder: JValue) -> Response<Body> {
    answer(StatusCode::CREATED, &JValue::obj([("folder", folder)]))
}

async fn make(me: &Mine, body: &JValue) -> Done {
    let name = body.get("name").as_str().unwrap_or("").to_owned();
    if !name_ok(&name) {
        return Err(NAME);
    }
    if !code_routes::service(&me.app).sandboxed() {
        return Err(UNAVAILABLE);
    }
    let from = match (body.get("empty").as_bool(), body.get("projectId").as_str()) {
        (Some(true), None) => None,
        (_, Some(project)) if body.get("empty").as_bool() != Some(true) => {
            let token = body.get("token").as_str().ok_or(CHANGED)?.to_owned();
            let place = crate::code_facts::place(&me.app, &me.user)
                .await
                .ok_or(UNAVAILABLE)?;
            Some(Import {
                project: project.to_owned(),
                token,
                mine: mine_of(body)?,
                place,
                cloud_ok: body.get("cloudOk") == &JValue::Bool(true),
            })
        }
        _ => return Err(BAD),
    };
    // One at a time an account, and few on the server.
    let permit = Arc::clone(&me.app.code_folder_places)
        .try_acquire_owned()
        .map_err(|_| BUSY)?;
    let job = new_id();
    {
        let mut all = me.app.code_folder_jobs.all();
        all.retain(|_, k| matches!(k.job, Job::Running) || k.at.elapsed() < JOB_KEPT);
        if all
            .values()
            .any(|k| k.user == me.user && matches!(k.job, Job::Running))
        {
            return Err(BUSY);
        }
        let kept = Kept {
            user: me.user.clone(),
            at: Instant::now(),
            job: Job::Running,
        };
        all.insert(job.clone(), kept);
    }
    let (id, mine, app) = (job.clone(), me.clone(), Arc::clone(&me.app));
    let mut work = crate::egress::spawn_in_context(async move {
        let done = off_thread(move || {
            let _held = permit;
            build(&mine, &name, from.as_ref())
        })
        .await;
        if let Some(kept) = app.code_folder_jobs.all().get_mut(&id) {
            kept.at = Instant::now();
            kept.job = Job::Done(done.clone());
        }
        done
    });
    match tokio::time::timeout(WAIT, &mut work).await {
        Ok(done) => {
            me.app.code_folder_jobs.all().remove(&job);
            done.unwrap_or(Err(FAILED)).map(made)
        }
        Err(_) => Ok(answer(
            StatusCode::ACCEPTED,
            &JValue::obj([("job", JValue::Str(job))]),
        )),
    }
}

fn job_of(me: &Mine, job: &str) -> Done {
    let all = me.app.code_folder_jobs.all();
    let kept = all.get(job).filter(|k| k.user == me.user).ok_or(GONE)?;
    let (state, folder, code) = match &kept.job {
        Job::Running => ("running", JValue::Null, JValue::Null),
        Job::Done(Ok(folder)) => ("done", folder.clone(), JValue::Null),
        Job::Done(Err(n)) => ("failed", JValue::Null, JValue::from(n.1)),
    };
    let body = JValue::obj([
        ("state", JValue::from(state)),
        ("folder", folder),
        ("code", code),
    ]);
    Ok(answer(StatusCode::OK, &body))
}

/// Takes away, as the server starts, what the last run left half made. Blocking. Off: nothing.
pub(crate) fn sweep_at_start(app: &App, account: &std::path::Path) {
    if app.config.code_folders {
        Folders::new(account, code_workspace::git::Git::default()).sweep_at_start();
    }
}

struct Import {
    project: String,
    token: String,
    mine: code_import::Mine,
    place: Place,
    cloud_ok: bool,
}

/// Makes the folder: everything is asked again here. Blocking.
fn build(me: &Mine, name: &str, from: Option<&Import>) -> Result<JValue, No> {
    let all = me.folders();
    all.sweep(std::time::SystemTime::now());
    let found = match from {
        None => None,
        Some(import) => {
            if imported(me, &import.project).is_some() {
                return Err(ALREADY);
            }
            let found = look(me, &import.project, &import.mine)?;
            let until = import
                .token
                .split('.')
                .next()
                .and_then(|t| t.parse::<i64>().ok());
            let fresh = until.is_some_and(|t| {
                t > crate::identity::now_ms()
                    && token(me, &import.project, &found, &import.place, t) == import.token
            });
            if !fresh {
                return Err(CHANGED);
            }
            if found.chosen.files.is_empty() {
                return Err(EMPTY);
            }
            if import.place.cloud && !found.leaves {
                return Err(LOCAL_ONLY);
            }
            if import.place.cloud && !import.cloud_ok {
                return Err(CLOUD_YES);
            }
            Some(found)
        }
    };
    let ids = all.ids().map_err(|_| FAILED)?;
    let mut bytes = found.as_ref().map_or(0.0, |f| f.chosen.bytes as f64);
    let folded = name.to_lowercase();
    for id in &ids {
        let facts = all.facts(id).map_err(|_| FAILED)?;
        bytes += size_of(&facts);
        if facts
            .get("name")
            .as_str()
            .is_some_and(|n| n.to_lowercase() == folded)
        {
            return Err(NAME_TAKEN);
        }
    }
    if ids.len() >= MAX_FOLDERS || bytes > MAX_ACCOUNT_BYTES {
        return Err(FOLDERS_FULL);
    }
    let disk = rustix::fs::statvfs(&me.dir).map_err(|_| FAILED)?;
    let free = disk.f_bavail.saturating_mul(disk.f_frsize);
    // The files, git's own copy of them, and the one a task gets.
    let need = found
        .as_ref()
        .map_or(0, |f| f.chosen.bytes.saturating_mul(3));
    if free < KEEP_FREE.saturating_add(need) {
        return Err(DISK_FULL);
    }
    let files: &[Picked] = found.as_ref().map_or(&[], |f| &f.chosen.files);
    let entries = files.iter().map(|f| {
        JValue::obj([
            ("path", JValue::from(f.path.as_str())),
            ("name", JValue::from(f.from.as_str())),
            (
                "source",
                f.source.as_deref().map_or(JValue::Null, JValue::from),
            ),
            ("sha256", JValue::from(f.sha256.as_str())),
            ("size", JValue::Num(f.bytes.len() as f64)),
        ])
    });
    let agreed = from.filter(|i| i.place.cloud).map(|i| agreed_to(&i.place));
    let facts = JValue::obj([
        ("version", JValue::Num(1.0)),
        (
            "kind",
            JValue::from(if from.is_some() { "import" } else { "empty" }),
        ),
        ("name", JValue::from(name)),
        (
            "project",
            from.map_or(JValue::Null, |i| JValue::from(i.project.as_str())),
        ),
        (
            "projectFolder",
            found
                .as_ref()
                .map_or(JValue::Null, |f| f.project_folder.clone()),
        ),
        ("files", JValue::Arr(entries.collect())),
        ("importedAt", JValue::Num(crate::identity::now_ms() as f64)),
        ("cloudFor", agreed.map_or(JValue::Null, JValue::Str)),
        (
            "staysHome",
            JValue::Bool(found.as_ref().is_some_and(|f| f.chosen.stays_home)),
        ),
    ]);
    let plain: Vec<folders::File<'_>> = files
        .iter()
        .map(|f| folders::File {
            path: &f.path,
            bytes: &f.bytes,
        })
        .collect();
    let id = format!("f_{}", new_id().replace('-', ""));
    all.create(&id, &plain, &facts).map_err(|e| {
        eprintln!(
            "[code] a folder of {} files could not be made: {:?}",
            plain.len(),
            e.kind()
        );
        if e.raw_os_error() == Some(rustix::io::Errno::NOSPC.raw_os_error()) {
            DISK_FULL
        } else {
            FAILED
        }
    })?;
    println!("[code] a folder of {} files was made", plain.len());
    Ok(shown(
        me,
        &id,
        &facts,
        &me.projects().unwrap_or_default(),
        &[],
    ))
}

// ── the assistant outside the house ─────────────────────────────────────────────────────────

/// Where a task in this folder would go now, and whether the person agreed to that.
async fn assistant(me: &Mine, id: String) -> Done {
    let place = crate::code_facts::place(&me.app, &me.user)
        .await
        .ok_or(UNAVAILABLE)?;
    let me = me.clone();
    let body = off_thread(move || {
        let facts = me.open(&id)?;
        let agreed = me.agreed(&id, &facts, &place);
        let stays = place.cloud && !me.leaves(&facts);
        let named = if place.cloud {
            JValue::Str(agreed_to(&place))
        } else {
            JValue::Null
        };
        Ok(JValue::obj([
            ("goesTo", goes_to(&place)),
            ("assistant", named),
            ("agreed", JValue::Bool(!place.cloud || agreed)),
            ("allowed", JValue::Bool(!stays)),
            (
                "code",
                if stays {
                    JValue::from(LOCAL_ONLY.1)
                } else {
                    JValue::Null
                },
            ),
        ]))
    })
    .await?;
    Ok(answer(StatusCode::OK, &body))
}

/// The person's yes to the assistant they were shown, for this folder alone. Asked as at the import: a folder that is
/// closed, or whose work stays here, gets none.
async fn agree(me: &Mine, id: String, body: &JValue) -> Done {
    let shown = body.get("assistant").as_str().ok_or(BAD)?.to_owned();
    if body.get("cloudOk") != &JValue::Bool(true) {
        return Err(BAD);
    }
    let place = crate::code_facts::place(&me.app, &me.user)
        .await
        .ok_or(UNAVAILABLE)?;
    let me = me.clone();
    off_thread(move || {
        let facts = me.open(&id)?;
        if !place.cloud || shown != agreed_to(&place) {
            return Err(OTHER_ASSISTANT);
        }
        if !me.leaves(&facts) {
            return Err(LOCAL_ONLY);
        }
        me.agree_to(&id, Some(shown))
    })
    .await?;
    Ok(answer(
        StatusCode::OK,
        &JValue::obj([("ok", JValue::Bool(true))]),
    ))
}

// ── tasks ───────────────────────────────────────────────────────────────────────────────────

/// Asked once the engine of a start in an own folder is chosen, with nothing started yet: whether that folder's files may go
/// where that engine is.
pub(crate) async fn checked(
    app: &Arc<App>,
    user: &str,
    id: &str,
    sites: bool,
    resolved: &Resolved,
) -> Result<(), Fail> {
    let refuse = |n: No| fail(n.0, n.2);
    let place = crate::code_facts::place(app, user)
        .await
        .ok_or_else(|| refuse(UNAVAILABLE))?;
    // What the start holds must be what was just looked at.
    let facts = resolved.facts.as_ref().ok_or_else(|| refuse(UNAVAILABLE))?;
    let held = facts.get("engine").get("baseUrl").as_str();
    if held.is_some_and(|at| !place.at.iter().any(|p| p == at)) {
        return Err(refuse(UNAVAILABLE));
    }
    let data_dir = app
        .config
        .data_dir
        .clone()
        .ok_or_else(|| refuse(UNAVAILABLE))?;
    let dir = server_projects::store::user_dir(&data_dir, user).map_err(|_| refuse(UNAVAILABLE))?;
    let me = Mine {
        app: Arc::clone(app),
        data_dir,
        dir,
        user: user.to_owned(),
    };
    let id = id.to_owned();
    off_thread(move || {
        let facts = me.open(&id)?;
        // A site is a way out too, whatever the model.
        if (place.cloud || sites) && !me.leaves(&facts) {
            return Err(LOCAL_ONLY);
        }
        if !me.agreed(&id, &facts, &place) && place.cloud {
            return Err(CLOUD_YES);
        }
        Ok(())
    })
    .await
    .map_err(refuse)
}

/// Whether the task asks for a way to other machines. Sites named without the capability open nothing today; asking is
/// enough all the same.
fn asks_for_sites(body: &JValue) -> bool {
    let asked = |v: &JValue| {
        v.as_str()
            .is_some_and(|c| code_harness::service::OFFLINE.contains(&c) || c == "git_push")
    };
    matches!(body.get("capabilities"), JValue::Arr(all) if all.iter().any(asked))
        || !matches!(body.get("domains"), JValue::Undefined | JValue::Null | JValue::Arr(_))
        || matches!(body.get("domains"), JValue::Arr(all) if !all.is_empty())
}

async fn start(me: &Mine, body: JValue) -> Done {
    let id = body.get("folder").as_str().ok_or(BAD)?.to_owned();
    let place = if folders::valid_id(&id) {
        let mine = me.clone();
        let at = id.clone();
        let path = off_thread(move || {
            mine.open(&at)?;
            let repo = mine.folders().repo(&at).map_err(|_| GONE)?;
            repo.to_str().map(str::to_owned).ok_or(FAILED)
        })
        .await?;
        let planned = body.get("promptPreparation");
        if planned.truthy() && planned.as_str() != Some("direct") {
            return Err(NO_PLANNER);
        }
        code_routes::Place {
            project: id.clone(),
            record: JValue::obj([("id", JValue::from(id.as_str()))]),
            outside: true,
            folder: Some(Repo { id, path }),
            sites: asks_for_sites(&body),
        }
    } else {
        // The service knows the operator's repositories; one it doesn't know is refused there.
        code_routes::Place {
            project: format!("{REPO}{id}"),
            record: JValue::obj([("id", JValue::Str(format!("{REPO}{id}")))]),
            outside: true,
            folder: None,
            sites: false,
        }
    };
    let mut body = body;
    let folder = body.get("folder").clone();
    server_projects::store::set(&mut body, "repository", folder);
    let dir = me.dir.to_str().ok_or(FAILED)?.to_owned();
    let service = code_routes::service(&me.app);
    Ok(
        match code_routes::start(&me.app, service, dir, me.user.clone(), place, body, true).await {
            Some((Ok(task), _)) => answer(StatusCode::ACCEPTED, &without_path(task)),
            Some((Err(e), _)) => refused(&e),
            None => Rejection::Unavailable.into_response(),
        },
    )
}

/// The start's answer without the place of its tree on this machine.
fn without_path(task: JValue) -> JValue {
    match task {
        JValue::Obj(items) => JValue::Obj(
            items
                .into_iter()
                .filter(|(k, _)| k != "workspace")
                .collect(),
        ),
        other => other,
    }
}

/// The task of this account, by its id alone: the project, folder or repository it belongs to. Another account's, one of a
/// project that is gone or kept from him, and none at all are the same.
fn owner(me: &Mine, task: &str, stopping: bool) -> Result<(String, journals::Job), No> {
    let jobs =
        journals::list(&me.data_dir, &me.user, Surface::Code, None, false).map_err(|_| FAILED)?;
    let job = jobs
        .into_iter()
        .find(|j| j.id.as_str() == Some(task))
        .ok_or(GONE)?;
    let project = job.project_id.as_str().ok_or(GONE)?.to_owned();
    if folders::valid_id(&project) {
        match me.open(&project) {
            Ok(_) => {}
            // Whatever became of the folder, its task can be stopped.
            Err(_) if stopping => {}
            Err(n) => return Err(n),
        }
    } else if !project.starts_with(REPO) {
        if server_projects::store::internal_project_id(&project)
            || crate::chat_graph::is_diary_space(&project)
        {
            return Err(GONE);
        }
        server_projects::store::find(&me.projects()?, &project).ok_or(GONE)?;
    }
    Ok((project, job))
}

async fn view(me: &Mine, task: String) -> Done {
    let service = code_routes::service(&me.app);
    let me = me.clone();
    let body = off_thread(move || {
        let facts = service
            .facts(me.dir.to_str().ok_or(FAILED)?)
            .map_err(|_| UNAVAILABLE)?;
        let (project, job) = owner(&me, &task, false)?;
        let view = journals::code_view(&job, &task_routes::card_of(&facts, &job));
        let mut view = task_routes::with_holds(view, &job);
        server_projects::store::set(&mut view, "work", journals::work_view(&job));
        let folder = folder_of(&names(&me.dir), &project).unwrap_or(JValue::Null);
        server_projects::store::set(&mut view, "folder", folder);
        let outcome = outcome(&service, &me, &project, &job)?;
        server_projects::store::set(&mut view, "outcome", outcome);
        Ok(view)
    })
    .await?;
    Ok(answer(StatusCode::OK, &body))
}

/// One call of the service for a task of this account.
async fn with_task(
    me: &Mine,
    task: String,
    stopping: bool,
    call: impl FnOnce(&code_harness::service::Service, &str, &str, &str) -> Result<JValue, Fail>
        + Send
        + 'static,
) -> Done {
    let service = code_routes::service(&me.app);
    let me = me.clone();
    off_thread(move || {
        let (project, _) = owner(&me, &task, stopping)?;
        let dir = me.dir.to_str().ok_or(FAILED)?;
        Ok(match call(&service, dir, &project, &task) {
            Ok(v) => answer(StatusCode::OK, &v),
            Err(e) => refused(&e),
        })
    })
    .await
}

async fn changes(me: &Mine, task: String) -> Done {
    let permit = Arc::clone(&me.app.code_changes_reads)
        .try_acquire_owned()
        .map_err(|_| UNAVAILABLE)?;
    with_task(me, task, false, move |service, dir, project, task| {
        let _held = permit;
        service.changes(dir, project, task)
    })
    .await
}

// ── the result ──────────────────────────────────────────────────────────────────────────────

/// Where a stopped task's work is; `None` while it runs.
pub(crate) fn whereabouts(
    service: &code_harness::service::Service,
    dir: &Path,
    job: &journals::Job,
) -> Option<&'static str> {
    if !journals::terminal(&job.status) {
        return None;
    }
    Some(match (dir.to_str(), job.id.as_str()) {
        (Some(dir), Some(task)) => service.whereabouts(dir, task),
        _ => "unknown",
    })
}

/// `outcome` of a task: where its work is, whether it can be taken into the folder now and if not why, and for which
/// commit. Null while it runs.
fn outcome(
    service: &code_harness::service::Service,
    me: &Mine,
    project: &str,
    job: &journals::Job,
) -> Result<JValue, No> {
    let Some(state) = whereabouts(service, &me.dir, job) else {
        return Ok(JValue::Null);
    };
    let dir = me.dir.to_str().ok_or(FAILED)?;
    let task = job.id.as_str().ok_or(FAILED)?;
    let head = service
        .outcome(dir, project, task)
        .ok()
        .flatten()
        .map(|(_, _, head)| head);
    let code = match (state, &head) {
        ("apart", Some(head)) => service
            .untakeable(dir, project, task, head)
            .unwrap_or(Some("refused")),
        ("none", _) => Some("none"),
        ("taken", _) => Some("taken"),
        _ => Some("not_released"),
    };
    Ok(JValue::obj([
        ("state", JValue::from(state)),
        ("canTake", JValue::Bool(code.is_none())),
        ("code", code.map_or(JValue::Null, JValue::from)),
        ("head", head.map_or(JValue::Null, JValue::Str)),
    ]))
}

/// The person's own press: the task's work goes into its folder, for the very commit they were shown, or nothing changes.
async fn accept(me: &Mine, task: String, body: &JValue) -> Done {
    let head = body.get("head").as_str().ok_or(BAD)?.to_owned();
    let service = code_routes::service(&me.app);
    let (mine, at) = (me.clone(), task.clone());
    off_thread(move || {
        let (project, _) = owner(&mine, &at, false)?;
        let dir = mine.dir.to_str().ok_or(FAILED)?;
        let refused = service.take(dir, &project, &at, &head).map_err(|_| FAILED)?;
        if let Some(why) = refused {
            return Err(match why {
                "busy" => RUNS,
                "changed" => OTHER_HEAD,
                "moved" => MOVED,
                "unsafe" => LEADS_OUT,
                "none" => NO_CHANGE,
                "not_released" => NOT_READY,
                "not_allowed" => NOT_HERE,
                _ => NOT_TAKEN,
            });
        }
        // Only what the list says of its size. The work is in the folder whether or not this can be kept.
        let held = mine
            .folders()
            .objects(&project)
            .and_then(|o| o.list(&o.tip(folders::MAIN)?));
        let kept = held.map_err(|_| FAILED).and_then(|all| {
            let bytes: u64 = all.iter().map(|o| o.size).sum();
            let now = JValue::obj([
                ("files", JValue::Num(all.len() as f64)),
                ("bytes", JValue::Num(bytes as f64)),
            ]);
            mine.set_fact(&project, "now", now)
        });
        if kept.is_err() {
            eprintln!("[code] the size of a folder could not be kept");
        }
        println!("[code] a task's work was taken into its folder");
        Ok(())
    })
    .await?;
    view(me, task).await
}

/// Files in one download, and all their bytes.
const FILES_OUT: usize = 5000;
const BYTES_OUT: u64 = 100 * 1024 * 1024;

/// What of a commit is handed out, and what stays out and why.
struct Out {
    objects: Objects,
    head: String,
    files: Vec<(String, Object)>,
    left: Vec<(&'static str, String)>,
    gone: Vec<String>,
    /// Files whose change can't be read as lines, with their sizes: all the person gets to see of them.
    binary: Vec<(String, u64)>,
    /// The folder's name, for the ZIP's.
    name: String,
}

impl Out {
    fn refusal(&self) -> Option<No> {
        let bytes: u64 = self.files.iter().map(|(_, o)| o.size).sum();
        if self.files.len() > FILES_OUT {
            Some(TOO_MANY_OUT)
        } else if bytes > BYTES_OUT {
            Some(TOO_MUCH)
        } else if self.files.is_empty() {
            Some(NOTHING)
        } else {
            None
        }
    }

    fn about(&self) -> JValue {
        const NAMES: usize = 20;
        let some = |names: &[&String]| {
            let names = names.iter().take(NAMES);
            JValue::Arr(names.map(|n| JValue::from(n.as_str())).collect())
        };
        let mut left: Vec<(&str, Vec<&String>)> = Vec::new();
        for (why, name) in &self.left {
            match left.iter_mut().find(|(w, _)| w == why) {
                Some((_, names)) => names.push(name),
                None => left.push((*why, vec![name])),
            }
        }
        let left = left.iter().map(|(why, names)| {
            JValue::obj([
                ("reason", JValue::from(*why)),
                ("count", JValue::Num(names.len() as f64)),
                ("names", some(names)),
            ])
        });
        let gone: Vec<&String> = self.gone.iter().collect();
        let no = self.refusal();
        JValue::obj([
            ("files", JValue::Num(self.files.len() as f64)),
            (
                "bytes",
                JValue::Num(self.files.iter().map(|(_, o)| o.size).sum::<u64>() as f64),
            ),
            ("leftOut", JValue::Arr(left.collect())),
            (
                "deleted",
                JValue::obj([
                    ("count", JValue::Num(gone.len() as f64)),
                    ("names", some(&gone)),
                ]),
            ),
            (
                "binary",
                JValue::obj([
                    ("count", JValue::Num(self.binary.len() as f64)),
                    (
                        "files",
                        JValue::Arr(
                            self.binary
                                .iter()
                                .take(NAMES)
                                .map(|(name, size)| {
                                    JValue::obj([
                                        ("name", JValue::from(name.as_str())),
                                        ("size", JValue::Num(*size as f64)),
                                    ])
                                })
                                .collect(),
                        ),
                    ),
                ]),
            ),
            ("head", JValue::from(self.head.as_str())),
            ("allowed", JValue::Bool(no.is_none())),
            ("code", no.map_or(JValue::Null, |n| JValue::from(n.1))),
        ])
    }

    /// Written through a file of its own in `dir`, some files at a time, while the drive has room (server-export `disk`).
    fn zip(&self, dir: &Path) -> Result<(server_export::Spool, u64), No> {
        /// Bytes read from the repository at once, but for a single larger file.
        const AT_ONCE: u64 = 16 * 1024 * 1024;
        if let Some(no) = self.refusal() {
            return Err(no);
        }
        let failed = |e: server_export::Error| match e {
            server_export::Error::Io(std::io::ErrorKind::StorageFull) => DISK_FULL,
            _ => FAILED,
        };
        let disk = server_export::disk::Disk::new(dir, server_export::disk::space());
        let out = server_export::Spool::new(&disk);
        let mut zip = server_export::ZipWriter::new(out, crate::identity::now_ms()).map_err(failed)?;
        let mut rest = self.files.as_slice();
        while !rest.is_empty() {
            let mut bytes = 0;
            let more = rest.iter().take_while(|(_, o)| {
                bytes += o.size;
                bytes <= AT_ONCE
            });
            let (now, later) = rest.split_at(more.count().max(1));
            rest = later;
            let wanted: Vec<&Object> = now.iter().map(|(_, o)| o).collect();
            let read = self.objects.read(&wanted).map_err(|_| FAILED)?;
            for ((name, _), bytes) in now.iter().zip(read) {
                zip.begin(name.clone()).map_err(failed)?;
                zip.write(&bytes).map_err(failed)?;
                zip.end().map_err(failed)?;
            }
        }
        zip.finish().map_err(failed)
    }
}

/// Looks at what is asked for, with the same checks as reading it. Blocking.
fn held(me: &Mine, held: &Held) -> Result<Out, No> {
    let (objects, head, all, gone, binary, name) = match held {
        Held::Folder(id) => {
            let facts = me.open(id)?;
            let objects = me.folders().objects(id).map_err(|_| GONE)?;
            let head = objects.tip(folders::MAIN).map_err(|_| FAILED)?;
            let all = objects.list(&head).map_err(|_| FAILED)?;
            let name = facts.get("name").as_str().unwrap_or("").to_owned();
            (objects, head, all, Vec::new(), Vec::new(), name)
        }
        Held::Task(task) => {
            let (project, job) = owner(me, task, false)?;
            if !journals::terminal(&job.status) {
                return Err(RUNS);
            }
            let service = code_routes::service(&me.app);
            let dir = me.dir.to_str().ok_or(FAILED)?;
            let (objects, base, head) = service
                .outcome(dir, &project, task)
                .map_err(|_| FAILED)?
                .ok_or(NOT_READY)?;
            let changed = objects.changed(&base, &head).map_err(|_| FAILED)?;
            let folder = folder_of(&names(&me.dir), &project).unwrap_or(JValue::Null);
            let name = folder.get("name").as_str().unwrap_or("").to_owned();
            let binary = changed
                .files
                .iter()
                .filter(|o| changed.binary.contains(&o.path))
                .map(|o| (o.path.clone(), o.size))
                .collect();
            (objects, head, changed.files, changed.gone, binary, name)
        }
    };
    let (mut files, mut left) = (Vec::new(), Vec::new());
    let (plain, odd): (Vec<Object>, Vec<Object>) =
        all.into_iter().partition(|o| o.kind == Kind::File);
    left.extend(odd.into_iter().map(|o| match o.kind {
        Kind::Link => ("link", o.path),
        _ => ("repository", o.path),
    }));
    let paths: Vec<&str> = plain.iter().map(|o| o.path.as_str()).collect();
    let may = code_import::handed_out(&paths);
    for (object, name) in plain.into_iter().zip(may) {
        match name {
            Ok(_) if object.size > code_import::MAX_FILE => left.push(("too_large", object.path)),
            Ok(name) => files.push((name, object)),
            Err(why) => left.push((why.word(), object.path)),
        }
    }
    Ok(Out {
        objects,
        head,
        files,
        left,
        gone,
        binary,
        name,
    })
}

async fn files(me: &Mine, what: Held, whole: bool) -> Done {
    let permit = Arc::clone(&me.app.code_folder_places)
        .try_acquire_owned()
        .map_err(|_| BUSY)?;
    let me = me.clone();
    off_thread(move || {
        let out = held(&me, &what)?;
        if !whole {
            return Ok(answer(StatusCode::OK, &out.about()));
        }
        let (zip, len) = out.zip(&me.data_dir)?;
        // Its place is free again once it is sent: until then its file takes room.
        let place = Box::new(permit);
        Ok(crate::export_routes::zip_reply(zip, len, &zip_name(&out.name), place))
    })
    .await
}

/// `attachment` under the folder's name: letters and digits every program reads, and the name itself for those that can.
fn zip_name(name: &str) -> String {
    let name = if name.is_empty() { "Code" } else { name };
    let plain: String = name
        .chars()
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | ' ' | '-' | '_' => c,
            _ => '-',
        })
        .collect();
    let exact: String = name
        .bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' => char::from(b).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    format!("attachment; filename=\"{plain}.zip\"; filename*=UTF-8''{exact}.zip")
}

async fn part(me: &Mine, task: String, head: String, file: usize, from: usize) -> Done {
    let permit = Arc::clone(&me.app.code_changes_reads)
        .try_acquire_owned()
        .map_err(|_| UNAVAILABLE)?;
    with_task(me, task, false, move |service, dir, project, task| {
        let _held = permit;
        service.change_part(dir, project, task, (&head, file, from))
    })
    .await
}

/// The answer to a task's question. It may wake a task that slept, and that is a start: whether the folder is open, its work
/// may leave and the assistant is the one the person said yes to is asked again (`checked`).
async fn decide(me: &Mine, task: String, body: &JValue) -> Done {
    let said = (
        text_of(body.get("decision")),
        text_of(body.get("approvalId")),
    );
    let (mine, at) = (me.clone(), task.clone());
    let (project, sites) = off_thread(move || {
        let (project, job) = owner(&mine, &at, false)?;
        let asked = JValue::obj([("capabilities", job.capabilities.clone())]);
        Ok((project, asks_for_sites(&asked)))
    })
    .await?;
    let place = if folders::valid_id(&project) {
        let path = me.folders().repo(&project).map_err(|_| GONE)?;
        let path = path.to_str().ok_or(FAILED)?.to_owned();
        code_routes::Place {
            record: JValue::obj([("id", JValue::from(project.as_str()))]),
            outside: true,
            folder: Some(Repo {
                id: project.clone(),
                path,
            }),
            project,
            sites,
        }
    } else if project.starts_with(REPO) {
        code_routes::Place {
            record: JValue::obj([("id", JValue::from(project.as_str()))]),
            outside: true,
            folder: None,
            project,
            sites: false,
        }
    } else {
        let all = me.projects()?;
        let record = server_projects::store::find(&all, &project).ok_or(GONE)?;
        code_routes::Place {
            record: record.clone(),
            outside: false,
            folder: None,
            project,
            sites: false,
        }
    };
    let dir = me.dir.to_str().ok_or(FAILED)?.to_owned();
    let service = code_routes::service(&me.app);
    let done = code_routes::decide(&me.app, service, dir, me.user.clone(), place, task, said, true);
    Ok(match done.await {
        Some(Ok(v)) => answer(StatusCode::OK, &v),
        Some(Err(e)) => refused(&e),
        None => Rejection::Unavailable.into_response(),
    })
}

async fn cancel(me: &Mine, task: String) -> Done {
    with_task(me, task, true, |service, dir, project, task| {
        service.cancel(dir, project, task)
    })
    .await
}

/// Stops the tasks in folders of this account that are closed now. Called when copies of the Diary were taken out of the
/// projects. Blocking.
pub(crate) fn stop_closed(app: &App, user: &str, dir: &Path) {
    // Nothing has run in this process without it.
    let (Some(service), Some(dir), Some(data_dir)) = (
        app.code_service.get(),
        dir.to_str(),
        app.config.data_dir.as_deref(),
    ) else {
        return;
    };
    let Ok(jobs) = journals::list(data_dir, user, Surface::Code, None, true) else {
        return;
    };
    for job in jobs {
        let (Some(task), Some(folder)) = (job.id.as_str(), job.project_id.as_str()) else {
            continue;
        };
        let mark = Path::new(dir)
            .join(folders::DIR)
            .join(folder)
            .join(code_import::CLOSED);
        if folders::valid_id(folder) && std::fs::symlink_metadata(mark).is_ok() {
            let _ = service.cancel(dir, folder, task);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const T: &str = "01234567-89ab-cdef-0123-456789abcdef";
    const ID: &str = "f_0123456789abcdef0123456789abcdef";

    #[test]
    fn the_addresses_and_their_methods() {
        let task = |tail: &str| format!("/api/code/tasks/{T}{tail}");
        for (m, p, want) in [
            ("GET", "/api/code/folders".to_owned(), Some(Ask::List)),
            ("POST", "/api/code/folders".to_owned(), Some(Ask::Make)),
            ("PUT", "/api/code/folders".to_owned(), Some(Ask::NotAllowed)),
            (
                "POST",
                "/api/code/folders/preview".to_owned(),
                Some(Ask::Preview),
            ),
            (
                "GET",
                "/api/code/folders/preview".to_owned(),
                Some(Ask::NotAllowed),
            ),
            (
                "GET",
                "/api/code/folders/jobs/j".to_owned(),
                Some(Ask::Job("j".into())),
            ),
            (
                "DELETE",
                "/api/code/folders/f_x".to_owned(),
                Some(Ask::Unknown),
            ),
            ("GET", "/api/code/tasks".to_owned(), None),
            (
                "GET",
                format!("/api/code/folders/{ID}/assistant"),
                Some(Ask::Assistant(ID.into())),
            ),
            (
                "POST",
                format!("/api/code/folders/{ID}/assistant"),
                Some(Ask::Agree(ID.into())),
            ),
            (
                "DELETE",
                format!("/api/code/folders/{ID}/assistant"),
                Some(Ask::NotAllowed),
            ),
            (
                "POST",
                "/api/code/folders/f_x/assistant".to_owned(),
                Some(Ask::Unknown),
            ),
            ("POST", "/api/code/tasks".to_owned(), Some(Ask::Start)),
            ("GET", task(""), Some(Ask::Task(T.into()))),
            ("GET", task("/changes"), Some(Ask::Changes(T.into()))),
            ("POST", task("/approve"), Some(Ask::Decide(T.into()))),
            ("GET", task("/approve"), Some(Ask::NotAllowed)),
            ("POST", task("/cancel"), Some(Ask::Cancel(T.into()))),
            ("POST", task("/accept"), Some(Ask::Accept(T.into()))),
            ("GET", task("/accept"), Some(Ask::NotAllowed)),
            (
                "GET",
                task("/files"),
                Some(Ask::Files(Held::Task(T.into()), true)),
            ),
            (
                "GET",
                task("/files/about"),
                Some(Ask::Files(Held::Task(T.into()), false)),
            ),
            ("POST", task("/files"), Some(Ask::NotAllowed)),
            ("GET", task("/files/x"), Some(Ask::Unknown)),
            (
                "GET",
                format!("/api/code/folders/{ID}/files"),
                Some(Ask::Files(Held::Folder(ID.into()), true)),
            ),
            (
                "GET",
                task("/changes/abc/2/30"),
                Some(Ask::Part(T.into(), "abc".into(), 2, 30)),
            ),
            ("GET", task("/changes/abc/-1/0"), Some(Ask::Unknown)),
            ("GET", task("/changes/abc/1"), Some(Ask::Unknown)),
            ("GET", "/api/code/tasks/nope".to_owned(), Some(Ask::Unknown)),
            ("GET", "/api/code/foldersx".to_owned(), None),
            ("GET", "/api/code/active".to_owned(), None),
        ] {
            assert_eq!(parse(m, &p), want, "{m} {p}");
        }
    }

    #[test]
    fn a_folder_name_is_one_plain_line() {
        for ok in ["Garden plan", "a", "Küche 2", &"x".repeat(MAX_NAME)] {
            assert!(name_ok(ok), "{ok}");
        }
        for bad in [
            "",
            " a",
            "a ",
            "a/b",
            "a\nb",
            "a\u{202e}b",
            "a\u{200b}",
            &"x".repeat(MAX_NAME + 1),
        ] {
            assert!(!name_ok(bad), "{bad:?}");
        }
    }
}
