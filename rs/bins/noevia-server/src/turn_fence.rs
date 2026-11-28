//! The turn fence and the grant handles, ported from core (port-15, step 2 of the registry move):
//! core server/turn-fence.cjs (the newest turn per account and chat, the held-approval revokes)
//! and the single-use grant handles and execute-bridge admission of server/rust-chat-native.cjs
//! (`createToolBridge`: `grants`, `grantHandle`, the execute handler's `unfenced` test and held
//! fence). Behaviour, not lines: tests/turn_fence_oracle.rs replays core's own answers
//! (tests/fixtures/node-turn-fence.v1.json, recorded by tests/turn-fence-oracle.cjs at the core
//! named in tests/fixtures/turn-fence-oracle.core-ref) against this module.
//!
//! Step B: turn_fence_routes.rs answers `/v1/turn-fence/{start,check,revoke}` from this module
//! when `NOEVIA_RUST_TURN_FENCE=1`; nothing calls those routes yet (core still owns every fence
//! and grant handle, and the front still asks core: chat_prepare_native.rs `turn_fence`,
//! chat_native.rs's execute bridge). The wiring order and failure modes are in the port-15 handoff.
//!
//! Core's rules, kept here:
//! - Every turn takes a fresh 32-hex token as it starts; only a chat's newest token is open, so a
//!   newer turn (a resend, retry or regenerate) ends an older turn's late approvals.
//!   [`TurnFences::start_turn`] answers the same token again only to the same front turn id while
//!   that token is still the newest.
//! - Past [`CAP`] chats the oldest entry is let go (its token is then never the newest: fail
//!   closed).
//! - A held approval (one card's "Allow once" answered after its client left) is in force for
//!   [`HELD_TTL_MS`] after its answer, not if answered more than [`SKEW_MS`] ahead of this clock,
//!   and not once a revoke of its chat (or of the whole account) at or after its answer is known.
//!   Past [`CAP`] live revokes the oldest is dropped only by raising the floor to its time: every
//!   held approval answered at or before the floor lapses (an over-wide revoke, never a lost one).
//! - A fence is open while its token is the newest, the call is not cancelled, the chat is not
//!   deleted, its held approval (if any) is in force and its inner grant fence (if any) is open.
//! - A grant handle is single use: taken out by the first execute call naming it, whatever
//!   happens next; one unknown, expired or not that call's (account, chat, scope, exchange) runs
//!   nothing. Room: [`GRANT_HANDLES_PER_USER`] live handles per account, [`GRANT_HANDLES_MAX`] in all.
//! - Memory only: a restart clears everything, as in core (the web supervisor runs the front and
//!   Node under one start id, and grant bindings name it).
//!
//! Times are milliseconds on the caller's wall clock, passed in (core's `Date.now()`), so the
//! oracle's scripted clock replays exactly.
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::hash::Hash;

/// turn-fence.cjs `CAP`: chats with a newest token, and live revokes.
pub const CAP: usize = 10_000;
/// turn-fence.cjs `HELD_TTL_MS`.
pub const HELD_TTL_MS: i64 = 5 * 60 * 1000;
/// turn-fence.cjs `SKEW_MS`: how far ahead of this clock an answer's time may be.
pub const SKEW_MS: i64 = 60 * 1000;
/// rust-chat-native.cjs `GRANT_HANDLE_TTL_MS`.
pub const GRANT_HANDLE_TTL_MS: i64 = 5 * 60 * 1000;
/// rust-chat-native.cjs `GRANT_HANDLES_PER_USER`.
pub const GRANT_HANDLES_PER_USER: usize = 64;
/// rust-chat-native.cjs `GRANT_HANDLES_MAX`.
pub const GRANT_HANDLES_MAX: usize = 1024;
/// rust-chat-native.cjs `CHAT_ID_CAP` (UTF-16 units, as core counts).
pub const CHAT_ID_CAP: usize = 400;
/// rust-chat-native.cjs `USER_CAP`.
pub const USER_CAP: usize = 200;
/// rust-chat-native.cjs `SCOPE_CAP`.
pub const SCOPE_CAP: usize = 200;
/// `Number.MAX_SAFE_INTEGER`.
pub const MAX_SAFE_INTEGER: i64 = (1 << 53) - 1;

