//! Runs the messages that wait in Code's queues (code goes on, step B1; `NOEVIA_CODE_QUEUE=1` beside
//! `NOEVIA_CODE_CONTINUES=1`). The queues are code-harness's (`service/queue.rs`); this is who asks
//! them what is due, whenever a task ends or a queue changes, and every [`LOOK`] for what only time
//! ends (a tune, another task, the Diary lock).
//!
//! A queued message is the word of the person who was signed in when it was written, and of nobody
//! else: only a browser session can queue one. It runs without that session, so it passes the gate of a
//! pressed Send when it runs ([`gate`]), whatever held when it was written: the account is there, not
//! disabled and still an administrator, Code is on, the project is theirs, and no Diary lock holds the
//! account. Their settings and the network it named are read then too. No yes is carried over.

use crate::code_routes::{gate, Gate};
use crate::egress::{CredentialScope, EgressContext};
use crate::hermes_diary_bridge::LineageHeader;
use crate::App;
use code_harness::service::{Declined, Due, Ran, Service};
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

/// What a look found.
enum Next {
    /// A message whose turn it is.
    Message(Due),
    /// A task that goes on without what its person declined.
    Task(Declined),
}

/// Starts what is due in every account's queues.
async fn look(app: &Arc<App>, data_dir: &Path) {
    let service = crate::code_routes::service(app);
    let (found, root) = (Arc::clone(&service), data_dir.join("users"));
    let due = tokio::task::spawn_blocking(move || {
        let mut due: Vec<(String, String, Next)> = Vec::new();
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
            let declined = found.declined(path).into_iter().map(Next::Task);
            let messages = found.queue_next(path).into_iter().map(Next::Message);
            for one in declined.chain(messages) {
                due.push((user.clone(), path.to_owned(), one));
            }
        }
        due
    })
    .await
    .unwrap_or_default();
    for (user, dir, one) in due {
        let ran = run(app, &service, data_dir, &user, &dir, &one).await;
        // A task that could not go on yet is found again at the next look.
        let Next::Message(one) = one else {
            continue;
        };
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
    next: &Next,
) -> Ran {
    const AWAY: &str = "Code tasks are unavailable right now.";
    let role = {
        let (app, user) = (Arc::clone(app), user.to_owned());
        tokio::task::spawn_blocking(move || crate::text_write_op::account_role(&app, &user)).await
    };
    let admin = match role {
        // An account that is gone or disabled has none.
        Ok(Ok(role)) => role == Some(server_auth::Role::Admin),
        Ok(Err(())) | Err(_) => return no(503, AWAY),
    };
    // The scope of the browser session it was written in (Security's decision, Dec 25): the lock on the
    // whole account holds it, one key's lock does not, for it uses no key.
    let context = EgressContext::for_source_with_scope(
        Arc::clone(&app.egress_source),
        Some(user.to_owned()),
        CredentialScope::BrowserSession,
        LineageHeader::Absent,
    );
    crate::egress::scope_context(context, async {
        let project_id = match next {
            Next::Message(due) => &due.project_id,
            Next::Task(one) => &one.project_id,
        };
        // The gate of a pressed Send, at this moment.
        let record = match gate(app, data_dir, user, admin, project_id).await {
            Ok(record) => record,
            Err(Gate::Locked) => return Ran::Locked,
            Err(Gate::Refused(e)) => return Ran::Refused(e),
        };
        let due = match next {
            Next::Message(due) => due,
            Next::Task(one) => {
                let (service, dir, user) = (Arc::clone(service), dir.to_owned(), user.to_owned());
                let went =
                    crate::code_routes::resume(app, service, dir, user, record, one.clone()).await;
                return went.map_or_else(Ran::Refused, |()| Ran::Started);
            }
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
