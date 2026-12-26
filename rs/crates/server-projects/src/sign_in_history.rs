//! What of a chat may go along with its next message to one of the account's sign-ins: the earlier questions and answers
//! that have a receipt ([`crate::sign_in_receipts`]), nothing else.
//!
//! - Everything is read from the server's own files, in one step under the lock every transcript write and delete holds:
//!   the chat's lists, its stored messages, its receipts, and the caller's word on whether it is a Diary chat (asked with
//!   the messages that were just read). A caller can only name the chat.
//! - A chat in no list of the account, a deleted one, or one whose newest question is not the message being sent has no
//!   history: [`State::Alone`]. One that used the Diary or stands in its project: [`State::Diary`]. One that could not be
//!   looked at as a whole: [`State::Unchecked`]. With the last two the message must not go either.
//! - One receipt per pair ([`Receipts::take`]); a pair without one stays here, whatever the page says about it.
//! - With `others` a pair goes as well when the server gave it a receipt as another model's and it is a plain answer ([`plain`]) in a
//!   chat for which it is on record from its first message whether the Diary was used ([`SURE_SINCE_MS`]). Those count as [`OTHER`].
//!   After a tool that is not on a short list ([`LOOKUPS`]) none of them goes: a later answer can repeat what the tool read.
//! - The newest pairs that fit into [`MAX_BYTES`] go; none is cut and none is skipped to make room for an older one.

use crate::history::{history_file, safe_chat_id};
pub use crate::sign_in_receipts::OTHER;
use crate::sign_in_receipts::Receipts;
use crate::store::{self, StoreError};
use crate::transcript::{archive_any, existing_dir, lock_user, tombstoned};
use js_json::JValue;
use sha2::{Digest, Sha256};
use std::path::Path;

/// The most text of earlier messages that goes along, bytes.
pub const MAX_BYTES: usize = 48 * 1024;

/// Since when every way a chat can read the Diary is kept apart from its messages, epoch milliseconds: 2026-12-26 12:00 UTC.
/// The Diary's own tools mark their chat since a few days earlier, file tools that touch its folder only since the evening
/// before (diary-place.cjs, `diary_place.rs`). For an older chat nobody can be sure, so what other models said in it stays.
pub const SURE_SINCE_MS: f64 = 1_798_286_400_000.0;

/// Tools that read nothing of the person's: the public web, the clock. After any other one, known or not, what other models say
/// later in the chat stays here. A new tool is not on the list until somebody puts it there.
pub const LOOKUPS: [&str; 6] = [
    "get_current_time",
    "tavily_search",
    "tavily_extract",
    "tavily_research",
    "tavily_crawl",
    "tavily_map",
];

/// One earlier question with its answer, and the program that gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pair {
    pub question: String,
    pub answer: String,
    pub cli: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Earlier messages may go along (there may be none).
    Ok,
    /// Only the new message goes: this is not a chat of the account the server knows, or it is not at this message.
    Alone,
    /// A chat that used the Diary or stands in its project: nothing goes.
    Diary,
    /// It could not be looked at as a whole (a file that cannot be read, or others writing in the account's chats for longer
    /// than a reader waits), so nobody knows: nothing goes, and it is not called a Diary chat.
    Unchecked,
}

/// What goes along, and in numbers what does not. A pair is a question with its answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Earlier {
    pub state: State,
    /// Oldest first.
    pub pairs: Vec<Pair>,
    /// The questions before the new message.
    pub total: usize,
    /// Pairs that did not fit.
    pub too_old: usize,
    /// `None`: answers of other models were not asked for. `Some(true)`: they stay, the chat began before [`SURE_SINCE_MS`].
    pub old: Option<bool>,
}

impl Earlier {
    fn none(state: State) -> Earlier {
        Earlier {
            state,
            pairs: Vec::new(),
            total: 0,
            too_old: 0,
            old: None,
        }
    }

    /// How many of the answers that go along another model gave.
    pub fn others(&self) -> usize {
        self.pairs.iter().filter(|p| p.cli == OTHER).count()
    }

