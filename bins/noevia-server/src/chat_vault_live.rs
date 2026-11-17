//! The live [`Host`] of the Diary mirror pass (chat_vault_pass.rs): the account's own workspace
//! files, the front's account store for the `enabled` gate, and the Diary sidecar's files client
//! (server-diary `file_call`) as the chat's own user. Used only with `NOEVIA_CHAT_MIRROR_NATIVE_PASS=1`
//! (chat_mirror.rs); without it the pass stays Node's, over the loopback bridge.
//!
//! The workspace reads are small local files and run inline, as Node's own did.
use crate::chat_vault_pass::{Fault, Host, Lists, Op, Read, Stat};
use crate::App;
use chat_mirror_sched::BoxFut;
use js_json::{wtf16, JValue};
use reqwest::Method;
use server_projects::{chat_brain, store, transcript, vault_source};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The mirror preference's sibling in the account's workspace directory.
pub const INDEX_FILE: &str = "chat-vault-mirror-index.json";
/// The switch: `1` runs the pass in this process instead of asking Node.
pub const SWITCH: &str = "NOEVIA_CHAT_MIRROR_NATIVE_PASS";

pub struct Live {
    app: Arc<App>,
    data_dir: PathBuf,
}

impl Live {
    /// `None` without a data directory or the Diary client.
    pub fn new(app: Arc<App>) -> Option<Arc<Live>> {
        let data_dir = app.config.data_dir.clone()?;
        app.diary.as_ref()?;
        Some(Arc::new(Live { app, data_dir }))
    }

    fn dir(&self, user: &str) -> Result<PathBuf, String> {
        store::user_dir(&self.data_dir, user).map_err(|e| format!("{e:?}"))
    }

    /// One files-client call: `(status, message)` as the connector answers them.
    fn call(
        &self,
        user: &str,
        method: Method,
        endpoint: &str,
        body: Option<JValue>,
    ) -> BoxFut<Result<JValue, Fault>> {
        let app = Arc::clone(&self.app);
        let (data_dir, user, endpoint) = (
            self.data_dir.clone(),
            user.to_string(),
            endpoint.to_string(),
        );
        let text = body.and_then(|b| wtf16::stringify(&b));
        Box::pin(async move {
            let Some(diary) = app.diary.clone() else {
                return Err(Fault::new(Some(503), "Diary unavailable"));
            };
            let layer = Arc::clone(&app.identity);
            let store = tokio::task::spawn_blocking(move || layer.store_blocking())
                .await
                .map_err(|_| Fault::new(None, "store task stopped"))?
                .map_err(|e| Fault::new(None, format!("{e:?}")))?;
            diary
                .file_call(&store, &data_dir, &user, method, &endpoint, text)
                .await
                .map_err(|f| Fault::new(Some(f.status), f.message))
        })
    }
}

fn s(v: &str) -> JValue {
    JValue::Str(v.to_string())
}

fn version(v: &Option<String>) -> JValue {
    v.clone().map_or(JValue::Null, JValue::Str)
}

impl Host for Live {
    fn enabled(&self, user: &str) -> bool {
        self.app
            .accounts
            .background_account(&self.app)
            .is_some_and(|account| server_account::vault_mirror::enabled(&account, user))
    }

    fn lists(&self, user: &str) -> Result<Lists, String> {
        let (free_chats, projects) = vault_source::lists(&self.dir(user)?)?;
        Ok(Lists {
            free_chats,
            projects,
        })
    }

    fn deleted(&self, user: &str) -> Option<HashSet<String>> {
        vault_source::tombstones(&self.dir(user).ok()?)
    }

    fn read_history(&self, user: &str, chat: &str) -> Result<JValue, String> {
        transcript::read(&self.data_dir, user, chat)
            .map(|current| current.history)
            .map_err(|e| format!("{e:?}"))
    }

    fn read_brain(&self, user: &str, chat: &str) -> Option<JValue> {
        chat_brain::read_brain(&self.dir(user).ok()?, chat).map(|r| r.brain.to_json())
    }

    fn index_read(&self, user: &str) -> JValue {
        let empty = JValue::Obj(Vec::new());
        let Ok(dir) = self.dir(user) else {
            return empty;
        };
        std::fs::read_to_string(dir.join(INDEX_FILE))
            .ok()
            .and_then(|text| js_json::parse(&text).ok())
            .unwrap_or(empty)
    }

    fn index_write(&self, user: &str, state: &JValue) -> Result<(), String> {
        let dir = self.dir(user)?;
        let text = wtf16::stringify(state).ok_or("index is not JSON")?;
        write_private(&dir, INDEX_FILE, &text).map_err(|e| e.to_string())
    }

    fn log(&self, line: &str) {
        eprintln!("{line}");
    }

    fn read(&self, user: &str, path: &str) -> BoxFut<Result<Read, Fault>> {
        let call = self.call(
            user,
            Method::POST,
            "/file",
            Some(JValue::obj([("path", s(path))])),
        );
        Box::pin(async move {
            let reply = call.await?;
            Ok(Read {
                content: reply.get("content").as_str().map(str::to_string),
                version: reply.get("version").as_str().map(str::to_string),
            })
        })
    }

    fn write(
        &self,
        user: &str,
        path: &str,
        content: &str,
        current: Option<&str>,
    ) -> BoxFut<Result<Option<String>, Fault>> {
        let body = JValue::obj([
            ("path", s(path)),
            ("content", s(content)),
            ("version", current.map_or(JValue::Null, s)),
        ]);
        let call = self.call(user, Method::PUT, "/file", Some(body));
        Box::pin(async move {
            let reply = call.await?;
            Ok(reply.get("version").as_str().map(str::to_string))
        })
    }

    fn mkdir(&self, user: &str, path: &str) -> BoxFut<Result<(), Fault>> {
        let call = self.call(
            user,
            Method::POST,
            "/directory",
            Some(JValue::obj([("path", s(path))])),
        );
        Box::pin(async move { call.await.map(|_| ()) })
    }

    fn ops(&self, user: &str, op: Op) -> BoxFut<Result<Option<Stat>, Fault>> {
        let (body, stat) = match op {
            Op::Move {
                path,
                destination,
                version: v,
            } => (
                JValue::obj([
                    ("op", s("move")),
                    ("path", JValue::Str(path)),
                    ("destination", JValue::Str(destination)),
                    ("overwrite", JValue::Bool(false)),
                    ("version", version(&v)),
                ]),
                false,
            ),
            Op::Delete { path, version: v } => (
                JValue::obj([
                    ("op", s("delete")),
                    ("path", JValue::Str(path)),
                    ("version", version(&v)),
                ]),
                false,
            ),
            Op::Preserve { path, version: v } => (
                JValue::obj([
                    ("op", s("preserve")),
                    ("path", JValue::Str(path)),
                    ("version", version(&v)),
                ]),
                false,
            ),
            Op::Stat { path } => (
                JValue::obj([("op", s("stat")), ("path", JValue::Str(path))]),
                true,
            ),
        };
        let call = self.call(user, Method::POST, "/workspace-ops", Some(body));
        Box::pin(async move {
            let reply = call.await?;
            if !stat || reply.is_nullish() {
                return Ok(None);
            }
            Ok(Some(Stat {
                is_dir: reply.get("isDir").truthy(),
                version: reply.get("version").as_str().map(str::to_string),
            }))
        })
    }
}

/// `writeJsonFile`: a temporary file in the directory, mode 0600, renamed into place.
fn write_private(dir: &Path, name: &str, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(text.as_bytes())?;
    drop(file);
    std::fs::rename(&tmp, dir.join(name))
}