/// turn-fence.cjs `TOKEN` / `TURN`, rust-chat-native.cjs `GRANT_HANDLE`: 32 lowercase hex.
pub fn is_token(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// chat-lists.cjs `safeChatId`.
pub fn safe_chat_id(raw: &str) -> String {
    crate::approval_registry::safe_id(raw)
}

/// rust-chat-native.cjs `text(v, cap)` followed by a truthiness test: a non-empty string of at
/// most `cap` UTF-16 units.
pub fn text_field(v: &Value, cap: usize) -> Option<&str> {
    let s = v.as_str()?;
    (!s.is_empty() && s.encode_utf16().count() <= cap).then_some(s)
}

/// A JSON number that is `Number.isSafeInteger` and positive (core's test for a time in ms).
pub fn positive_safe_ms(v: &Value) -> Option<i64> {
    let n = if let Some(i) = v.as_i64() {
        i
    } else if let Some(u) = v.as_u64() {
        i64::try_from(u).ok()?
    } else {
        let f = v.as_f64()?;
        if f.fract() != 0.0 || f.abs() > MAX_SAFE_INTEGER as f64 {
            return None;
        }
        f as i64
    };
    (n > 0 && n <= MAX_SAFE_INTEGER).then_some(n)
}

fn fresh_token() -> String {
    use rand_core::RngCore;
    let mut bytes = [0u8; 16];
    rand_core::OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A map in insertion order (a JS `Map`): re-inserting a key moves it last; the oldest is first.
struct Ordered<K, V> {
    map: HashMap<K, (u64, V)>,
    order: BTreeMap<u64, K>,
    next: u64,
}

impl<K: Eq + Hash + Clone, V> Ordered<K, V> {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            order: BTreeMap::new(),
            next: 0,
        }
    }
    fn len(&self) -> usize {
        self.map.len()
    }
    fn get(&self, k: &K) -> Option<&V> {
        self.map.get(k).map(|(_, v)| v)
    }
    fn contains(&self, k: &K) -> bool {
        self.map.contains_key(k)
    }
    fn remove(&mut self, k: &K) -> Option<V> {
        let (seq, v) = self.map.remove(k)?;
        self.order.remove(&seq);
        Some(v)
    }
    /// `m.delete(k); m.set(k, v)`.
    fn set_last(&mut self, k: K, v: V) {
        self.remove(&k);
        let seq = self.next;
        self.next += 1;
        self.order.insert(seq, k.clone());
        self.map.insert(k, (seq, v));
    }
    fn pop_oldest(&mut self) -> Option<(K, V)> {
        let (_, k) = self.order.pop_first()?;
        let (_, v) = self.map.remove(&k)?;
        Some((k, v))
    }
    fn retain(&mut self, mut keep: impl FnMut(&K, &V) -> bool) {
        let gone: Vec<K> = self
            .map
            .iter()
            .filter(|(k, (_, v))| !keep(k, v))
            .map(|(k, _)| k.clone())
            .collect();
        for k in gone {
            self.remove(&k);
        }
    }
}

type ChatKey = (String, String);
/// A revoke's scope: one chat, or (`None`) every chat of the account.
type RevokeKey = (String, Option<String>);

/// What a fence check needs to know of the call besides its token.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FenceCall {
    /// The chat is deleted (core: `deleted()` answered anything but `false`, or threw).
    pub deleted: bool,
    /// The call's signal is aborted (the abort bridge, or the caller gone).
    pub aborted: bool,
    /// A held approval: `Some(answered_at)` (`None` inside: no valid time, so never in force).
    pub held: Option<Option<i64>>,
    /// The redeemed grant's fence inside this one, and whether it is open.
    pub inner_open: Option<bool>,
}

/// turn-fence.cjs: the newest turn per (account, chat) and the held-approval revokes.
pub struct TurnFences {
    newest: Ordered<ChatKey, String>,
    turn_of: HashMap<ChatKey, String>,
    revoked_at: Ordered<RevokeKey, i64>,
    floor: i64,
}

impl Default for TurnFences {
    fn default() -> Self {
        Self::new()
    }
}

