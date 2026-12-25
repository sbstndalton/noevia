//! Runs the messages that wait in Code's queues (code goes on, step B1; `NOEVIA_CODE_QUEUE=1` beside
//! `NOEVIA_CODE_CONTINUES=1`). The queues are code-harness's (`service/queue.rs`); this is who asks
//! them what is due, whenever a task ends or a queue changes, and every [`LOOK`] for what only time
//! ends (a tune, another task, the Diary lock).
//!
//! A queued message is the word of the person who was signed in when it was written, and of nobody
//! else: only a browser session can queue one. It runs without that session, so everything it needs is
//! read again when it runs: the account is there, not disabled and still an administrator, Code is on,
//! the project is theirs, the Diary lock (a whole-account lock stops it as it would stop them at the
//! page), their settings, the network it named. No yes is carried over.

use crate::egress::{CredentialScope, EgressContext};
use crate::hermes_diary_bridge::LineageHeader;
use crate::task_routes::{self, Facts};
use crate::App;
use code_harness::service::{Due, Ran, Service};
use js_json::JValue;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// How often the queues are looked at when nothing calls.
const LOOK: Duration = Duration::from_secs(15);

/// Starts the runner, once per process, when the switch is on.
pub fn spawn(app: &Arc<App>) {
    if !app.config.code.queue {
        return;
    }
    let Some(data_dir) = app.config.data_dir.clone() else {
        return;
    };
    let service = crate::code_routes::service(app);
    let wake = Arc::new(tokio::sync::Notify::new());
    let ring = Arc::clone(&wake);
    service.on_change(Arc::new(move || ring.notify_one()));
    let weak = Arc::downgrade(app);
    drop(service);
    tokio::spawn(async move {
        loop {
            let Some(app) = weak.upgrade() else {
                return;
            };
            look(&app, &data_dir).await;
            drop(app);
            tokio::select! {
                () = wake.notified() => {}
                () = tokio::time::sleep(LOOK) => {}
            }
        }
    });
}

/// Starts what is due in every account's queues.
async fn look(app: &Arc<App>, data_dir: &Path) {
    let service = crate::code_routes::service(app);
    let (found, root) = (Arc::clone(&service), data_dir.join("users"));
    let due = tokio::task::spawn_blocking(move || {
        let mut due: Vec<(String, String, Due)> = Vec::new();
        for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
            let dir = entry.path();
            // Only accounts that have a queue; the others' tasks are not even opened.
            if !dir.join("code-queue").is_dir() {
                continue;
            }
            let (Some(user), Some(path)) = (entry.file_name().to_str().map(str::to_owned), dir.to_str())
            else {
                continue;
            };
            for one in found.queue_next(path) {
                due.push((user.clone(), path.to_owned(), one));
            }
        }
        due
    })
    .await
    .unwrap_or_default();
    for (user, dir, one) in due {
        let ran = run(app, &service, data_dir, &user, &dir, &one).await;
        let (service, dir) = (Arc::clone(&service), dir);
        let _ = tokio::task::spawn_blocking(move || service.queue_answer(&dir, &one, ran)).await;
    }
}

fn no(status: u16, message: &str) -> Ran {
    Ran::Refused(code_harness::executor::Fail::new(Some(status), message))
}

async fn run(
    app: &Arc<App>,
    service: &Arc<Service>,
    data_dir: &Path,
    user: &str,
    dir: &str,
    due: &Due,
) -> Ran {
    const AWAY: &str = "Code tasks are unavailable right now.";
    let role = {
        let (app, user) = (Arc::clone(app), user.to_owned());
        tokio::task::spawn_blocking(move || crate::text_write_op::account_role(&app, &user)).await
    };
    match role {
        Ok(Ok(Some(server_auth::Role::Admin))) => {}
        Ok(Ok(_)) => return no(403, "Only an administrator can start tasks."),
        Ok(Err(())) | Err(_) => return no(503, AWAY),
    }
    match task_routes::code_flag(app, user, true).await {
        Some(Facts::Front) => {}
        Some(Facts::Off) => return no(409, "Code mode is not enabled on this server."),
        _ => return no(503, AWAY),
    }
    let context = EgressContext::for_source_with_scope(
        Arc::clone(&app.egress_source),
        Some(user.to_owned()),
        CredentialScope::BrowserSession,
        LineageHeader::Absent,
    );
    crate::egress::scope_context(context, async {
        // Asked again at every look while it lasts, so without an audit line each time. The start's own
        // checks still stand behind it.
        let locked = app.hermes_diary_bridge.is_request_tainted_async(
            app.config.data_dir.clone(),
            user.to_owned(),
            CredentialScope::BrowserSession,
            LineageHeader::Absent,
        );
        if locked.await {
            return Ran::Locked;
        }
        let record = {
            let (data_dir, user, id) =
                (data_dir.to_owned(), user.to_owned(), due.project_id.clone());
            let switch = app.config.rust_projects;
            tokio::task::spawn_blocking(move || {
                task_routes::project_record(&data_dir, &user, switch, &id)
            })
            .await
        };
        let record: JValue = match record {
            Ok(Ok(Some(record))) if !task_routes::no_code_for(&due.project_id) => record,
            Ok(Ok(_)) => return no(409, "This project is no longer there."),
            Ok(Err(())) | Err(_) => return no(503, AWAY),
        };
        let started = crate::code_routes::start(
            app,
            Arc::clone(service),
            dir.to_owned(),
            user.to_owned(),
            due.project_id.clone(),
            record,
            due.body.clone(),
            true,
        )
        .await;
        match started {
            Some((Ok(_), _)) => Ran::Started,
            Some((Err(e), _)) => Ran::Refused(e),
            None => no(503, AWAY),
        }
    })
    .await
}