    /// A fingerprint of exactly these pairs in this chat, when an answer of another model is among them. The page gives back
    /// the one it showed; only then may they go.
    pub fn seal(&self, user: &str, chat: &str) -> Option<String> {
        if self.others() == 0 {
            return None;
        }
        let mut h = Sha256::new();
        h.update(b"noevia-sign-in-earlier/1");
        let mut add = |part: &str| {
            h.update((part.len() as u64).to_be_bytes());
            h.update(part.as_bytes());
        };
        add(user);
        add(chat);
        for p in &self.pairs {
            add(&p.cli);
            add(&p.question);
            add(&p.answer);
        }
        Some(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
    }

    /// Questions that stay here because nothing proves where their answer came from.
    pub fn unproven(&self) -> usize {
        self.total
            .saturating_sub(self.pairs.len())
            .saturating_sub(self.too_old)
    }
}

fn asked(m: &JValue) -> bool {
    m.get("role").as_str() == Some("user")
}

/// Whether the message, or one in an earlier version of it, is from before [`SURE_SINCE_MS`] or does not say when it was sent.
fn unsure(m: &JValue) -> bool {
    let any = |list: &JValue, test: &dyn Fn(&JValue) -> bool| matches!(list, JValue::Arr(items) if items.iter().any(test));
    asked(m)
        && (!m.get("at").as_num().is_some_and(|at| at >= SURE_SINCE_MS)
            // A version kept from an edit: its own time counts too, the edited message carries a new one.
            || any(m.get("branches"), &|b| {
                !b.get("at").as_num().is_some_and(|at| at >= SURE_SINCE_MS)
                    || any(b.get("tail"), &unsure)
            }))
}

/// Whether a tool that is not one of [`LOOKUPS`] was called for the message, for another version of it, or after one.
fn tooled(m: &JValue) -> bool {
    let any = |list: &JValue, test: &dyn Fn(&JValue) -> bool| match list {
        JValue::Arr(items) => items.iter().any(test),
        list => list.truthy(),
    };
    any(m.get("toolCalls"), &|t| {
        !t.get("name").as_str().is_some_and(|n| LOOKUPS.contains(&n))
    }) || any(m.get("variants"), &tooled)
        || any(m.get("branches"), &|b| any(b.get("tail"), &tooled))
}

/// Whether a message holds nothing but `known` fields; an empty one is as good as none.
fn only(m: &JValue, known: &[&str]) -> bool {
    let empty = |v: &JValue| match v {
        JValue::Arr(items) => items.is_empty(),
        v => !v.truthy(),
    };
    matches!(m, JValue::Obj(fields) if fields.iter().all(|(k, v)| known.contains(&k.as_str()) || empty(v)))
}

/// Whether this is a finished answer in plain text to a plain question. A list of what may be there, not of what may not: a
/// tool, a source, a file, a card, a task, a stop, a failure and whatever comes later keep the pair here. So do an answer of
/// a sign-in without a receipt (it was changed) and one that was kept on this server when others could go to a cloud model.
/// The page writes these fields, so this only narrows what the server's receipt and the look at the Diary leave.
fn plain(q: &JValue, a: &JValue) -> bool {
    let route = a.get("routeTarget").get("route").as_str();
    let by = a.get("answeredBy").get("kind").as_str();
    only(
        q,
        &[
            "role", "content", "at", "mid", "skill", "answers", "answer", "branches", "branch",
        ],
    ) && only(
        a,
        &[
            "role",
            "content",
            "at",
            "model",
            "reasoning",
            "reasoningMs",
            "stats",
            "warning",
            "routingDecision",
            "routeFallbacks",
            "routeTarget",
            "overflow",
            "answeredBy",
        ],
    ) && (!a.get("routeTarget").truthy() || route == Some("cloud"))
        && (!a.get("answeredBy").truthy() || matches!(by, Some("local" | "cloud")))
        && a.get("content")
            .as_str()
            .is_some_and(|t| !t.trim().is_empty())
}

/// The ids of the projects that list the chat, and whether any list does.
fn homes(dir: &Path, chat: &str) -> Result<(bool, Vec<String>), StoreError> {
    let holds = |list: &JValue| matches!(list, JValue::Arr(items) if items.iter().any(|c| c.get("id").as_str() == Some(chat)));
    let free = store::read_json(&dir.join("free-chats.json"))?.is_some_and(|l| holds(&l));
    let projects: Vec<String> = store::read(dir)?
        .iter()
        .filter(|p| holds(p.get("chats")))
        // A project without a readable id is none the caller can clear.
        .map(|p| p.get("id").as_str().unwrap_or_default().to_owned())
        .collect();
    Ok((free || !projects.is_empty(), projects))
}

/// What may go along with the chat's next message. `now` is the message being sent; `None` asks before one is written.
/// `diary_project` says whether a project id is the Diary's, `diary_chat` whether the chat with these stored messages ever
/// used it (its mark and archive included); it must not take the account's transcript lock. `others`: answers of other
/// models may go, too.
pub fn read(
    data_dir: &Path,
    user: &str,
    chat: &str,
    now: Option<&str>,
    diary_project: &dyn Fn(&str) -> bool,
    diary_chat: &dyn Fn(&JValue) -> Option<bool>,
    others: bool,
) -> Earlier {
    if chat.is_empty() || safe_chat_id(chat) != chat {
        return Earlier::none(State::Alone);
    }
    locked(data_dir, user, chat, now, diary_project, diary_chat, others)
        .unwrap_or_else(|_| Earlier::none(State::Unchecked))
}

fn locked(
    data_dir: &Path,
    user: &str,
    chat: &str,
    now: Option<&str>,
    diary_project: &dyn Fn(&str) -> bool,
    diary_chat: &dyn Fn(&JValue) -> Option<bool>,
    others: bool,
) -> Result<Earlier, StoreError> {
    let dir = store::user_dir(data_dir, user)?;
    existing_dir(&dir)?;
    let _held = lock_user(&dir)?;
    let file = history_file(&dir, chat);
    let stored = match store::read_json(&file)? {
        Some(v) => v.get("history").clone(),
        // `None` is also a file that is no JSON.
        None if file.try_exists().map_err(StoreError::Io)? => return Err(StoreError::Corrupt),
        None => JValue::Undefined,
    };
    // Asked with what was just read, so no message goes along that this answer did not cover.
    match diary_chat(&stored) {
        Some(false) => {}
        Some(true) => return Ok(Earlier::none(State::Diary)),
        None => return Ok(Earlier::none(State::Unchecked)),
    }
    let (listed, projects) = homes(&dir, chat)?;
    if projects.iter().any(|p| diary_project(p)) {
        return Ok(Earlier::none(State::Diary));
    }
    if projects.iter().any(String::is_empty) {
        return Ok(Earlier::none(State::Unchecked));
    }
    if !listed || tombstoned(&dir, chat)? {
        return Ok(Earlier::none(State::Alone));
    }
    let JValue::Arr(messages) = &stored else {
        return Ok(Earlier::none(State::Alone));
    };
    let before = match now {
        None => messages.as_slice(),
        Some(text) => match messages.iter().rposition(asked) {
            Some(at) if messages.get(at).and_then(|m| m.get("content").as_str()) == Some(text) => {
                messages.get(..at).unwrap_or_default()
            }
            _ => return Ok(Earlier::none(State::Alone)),
        },
    };
    let old = if others {
        let Ok(archived) = archive_any(data_dir, user, chat, unsure) else {
            return Ok(Earlier::none(State::Unchecked));
        };
        Some(archived || messages.iter().any(unsure))
    } else {
        None
    };
    // From the first such tool on, nothing another model said goes; one in the archive was before everything here.
    let clean = if old != Some(false) {
        0
    } else {
        match archive_any(data_dir, user, chat, tooled) {
            Ok(false) => before.iter().position(tooled).unwrap_or(before.len()),
            Ok(true) => 0,
            Err(_) => return Ok(Earlier::none(State::Unchecked)),
        }
    };
    let mut receipts = Receipts::of(data_dir, user, chat);
    let total = before.iter().filter(|m| asked(m)).count();
    let mut going: Vec<Pair> = Vec::new();
    for (at, two) in before.windows(2).enumerate() {
        let [q, a] = two else { continue };
        if !asked(q) || a.get("role").as_str() != Some("assistant") {
            continue;
        }
        let (Some(question), Some(answer)) = (q.get("content").as_str(), a.get("content").as_str())
        else {
            continue;
        };
        let cli = receipts
            .take_from(question, answer)
            .or_else(|| {
                (at.saturating_add(1) < clean && plain(q, a) && receipts.take_other(question, answer))
                    .then(|| OTHER.to_owned())
            });
        if let Some(cli) = cli {
            going.push(Pair {
                question: question.to_owned(),
                answer: answer.to_owned(),
                cli,
            });
        }
    }
    let mut room = MAX_BYTES;
    let fit = going
        .iter()
        .rev()
        .take_while(|p| {
            let size = p.question.len().saturating_add(p.answer.len());
            let fits = size <= room;
            room = room.saturating_sub(size);
            fits
        })
        .count();
    let too_old = going.len().saturating_sub(fit);
    Ok(Earlier {
        state: State::Ok,
        pairs: going.split_off(too_old),
        total,
        too_old,
        old,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::sign_in_receipts::{file_for, issue, Issued};

    const ANNA: &str = "11111111-2222-4333-8444-555555555555";

    struct Chat {
        root: tempfile::TempDir,
        messages: Vec<(String, String)>,
    }

    impl Chat {
        /// An account with one listed chat, `c1`, among its free chats (or in `project`).
        fn new(project: Option<&str>) -> Chat {
            let root = tempfile::tempdir().unwrap();
            let dir = store::user_dir(root.path(), ANNA).unwrap();
            std::fs::create_dir_all(&dir).unwrap();
            let list = r#"[{"id":"c1","title":"t"}]"#;
            match project {
                None => std::fs::write(dir.join("free-chats.json"), list).unwrap(),
                Some(id) => std::fs::write(
                    dir.join("projects.json"),
                    format!(r#"{{"projects":[{{"id":"{id}","name":"p","chats":{list}}}]}}"#),
                )
                .unwrap(),
            }
            Chat {
                root,
                messages: Vec::new(),
            }
        }

        fn dir(&self) -> std::path::PathBuf {
            store::user_dir(self.root.path(), ANNA).unwrap()
        }

        fn store(&self) {
            let items = self.messages.iter().map(|(role, text)| {
                JValue::obj([
                    ("role", JValue::from(role.as_str())),
                    ("content", JValue::from(text.as_str())),
                ])
            });
            let v = JValue::obj([("history", JValue::Arr(items.collect()))]);
            std::fs::write(
                history_file(&self.dir(), "c1"),
                js_json::wtf16::stringify(&v).unwrap(),
            )
            .unwrap();
        }

        fn say(&mut self, role: &str, text: &str) {
            self.messages.push((role.into(), text.into()));
            self.store();
        }

        /// A turn on a sign-in, as the server sees it: the question stored, the receipt written, the answer stored.
        fn turn(&mut self, cli: &str, q: &str, a: &str) {
            self.say("user", q);
            assert_eq!(
                issue(self.root.path(), ANNA, "c1", cli, q, a).unwrap(),
                Issued::Kept
            );
            self.say("assistant", a);
        }

        fn read(&self, now: Option<&str>) -> Earlier {
            read(
                self.root.path(),
                ANNA,
                "c1",
                now,
                &|p| p == "diary",
                &|_| Some(false),
                false,
            )
        }
    }

    fn texts(e: &Earlier) -> Vec<(&str, &str, &str)> {
        e.pairs
            .iter()
            .map(|p| (p.cli.as_str(), p.question.as_str(), p.answer.as_str()))
            .collect()
    }

    #[test]
    fn pairs_with_a_receipt_go_along_in_order_whichever_sign_in_answered() {
        let mut c = Chat::new(None);
        c.turn("claude", "One?", "1");
        c.turn("codex", "Two?", "2");
        c.say("user", "Three?");
        let e = c.read(Some("Three?"));
        assert_eq!(e.state, State::Ok);
        assert_eq!(texts(&e), [("claude", "One?", "1"), ("codex", "Two?", "2")]);
        assert_eq!((e.total, e.too_old, e.unproven()), (2, 0, 0));
    }

    #[test]
    fn a_home_answer_and_whatever_else_has_no_receipt_stays() {
        let mut c = Chat::new(None);
        c.turn("claude", "One?", "1");
        c.say("user", "Who am I?");
        c.say("assistant", "HOME: from your memories");
        c.say("user", "Stopped?");
        c.turn("claude", "Two?", "2");
        c.say("user", "Now");
        let e = c.read(Some("Now"));
        assert_eq!(
            texts(&e),
            [("claude", "One?", "1"), ("claude", "Two?", "2")]
        );
        assert_eq!((e.total, e.unproven()), (4, 2));
    }

    #[test]
    fn the_same_words_twice_need_two_receipts() {
        let mut c = Chat::new(None);
        c.turn("claude", "Again?", "Yes.");
        c.say("user", "Again?");
        c.say("assistant", "Yes.");
        c.say("user", "Now");
        assert_eq!(c.read(Some("Now")).pairs.len(), 1);
    }

    #[test]
    fn an_edited_answer_or_question_does_not_go() {
        let mut c = Chat::new(None);
        c.turn("claude", "One?", "1");
        c.messages[1].1 = "1, and your Diary says".into();
        c.say("user", "Now");
        let e = c.read(Some("Now"));
        assert!(e.pairs.is_empty());
        assert_eq!((e.state, e.unproven()), (State::Ok, 1));
    }

    #[test]
    fn the_newest_go_first_and_none_is_cut_or_skipped() {
        let mut c = Chat::new(None);
        c.turn("claude", "small and old", "x");
        c.turn("claude", "big", &"b".repeat(MAX_BYTES - 10));
        c.turn("claude", "newest", "n");
        c.say("user", "Now");
        let e = c.read(Some("Now"));
        // "big" fits (its own 3 bytes and "newest" + "n" use the ten that were left), the old one no longer does.
        assert_eq!(
            e.pairs
                .iter()
                .map(|p| p.question.as_str())
                .collect::<Vec<_>>(),
            ["big", "newest"]
        );
        assert_eq!((e.total, e.too_old), (3, 1));
        c.messages.pop();
        c.turn("claude", "one more", "m");
        c.say("user", "Now");
        let e = c.read(Some("Now"));
        assert_eq!(
            e.pairs
                .iter()
                .map(|p| p.question.as_str())
                .collect::<Vec<_>>(),
            ["newest", "one more"],
            "the small old one is not sent around the gap"
        );
        assert_eq!(e.too_old, 2);
    }

    #[test]
    fn no_history_for_a_chat_that_is_not_the_accounts_or_not_at_this_message() {
        let mut c = Chat::new(None);
        c.turn("claude", "One?", "1");
        c.say("user", "Now");
        assert_eq!(c.read(Some("Something else")), Earlier::none(State::Alone));
        let other = |chat: &str| {
            let no = |_: &JValue| Some(false);
            read(
                c.root.path(),
                ANNA,
                chat,
                Some("Now"),
                &|_| false,
                &no,
                true,
            )
        };
        assert_eq!(other("c2"), Earlier::none(State::Alone));
        assert_eq!(other(""), Earlier::none(State::Alone));
        assert_eq!(other("../c1"), Earlier::none(State::Alone));
        std::fs::write(c.dir().join("free-chats.json"), "[]").unwrap();
        assert_eq!(c.read(Some("Now")), Earlier::none(State::Alone));
    }

    #[test]
    fn a_deleted_chat_has_none() {
        let mut c = Chat::new(None);
        c.turn("claude", "One?", "1");
        c.say("user", "Now");
        std::fs::write(c.dir().join("deleted-chats.json"), r#"["c1"]"#).unwrap();
        assert_eq!(c.read(Some("Now")), Earlier::none(State::Alone));
    }

    #[test]
    fn a_diary_project_a_diary_chat_and_an_unreadable_one_send_nothing_and_only_the_first_two_are_called_diary(
    ) {
        let mut c = Chat::new(Some("diary"));
        c.turn("claude", "One?", "1");
        c.say("user", "Now");
        assert_eq!(c.read(Some("Now")), Earlier::none(State::Diary));

        let mut c = Chat::new(Some("work"));
        c.turn("claude", "One?", "1");
        c.say("user", "Now");
        assert_eq!(
            c.read(Some("Now")).pairs.len(),
            1,
            "another project is fine"
        );
        // The question is asked with the messages that would go.
        let seen = std::cell::RefCell::new(String::new());
        let diary = |h: &JValue| {
            *seen.borrow_mut() = js_json::wtf16::stringify(h).unwrap();
            Some(true)
        };
        let e = read(
            c.root.path(),
            ANNA,
            "c1",
            Some("Now"),
            &|_| false,
            &diary,
            true,
        );
        assert_eq!(e, Earlier::none(State::Diary));
        assert!(seen.borrow().contains("One?"));

        std::fs::write(history_file(&c.dir(), "c1"), "{\"history\":[").unwrap();
        assert_eq!(c.read(Some("Now")), Earlier::none(State::Unchecked));
        c.store();
        std::fs::write(c.dir().join("projects.json"), "[{").unwrap();
        assert_eq!(c.read(Some("Now")).state, State::Unchecked);
        // The mark or the archive could not be read.
        std::fs::remove_file(c.dir().join("projects.json")).unwrap();
        let e = read(
            c.root.path(),
            ANNA,
            "c1",
            Some("Now"),
            &|_| false,
            &|_| None,
            true,
        );
        assert_eq!(e, Earlier::none(State::Unchecked));
    }

    #[test]
    fn a_chat_somebody_else_is_writing_is_unchecked_not_a_diary_chat() {
        let mut c = Chat::new(None);
        c.turn("claude", "One?", "1");
        c.say("user", "Now");
        let held = lock_user(&c.dir()).unwrap();
        assert_eq!(c.read(Some("Now")), Earlier::none(State::Unchecked));
        drop(held);
        assert_eq!(c.read(Some("Now")).pairs.len(), 1);
    }

    #[test]
    fn unreadable_receipts_are_none() {
        let mut c = Chat::new(None);
        c.turn("claude", "One?", "1");
        c.say("user", "Now");
        std::fs::write(file_for(&c.dir(), "c1"), "[{").unwrap();
        let e = c.read(Some("Now"));
        assert_eq!((e.state, e.pairs.len(), e.unproven()), (State::Ok, 0, 1));
    }

    #[test]
    fn before_a_message_is_written_the_whole_chat_counts() {
        let mut c = Chat::new(None);
        c.turn("claude", "One?", "1");
        let e = c.read(None);
        assert_eq!((e.pairs.len(), e.total), (1, 1));
    }

    /// Gives every question and answer among these entries the server's receipt as another model's, and no other.
    fn vouch(c: &Chat, entries: &[&str]) {
        let _ = std::fs::remove_file(file_for(&c.dir(), "c1"));
        for two in entries.windows(2) {
            let [q, a] = [two[0], two[1]].map(|m| js_json::parse(m).unwrap());
            if !asked(&q) || asked(&a) {
                continue;
            }
            let text = format!(r#"{{"history":[{}]}}"#, two[0]);
            std::fs::write(history_file(&c.dir(), "c1"), text).unwrap();
            let [q, a] = [&q, &a].map(|m| m.get("content").as_str().unwrap().to_owned());
            let given = issue(c.root.path(), ANNA, "c1", OTHER, &q, a.trim()).unwrap();
            assert_eq!(given, Issued::Kept);
        }
    }

    /// The chat with these stored entries (JSON), all vouched for, read with answers of other models asked for.
    fn with_others(c: &Chat, entries: &[&str]) -> Earlier {
        vouch(c, entries);
        as_stored(c, entries)
    }

    fn as_stored(c: &Chat, entries: &[&str]) -> Earlier {
        let text = format!(r#"{{"history":[{}]}}"#, entries.join(","));
        std::fs::write(history_file(&c.dir(), "c1"), text).unwrap();
        let no = |_: &JValue| Some(false);
        read(
            c.root.path(),
            ANNA,
            "c1",
            None,
            &|p| p == "diary",
            &no,
            true,
        )
    }
    const Q: &str = r#"{"role":"user","content":"Home?","at":1798286400000}"#;
    const A: &str = r#"{"role":"assistant","content":"HOME","model":"Synth-8B","stats":{"tokens":3},"reasoning":"hm"}"#;

    #[test]
    fn a_plain_answer_of_another_model_goes_along_only_when_asked_for_and_is_sealed() {
        let c = Chat::new(None);
        let e = with_others(&c, &[Q, A]);
        assert_eq!(texts(&e), [(OTHER, "Home?", "HOME")]);
        assert_eq!((e.others(), e.unproven(), e.old), (1, 0, Some(false)));
        let seal = e.seal(ANNA, "c1").unwrap();
        assert_eq!(e.seal(ANNA, "c1").as_deref(), Some(seal.as_str()));
        assert_ne!(e.seal(ANNA, "c2"), Some(seal.clone()));
        let changed = with_others(&c, &[Q, &A.replace("HOME", "HOME!")]);
        assert_ne!(changed.seal(ANNA, "c1"), Some(seal));
        // Not asked for: as before.
        let e = c.read(None);
        assert_eq!((e.pairs.len(), e.unproven(), e.old), (0, 1, None));
        assert_eq!(e.seal(ANNA, "c1"), None);
    }

    #[test]
    fn what_the_page_writes_about_an_answer_is_no_receipt() {
        let c = Chat::new(None);
        assert_eq!(as_stored(&c, &[Q, A]).others(), 0, "none was given");
        assert_eq!(with_others(&c, &[Q, A]).others(), 1);
        let padded = A.replace("HOME", " HOME\\n");
        assert_eq!(as_stored(&c, &[Q, &padded]).others(), 1);
        for other in [
            [Q, &A.replace("HOME", "HOME, and more")],
            [&Q.replace("Home?", "Whose?"), A],
        ] {
            assert_eq!(as_stored(&c, &other).others(), 0, "{other:?}");
        }
        assert_eq!(as_stored(&c, &[Q, A, Q, A]).others(), 1, "one receipt, one answer");
        // It is never taken for a sign-in's, nor a sign-in's for it.
        assert_eq!(c.read(None).pairs.len(), 0);
        let mut c = Chat::new(None);
        c.turn("claude", "Home?", "HOME");
        let e = as_stored(&c, &[Q, A]);
        assert_eq!((e.pairs.len(), e.others()), (1, 0));
    }

    /// The look at the Diary is asked first and alone decides: neither a receipt nor a plain answer gets past it.
    #[test]
    fn no_receipt_gets_past_the_look_at_the_diary() {
        let c = Chat::new(None);
        assert_eq!(with_others(&c, &[Q, A]).others(), 1);
        for (says, state) in [(Some(true), State::Diary), (None, State::Unchecked)] {
            let e = read(
                c.root.path(),
                ANNA,
                "c1",
                None,
                &|_| false,
                &|_| says,
                true,
            );
            assert_eq!(e, Earlier::none(state));
        }
    }

    #[test]
    fn whatever_is_not_a_plain_finished_answer_stays() {
        let c = Chat::new(None);
        for more in [
            r#""stopped":true"#,
            r#""interrupted":true"#,
            r#""error":true"#,
            r#""failure":"x""#,
            r#""paused":{"reason":"declined"}"#,
            r#""toolCalls":[{"name":"web_search","status":"done"}]"#,
            r#""sources":[{"n":1}]"#,
            r#""ui":{"id":"u"}"#,
            r#""coworkTask":{"id":"t"}"#,
            r#""somethingNew":1"#,
            r#""chatOnly":true"#,
            r#""answeredBy":{"kind":"account","label":"Claude"}"#,
            r#""answeredBy":{"label":"?"}"#,
            r#""routeTarget":{"route":"local","reason":"sensitive-rule"}"#,
        ] {
            let e = with_others(&c, &[Q, &A.replace(r#""reasoning":"hm""#, more)]);
            assert_eq!((e.pairs.len(), e.unproven()), (0, 1), "{more}");
        }
        for (more, goes) in [
            (r#""files":["a.pdf"]"#, 0),
            (r#""uiAnswer":{"uiId":"u"}"#, 0),
            (r#""files":[]"#, 1),
        ] {
            let q = Q.replace(r#""at""#, &format!(r#"{more},"at""#));
            assert_eq!(with_others(&c, &[&q, A]).pairs.len(), goes, "{more}");
        }
        let e = with_others(&c, &[Q, r#"{"role":"assistant","content":"  "}"#]);
        assert_eq!(e.pairs.len(), 0);
        let cloud = A.replace(
            r#""reasoning":"hm""#,
            r#""toolCalls":[],"routeTarget":{"route":"cloud","reason":"x"}"#,
        );
        assert_eq!(with_others(&c, &[Q, &cloud]).others(), 1);
    }

    #[test]
    fn after_a_tool_that_could_read_the_persons_files_no_other_model_is_quoted() {
        let c = Chat::new(None);
        let with = |name: &str| {
            A.replace(
                r#""reasoning":"hm""#,
                &format!(r#""toolCalls":[{{"name":"{name}","status":"done"}}]"#),
            )
        };
        for name in LOOKUPS {
            assert_eq!(with_others(&c, &[Q, A, Q, &with(name), Q, A]).others(), 2);
        }
        for name in ["storage_read_file", "nc_notes_get_note", "added_last_week"] {
            let e = with_others(&c, &[Q, A, Q, &with(name), Q, A]);
            assert_eq!((e.others(), e.unproven()), (1, 2), "{name}");
        }
        let call = r#"{"role":"assistant","content":"v","toolCalls":[{"name":"x"}]}"#;
        let variant = A.replace(r#""reasoning":"hm""#, &format!(r#""variants":[{call}]"#));
        let nameless = A.replace(r#""reasoning":"hm""#, r#""toolCalls":[{}]"#);
        let version = Q.replace(
            r#""at""#,
            &format!(r#""branches":[{{"content":"v","at":1798286400000,"tail":[{call}]}}],"at""#),
        );
        for first in [[Q, variant.as_str()], [Q, &nameless], [&version, A]] {
            let e = with_others(&c, &[first[0], first[1], Q, A]);
            assert_eq!(e.others(), 0, "{first:?}");
        }
        std::fs::write(
            c.dir().join("history-c1.archive.jsonl"),
            format!("{Q}\n{call}\n"),
        )
        .unwrap();
        let e = with_others(&c, &[Q, A]);
        assert_eq!((e.others(), e.old), (0, Some(false)));
    }

    /// Exactly the clock and the tools of the public web's box. One more is a decision, not an addition: it has to be made here, too.
    #[test]
    fn the_lookups_are_the_clock_and_the_public_web_and_nothing_else() {
        let web = ["search", "extract", "research", "crawl", "map"].map(|t| format!("tavily_{t}"));
        let pinned: Vec<&str> = std::iter::once("get_current_time")
            .chain(web.iter().map(String::as_str))
            .collect();
        assert_eq!(LOOKUPS.as_slice(), pinned.as_slice());
        const BOXES: &str = include_str!("../../../../core/server/mcp-toolbox-manifest.cjs");
        for name in LOOKUPS.iter().filter(|n| **n != "get_current_time") {
            let at = BOXES.find(&format!("'{name}'")).unwrap();
            let server = BOXES[..at].rfind("server: '").unwrap();
            assert!(BOXES[server..].starts_with("server: 'tavily'"), "{name}");
        }
    }

    /// The chats as the page itself saves them (web/tests/client/v2-sign-in-others-contract.test.cjs writes and checks the file):
    /// a hand-made message once lacked a field every real one has.
    #[test]
    fn the_messages_the_page_really_saves_are_read_the_same_way() {
        const SAVED: &str = include_str!("../../../../core/contracts/sign-in-others.v1.json");
        let cases = js_json::parse(SAVED).unwrap();
        let JValue::Arr(cases) = cases.get("cases") else {
            panic!("no cases");
        };
        assert!(cases.len() >= 6);
        let c = Chat::new(None);
        for case in cases {
            let JValue::Arr(items) = case.get("history") else {
                panic!("no history");
            };
            let items: Vec<String> = items
                .iter()
                .map(|m| js_json::wtf16::stringify(m).unwrap())
                .collect();
            let e = with_others(&c, &items.iter().map(String::as_str).collect::<Vec<_>>());
            let name = case.get("name").as_str().unwrap();
            assert_eq!(e.old, Some(false), "{name}");
            assert_eq!(
                Some(e.others() as f64),
                case.get("goes").as_num(),
                "{name}: {items:?}"
            );
        }
    }

    #[test]
    fn in_a_chat_from_before_the_mark_only_proven_pairs_go() {
        let c = Chat::new(None);
        let early = Q.replace("1798286400000", "1798286399999");
        let undated = r#"{"role":"user","content":"Home?"}"#;
        let version = Q.replace(
            r#""at""#,
            r#""branches":[{"content":"v","at":1798286400000,"tail":[{"role":"user","content":"old"}]}],"at""#,
        );
        // An old chat whose first message was edited: the message is new, the version kept from it says when it began.
        let edited = Q.replace(
            r#""at""#,
            r#""branches":[{"content":"v","at":1798001000000,"tail":[]},{"content":"Home?","at":1798286400000,"tail":[]}],"at""#,
        );
        let undated_version =
            Q.replace(r#""at""#, r#""branches":[{"content":"v","tail":[]}],"at""#);
        for old in [
            early.as_str(),
            undated,
            version.as_str(),
            edited.as_str(),
            undated_version.as_str(),
        ] {
            let e = with_others(&c, &[old, A, Q, A]);
            assert_eq!((e.pairs.len(), e.old), (0, Some(true)), "{old}");
            assert_eq!(e.unproven(), 2);
        }
        // One old message in the archive is enough, and an archive that cannot be read says nothing.
        let archive = c.dir().join("history-c1.archive.jsonl");
        std::fs::write(&archive, format!("{Q}\n{undated}\n")).unwrap();
        assert_eq!(with_others(&c, &[Q, A]).old, Some(true));
        std::fs::write(&archive, format!("{Q}\n")).unwrap();
        assert_eq!(with_others(&c, &[Q, A]).others(), 1);
        std::fs::write(&archive, "{\n").unwrap();
        assert_eq!(with_others(&c, &[Q, A]), Earlier::none(State::Unchecked));
    }
}