impl TurnFences {
    pub fn new() -> Self {
        Self {
            newest: Ordered::new(),
            turn_of: HashMap::new(),
            revoked_at: Ordered::new(),
            floor: 0,
        }
    }

    /// `start(userId, chatId)`: the token of a turn starting now in this chat (`None` without an
    /// account or a chat).
    pub fn start(&mut self, user: &str, chat: &str) -> Option<String> {
        if user.is_empty() || chat.is_empty() {
            return None;
        }
        let key = (user.to_owned(), chat.to_owned());
        let token = fresh_token();
        self.newest.set_last(key.clone(), token.clone());
        self.turn_of.remove(&key);
        while self.newest.len() > CAP {
            if let Some((old, _)) = self.newest.pop_oldest() {
                self.turn_of.remove(&old);
            }
        }
        Some(token)
    }

    /// `startTurn(userId, chatId, turn)`: `start` for a turn the front prepared itself; the same
    /// token again for the same `turn` (32 hex) while it is still the chat's newest.
    pub fn start_turn(&mut self, user: &str, chat: &str, turn: &str) -> Option<String> {
        if user.is_empty() || chat.is_empty() || !is_token(turn) {
            return None;
        }
        let key = (user.to_owned(), chat.to_owned());
        if self.turn_of.get(&key).map(String::as_str) == Some(turn) {
            if let Some(t) = self.newest.get(&key) {
                return Some(t.clone());
            }
        }
        let token = self.start(user, chat)?;
        self.turn_of.insert(key, turn.to_owned());
        Some(token)
    }

    /// `known(userId, chatId)`: a turn began in this chat since this process started.
    pub fn known(&self, user: &str, chat: &str) -> bool {
        !user.is_empty()
            && !chat.is_empty()
            && self.newest.contains(&(user.to_owned(), chat.to_owned()))
    }

    /// `revoke(userId, chatId, at)`: the chat's grants (`chat` `None`: all the account's) were
    /// revoked at `at`; a missing or invalid `at` (not a positive safe integer) is `wall`, the
    /// clock now. A `Some("")` chat or an empty account records nothing.
    pub fn revoke(&mut self, user: &str, chat: Option<&str>, at: Option<i64>, wall: i64) {
        if user.is_empty() || chat.is_some_and(str::is_empty) {
            return;
        }
        let at = match at {
            Some(t) if t > 0 && t <= MAX_SAFE_INTEGER => t,
            _ => wall,
        };
        let key = (user.to_owned(), chat.map(str::to_owned));
        let prior = self.revoked_at.get(&key).copied().unwrap_or(0);
        self.revoked_at.set_last(key, at.max(prior));
        if self.revoked_at.len() <= CAP {
            return;
        }
        // Only a revoke no approval it covers can outlive is dropped as such.
        self.revoked_at
            .retain(|_, t| i128::from(*t) + i128::from(HELD_TTL_MS + SKEW_MS) >= i128::from(at));
        while self.revoked_at.len() > CAP {
            if let Some((_, t)) = self.revoked_at.pop_oldest() {
                self.floor = self.floor.max(t);
            }
        }
    }

    /// Raises the revoke floor: every held approval answered at or before `at` lapses (the records a restarted
    /// front no longer has are covered by its start time). Never lowers it.
    pub fn raise_floor(&mut self, at: i64) {
        self.floor = self.floor.max(at);
    }

    /// `heldInForce(userId, chatId, approvedAt, now)`.
    pub fn held_in_force(
        &self,
        user: &str,
        chat: &str,
        approved_at: Option<i64>,
        now: i64,
    ) -> bool {
        let Some(a) = approved_at.filter(|a| *a > 0 && *a <= MAX_SAFE_INTEGER) else {
            return false;
        };
        let (a, n) = (i128::from(a), i128::from(now));
        if a > n + i128::from(SKEW_MS) || n - a > i128::from(HELD_TTL_MS) {
            return false;
        }
        if a <= i128::from(self.floor) {
            return false;
        }
        let covers = |key: RevokeKey| {
            self.revoked_at
                .get(&key)
                .is_some_and(|t| i128::from(*t) >= a)
        };
        !covers((user.to_owned(), Some(chat.to_owned()))) && !covers((user.to_owned(), None))
    }

