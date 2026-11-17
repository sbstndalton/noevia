//! What the Diary mirror pass (noevia-server chat_vault_pass.rs) reads of an account's workspace:
//! core's `lists` (`FREE_CHATS` and the non-internal `PROJECTS` as `workspace.cjs` loads them) and
//! `deleted` (`chat-lists.cjs` `readTombstones`) for `createChatVaultMirror`.
use crate::{chats, free_chats, source_reply, store};
use js_json::JValue;
use std::collections::HashSet;
use std::path::Path;

/// `(freeChats, projects)` of the account in `dir`; an `Err` is Node's throw while loading.
pub fn lists(dir: &Path) -> Result<(Vec<JValue>, Vec<JValue>), String> {
    let projects = free_chats::workspace_projects(dir)
        .map_err(|_| "could not load the projects".to_string())?;
    let stored = store::read_json(&dir.join(chats::FREE_CHATS_FILE))
        .map_err(|_| "could not read the free chats".to_string())?;
    let projects = projects
        .into_iter()
        .filter(|p| !source_reply::internal_project(p))
        .collect();
    Ok((free_chats::as_list(stored), projects))
}

/// The account's tombstoned chat ids (`deleted-chats.json`); `None` when they cannot be read.
pub fn tombstones(dir: &Path) -> Option<HashSet<String>> {
    chats::read_tombstones(dir).ok()
}