    /// The chat's newest token, if any.
    pub fn newest(&self, user: &str, chat: &str) -> Option<&str> {
        self.newest
            .get(&(user.to_owned(), chat.to_owned()))
            .map(String::as_str)
    }

    /// `latest(userId, chatId, token)`: `token` is still the newest turn's in this chat.
    pub fn latest(&self, user: &str, chat: &str, token: &str) -> bool {
        !user.is_empty()
            && !chat.is_empty()
            && is_token(token)
            && self
                .newest
                .get(&(user.to_owned(), chat.to_owned()))
                .is_some_and(|t| t == token)
    }

    /// `fence(userId, chatId, token, {deleted, inner, signal, held, now}).open()`.
    pub fn fence_open(
        &self,
        user: &str,
        chat: &str,
        token: &str,
        call: FenceCall,
        now: i64,
    ) -> bool {
        let lapsed = || {
            call.held
                .is_some_and(|at| !self.held_in_force(user, chat, at, now))
        };
        self.latest(user, chat, token)
            && !call.aborted
            && !lapsed()
            && !call.deleted
            && call.inner_open.unwrap_or(true)
    }

    /// Every chat's turn ends (port-15 step B: the Node process holding them restarted), so no
    /// token minted before is ever the newest again. The revokes and their floor stay: a held
    /// approval revoked before stays revoked (stricter than core, whose restart forgets them).
    pub fn forget_turns(&mut self) {
        self.newest = Ordered::new();
        self.turn_of.clear();
    }

    /// `size()`: chats with a newest token.
    pub fn size(&self) -> usize {
        self.newest.len()
    }

    /// `revocations()`: live revokes.
    pub fn revocations(&self) -> usize {
        self.revoked_at.len()
    }
}

/// One grant handle (rust-chat-native.cjs `grants` entry), holding the registry's frozen grant `G`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantHandle<G> {
    pub user: String,
    pub chat: String,
    pub scope: String,
    pub exchange_key: String,
    pub grant: G,
    pub expires: i64,
}

/// rust-chat-native.cjs's grant bridge handles: single use, bounded, expiring.
pub struct GrantHandles<G> {
    handles: HashMap<String, GrantHandle<G>>,
}

impl<G> Default for GrantHandles<G> {
    fn default() -> Self {
        Self::new()
    }
}

impl<G> GrantHandles<G> {
    pub fn new() -> Self {
        Self {
            handles: HashMap::new(),
        }
    }

    /// `grantRoom(user)`: whether one more handle fits for `user`, after the expired ones are gone.
    /// A live handle is never evicted.
    pub fn room(&mut self, user: &str, now: i64) -> bool {
        self.handles.retain(|_, e| e.expires > now);
        if self.handles.len() >= GRANT_HANDLES_MAX {
            return false;
        }
        self.handles.values().filter(|e| e.user == user).count() < GRANT_HANDLES_PER_USER
    }

    /// The handle for a grant the registry answered (`grantHandle` after `chatWideApproved`), or
    /// `None` without room (the card asks).
    pub fn issue(
        &mut self,
        user: &str,
        chat: &str,
        scope: &str,
        exchange_key: &str,
        grant: G,
        now: i64,
    ) -> Option<String> {
        if !self.room(user, now) {
            return None;
        }
        let handle = fresh_token();
        self.handles.insert(
            handle.clone(),
            GrantHandle {
                user: user.to_owned(),
                chat: chat.to_owned(),
                scope: scope.to_owned(),
                exchange_key: exchange_key.to_owned(),
                grant,
                expires: now.saturating_add(GRANT_HANDLE_TTL_MS),
            },
        );
        Some(handle)
    }

    /// Takes `handle` out (always: single use) and answers its grant only if it is live and this
    /// call's (account, chat, scope, exchange).
    pub fn take(
        &mut self,
        handle: &str,
        user: &str,
        chat: &str,
        scope: &str,
        exchange_key: &str,
        now: i64,
    ) -> Option<G> {
        let e = self.handles.remove(handle)?;
        (e.expires > now
            && e.user == user
            && e.chat == chat
            && e.scope == scope
            && e.exchange_key == exchange_key)
            .then_some(e.grant)
    }

    /// Whether `handle` is in the table (live or expired and not yet swept).
    pub fn holds(&self, handle: &str) -> bool {
        self.handles.contains_key(handle)
    }

    /// Drops `handle` without answering its grant.
    pub fn discard(&mut self, handle: &str) {
        self.handles.remove(handle);
    }

    pub fn len(&self) -> usize {
        self.handles.len()
    }

    pub fn is_empty(&self) -> bool {
        self.handles.is_empty()
    }
}

/// An execute call's `turnFence`, validated: the safe chat id, the token, the held answer time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecuteFence {
    pub chat: String,
    pub token: String,
    pub approved_at: Option<i64>,
}

/// The execute bridge's 400 for a malformed `held` or `turnFence`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidFence;

/// An execute call's `held` and `turnFence` as the execute bridge reads them: `Err` is its 400.
/// Both absent (`None`) or JSON `null` are "not sent".
pub fn parse_execute_fence(
    held: Option<&Value>,
    turn_fence: Option<&Value>,
) -> Result<(bool, Option<ExecuteFence>), InvalidFence> {
    let held = match held {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(InvalidFence),
    };
    let fence = match turn_fence {
        None | Some(Value::Null) => None,
        Some(t @ Value::Object(_)) => {
            let chat = text_field(&t["chat"], CHAT_ID_CAP).ok_or(InvalidFence)?;
            let token = t["token"]
                .as_str()
                .filter(|s| is_token(s))
                .ok_or(InvalidFence)?;
            let approved_at = match t.get("approvedAt") {
                None | Some(Value::Null) => None,
                Some(v) => Some(positive_safe_ms(v).ok_or(InvalidFence)?),
            };
            Some(ExecuteFence {
                chat: safe_chat_id(chat),
                token: token.to_owned(),
                approved_at,
            })
        }
        Some(_) => return Err(InvalidFence),
    };
    Ok((held, fence))
}

/// The grant an execute call names (its handle, chat and scope; core also binds the binding).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantAsk {
    pub handle: String,
    pub chat: String,
    pub scope: String,
}

/// What the execute bridge knows of a call before it runs anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecuteFacts {
    pub user: String,
    /// The call's raw `chatKey` (an empty one is none).
    pub chat_key: Option<String>,
    /// chat.cjs's write test answered anything but `false` (no test: a write, fail closed).
    pub write: bool,
    /// A once-only tool (specialist-page-save.cjs `neverStanding`): never under a grant.
    pub never_standing: bool,
    /// `held: true`.
    pub held: bool,
    pub fence: Option<ExecuteFence>,
    pub grant: Option<GrantAsk>,
    pub exchange_key: Option<String>,
    /// The redeem bridge exists (core: `redeemChatGrant` is a function).
    pub redeem_available: bool,
}

/// The execute bridge's answer before the tool runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admission<G> {
    /// `{redeem: 'refused'}`.
    Refused,
    /// `{redeem: 'unavailable'}`.
    Unavailable,
    /// `{redeem: 'aborted'}`.
    Aborted,
    /// Goes on: the grant to redeem (if any). The call's write then runs only while
    /// [`TurnFences::fence_open`] (with the call's fence) and the grant's fence stay open.
    Proceed { grant: Option<G> },
}

/// The execute handler's checks in core's order: the grant handle is taken out first (single
/// use, whatever happens next), then a write that would run unfenced is aborted, then a call
/// carrying a turn fence runs only inside it. `deleted` is whether the fence's chat is deleted.
pub fn admit_execute<G>(
    fences: &TurnFences,
    grants: &mut GrantHandles<G>,
    call: &ExecuteFacts,
    deleted: bool,
    now: i64,
) -> Admission<G> {
    let key_chat = call
        .chat_key
        .as_deref()
        .map(safe_chat_id)
        .filter(|c| !c.is_empty());
    let unfenced = (call.held && call.fence.as_ref().is_none_or(|f| f.approved_at.is_none()))
        || key_chat.as_deref().is_some_and(|k| {
            fences.known(&call.user, k)
                && call.write
                && call.fence.as_ref().is_none_or(|f| f.chat != k)
        });
    let mut grant = None;
    if let Some(ask) = &call.grant {
        let exchange = call.exchange_key.as_deref().unwrap_or("");
        let Some(g) = grants.take(
            &ask.handle,
            &call.user,
            &ask.chat,
            &ask.scope,
            exchange,
            now,
        ) else {
            return Admission::Refused;
        };
        if call.never_standing {
            return Admission::Refused;
        }
        if !call.redeem_available {
            return Admission::Unavailable;
        }
        grant = Some(g);
    }
    if unfenced {
        return Admission::Aborted;
    }
    if let Some(f) = &call.fence {
        let held = call.held.then_some(f.approved_at);
        let check = FenceCall {
            deleted,
            aborted: false,
            held,
            inner_open: None,
        };
        if !fences.fence_open(&call.user, &f.chat, &f.token, check, now) {
            return Admission::Aborted;
        }
    }
    Admission::Proceed { grant }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests {
    use super::*;
    use serde_json::json;

    const T: i64 = 1_800_000_000_000;

    #[test]
    fn tokens_are_fresh_32_hex() {
        let mut f = TurnFences::new();
        let mut seen = std::collections::HashSet::new();
        for i in 0..200 {
            let t = f.start("qa-user", &format!("qa-chat-{}", i % 7)).unwrap();
            assert!(is_token(&t), "{t}");
            assert!(seen.insert(t));
        }
    }

    #[test]
    fn token_shape_is_strict() {
        assert!(is_token(&"0".repeat(32)));
        for bad in [
            "",
            "A".repeat(32).as_str(),
            &"a".repeat(31),
            &"a".repeat(33),
            &format!("{}\n", "a".repeat(31)),
        ] {
            assert!(!is_token(bad), "{bad:?}");
        }
    }

    #[test]
    fn newer_turn_wins_and_same_turn_is_idempotent() {
        let mut f = TurnFences::new();
        let turn = "a".repeat(32);
        let a = f.start_turn("u", "c", &turn).unwrap();
        assert_eq!(f.start_turn("u", "c", &turn).as_deref(), Some(a.as_str()));
        let core = f.start("u", "c").unwrap();
        assert!(!f.latest("u", "c", &a));
        assert!(f.latest("u", "c", &core));
        let again = f.start_turn("u", "c", &turn).unwrap();
        assert_ne!(again, a);
        assert!(!f.latest("u", "c", &core));
        assert!(!f.latest("u2", "c", &again));
    }

    #[test]
    fn caps_never_exceeded_and_oldest_goes() {
        let mut f = TurnFences::new();
        for i in 0..CAP + 5 {
            f.start("u", &format!("c{i}"));
            assert!(f.size() <= CAP);
        }
        assert!(!f.known("u", "c4"));
        assert!(f.known("u", "c5"));
        for i in 0..CAP + 5 {
            f.revoke("u", Some(&format!("c{i}")), Some(T + i as i64), T);
            assert!(f.revocations() <= CAP);
        }
        // The floor is the newest dropped revoke's time: an answer at it lapses, one after it does not.
        assert!(!f.held_in_force("x", "y", Some(T + 4), T + 10));
        assert!(f.held_in_force("x", "y", Some(T + 5), T + 10));
    }

    #[test]
    fn user_wide_revoke_covers_every_chat_of_that_account_only() {
        let mut f = TurnFences::new();
        f.revoke("u", None, Some(T + 10), T);
        assert!(!f.held_in_force("u", "any", Some(T + 10), T + 11));
        assert!(f.held_in_force("u", "any", Some(T + 11), T + 12));
        assert!(f.held_in_force("u2", "any", Some(T + 5), T + 12));
        // A later revoke never moves a chat's revoke time back.
        f.revoke("u", Some("c"), Some(T + 100), T);
        f.revoke("u", Some("c"), Some(T + 50), T);
        assert!(!f.held_in_force("u", "c", Some(T + 60), T + 200));
    }

    #[test]
    fn fence_is_closed_by_each_condition() {
        let mut f = TurnFences::new();
        let t = f.start("u", "c").unwrap();
        let open = FenceCall::default();
        assert!(f.fence_open("u", "c", &t, open, T));
        for call in [
            FenceCall {
                deleted: true,
                ..open
            },
            FenceCall {
                aborted: true,
                ..open
            },
            FenceCall {
                held: Some(None),
                ..open
            },
            FenceCall {
                held: Some(Some(T - HELD_TTL_MS - 1)),
                ..open
            },
            FenceCall {
                inner_open: Some(false),
                ..open
            },
        ] {
            assert!(!f.fence_open("u", "c", &t, call, T), "{call:?}");
        }
        f.start("u", "c");
        assert!(!f.fence_open("u", "c", &t, open, T));
    }

    #[test]
    fn grant_handles_are_single_use_and_bound() {
        let mut g = GrantHandles::new();
        let h = g.issue("u", "c", "s", "x", 7u8, T).unwrap();
        assert!(is_token(&h));
        assert_eq!(g.take(&h, "u", "c", "s", "x", T), Some(7));
        assert_eq!(g.take(&h, "u", "c", "s", "x", T), None);
        let h = g.issue("u", "c", "s", "x", 8u8, T).unwrap();
        assert_eq!(g.take(&h, "u", "c", "s", "y", T), None, "another exchange");
        assert_eq!(
            g.take(&h, "u", "c", "s", "x", T),
            None,
            "consumed by the refusal"
        );
        let h = g.issue("u", "c", "s", "x", 9u8, T).unwrap();
        assert_eq!(
            g.take(&h, "u", "c", "s", "x", T + GRANT_HANDLE_TTL_MS),
            None,
            "expired"
        );
        assert!(g.is_empty());
    }

    #[test]
    fn parse_refuses_malformed_fences() {
        let tok = "a".repeat(32);
        assert_eq!(parse_execute_fence(None, None), Ok((false, None)));
        assert!(parse_execute_fence(Some(&json!("yes")), None).is_err());
        for bad in [
            json!({"chat": "c"}),
            json!({"token": tok}),
            json!({"chat": "", "token": tok}),
            json!({"chat": "c", "token": "QA"}),
            json!({"chat": "c", "token": tok, "approvedAt": 0}),
            json!({"chat": "c", "token": tok, "approvedAt": 1.5}),
            json!({"chat": "c", "token": tok, "approvedAt": "5"}),
            json!({"chat": "c", "token": tok, "approvedAt": 9_007_199_254_740_992_i64}),
            json!("qa"),
            json!([]),
            json!(7),
        ] {
            assert!(parse_execute_fence(None, Some(&bad)).is_err(), "{bad}");
        }
        let (held, f) = parse_execute_fence(
            Some(&json!(true)),
            Some(&json!({"chat": "qa/chat.9", "token": tok, "approvedAt": 5.0})),
        )
        .unwrap();
        assert!(held);
        assert_eq!(
            f,
            Some(ExecuteFence {
                chat: "qachat9".into(),
                token: tok,
                approved_at: Some(5)
            })
        );
    }

    #[test]
    fn no_write_in_a_fenced_chat_without_its_fence() {
        let mut f = TurnFences::new();
        let mut g: GrantHandles<()> = GrantHandles::new();
        let t = f.start("u", "c").unwrap();
        let base = ExecuteFacts {
            user: "u".into(),
            chat_key: Some("c".into()),
            write: true,
            never_standing: false,
            held: false,
            fence: None,
            grant: None,
            exchange_key: Some("x".into()),
            redeem_available: true,
        };
        assert_eq!(
            admit_execute(&f, &mut g, &base, false, T),
            Admission::Aborted
        );
        let fenced = ExecuteFacts {
            fence: Some(ExecuteFence {
                chat: "c".into(),
                token: t.clone(),
                approved_at: None,
            }),
            ..base.clone()
        };
        assert_eq!(
            admit_execute(&f, &mut g, &fenced, false, T),
            Admission::Proceed { grant: None }
        );
        assert_eq!(
            admit_execute(&f, &mut g, &fenced, true, T),
            Admission::Aborted,
            "deleted"
        );
        let held_no_time = ExecuteFacts {
            held: true,
            ..fenced.clone()
        };
        assert_eq!(
            admit_execute(&f, &mut g, &held_no_time, false, T),
            Admission::Aborted
        );
        f.start("u", "c");
        assert_eq!(
            admit_execute(&f, &mut g, &fenced, false, T),
            Admission::Aborted,
            "newer turn"
        );
    }
}
