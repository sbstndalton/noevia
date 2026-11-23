'use strict';
// noevia-rs#566: the newest chat turn this process began, per (account, chat). Every turn takes a token as it starts
// (chat.cjs, before it keeps the turn or hands it off), so a later turn in the chat (a resend, retry or regenerate,
// whatever its text) replaces it. A card the front answered after its client left runs only while its turn's token is
// still the newest: the front carries it to the execute bridge (rust-chat-native.cjs), where the fence is checked as
// the call arrives and again, synchronously, at the call's outbound write (tool-write-fence.cjs), after every await of
// the front's own checks. In memory, as the open cards are (a restart clears both). Past CAP chats the oldest entry is
// let go: its token is then never the newest, so its late approval runs nothing.
// A held approval (one card's "Allow once", answered after the client left) has no grant fence of its own, so it is
// fenced here directly as well: it lapses HELD_TTL_MS after the card was answered, a revoke of the chat's grants at or
// after the answer ends it, and so does the call's cancellation (its signal aborted: the abort bridge, or the front's
// call gone). Every revoke this process learns of is recorded here (revoke()): the native revoke bridge, core's own
// revokeChatGrant and the front's acknowledged revokes (rust-approval-registry.cjs, user-wide for a project deletion).
// A revoke is kept as long as any approval it covers could still be in force (HELD_TTL_MS, plus SKEW_MS between the
// callers' clocks), so a flood of other revokes never ages it out early. Past CAP live revokes the oldest is let go
// only by raising `floor` to its time: every held approval answered at or before the floor then lapses, whoever's it
// is (fail closed: an over-wide revoke, never a lost one).
const crypto = require('node:crypto');

const CAP = 10000;
const HELD_TTL_MS = 5 * 60 * 1000;
// How far ahead of this clock an answer's time may be (the front's clock, on the same host) before it is refused.
const SKEW_MS = 60 * 1000;
const revokedAt = new Map();
let floor = 0;
const TOKEN = /^[0-9a-f]{32}$/;
const newest = new Map();
// port-6g: the front's own id of the turn that took each chat's newest token (startTurn), so the same native turn asking
// twice gets its token back. Kept only beside its `newest` entry.
const turnOf = new Map();
const TURN = /^[0-9a-f]{32}$/;
const keyOf = (userId, chatId) => JSON.stringify([userId, chatId]);
const named = (v) => typeof v === 'string' && v.length > 0;

/** The token of a turn starting now in this chat (null without an account or a chat). */
function start(userId, chatId) {
  if (!named(userId) || !named(chatId)) return null;
  const key = keyOf(userId, chatId);
  const token = crypto.randomBytes(16).toString('hex');
  newest.delete(key);
  newest.set(key, token);
  turnOf.delete(key);
  while (newest.size > CAP) { const old = newest.keys().next().value; newest.delete(old); turnOf.delete(old); }
  return token;
}

/** start() for a turn the front prepared itself (rust-chat-native.cjs op `turn-fence`): the same token, minted the same
 *  way, as chat.cjs takes for its own turn. `turn` (32 hex) is the front's id of that turn: asked again for the same turn
 *  while its token is still the chat's newest, the same token is answered; any other turn (or core's own) starts anew.
 *  Null for anything malformed. */
function startTurn(userId, chatId, turn) {
  if (!named(userId) || !named(chatId) || typeof turn !== 'string' || !TURN.test(turn)) return null;
  const key = keyOf(userId, chatId);
  if (turnOf.get(key) === turn && newest.has(key)) return newest.get(key);
  const token = start(userId, chatId);
  if (token) turnOf.set(key, turn);
  return token;
}

/** Whether a turn has begun in this chat since this process started (its newest token is known here). */
function known(userId, chatId) {
  return named(userId) && named(chatId) && newest.has(keyOf(userId, chatId));
}

/** The chat's grants (`chatId` null: all the account's) were revoked now: every held approval they cover answered up to
 *  now lapses. */
function revoke(userId, chatId, at = Date.now()) {
  if (!named(userId) || (chatId !== null && !named(chatId))) return;
  if (!Number.isSafeInteger(at) || at <= 0) at = Date.now();
  const key = chatId === null ? keyOf(userId, null) : keyOf(userId, chatId);
  const prior = revokedAt.get(key) ?? 0;
  revokedAt.delete(key);
  revokedAt.set(key, Math.max(at, prior));
  if (revokedAt.size <= CAP) return;
  // Only a revoke no approval it covers can outlive is dropped as such (`at` is the caller's clock now).
  for (const [k, t] of revokedAt) if (t + HELD_TTL_MS + SKEW_MS < at) revokedAt.delete(k);
  while (revokedAt.size > CAP) {
    const [k, t] = revokedAt.entries().next().value;
    revokedAt.delete(k);
    floor = Math.max(floor, t);
  }
}

/** Whether a held approval answered at `approvedAt` (ms) is still in force at `now`: not expired, not revoked since. */
function heldInForce(userId, chatId, approvedAt, now = Date.now()) {
  if (!Number.isSafeInteger(approvedAt) || approvedAt <= 0) return false;
  if (approvedAt > now + SKEW_MS || now - approvedAt > HELD_TTL_MS) return false;
  if (approvedAt <= floor) return false;
  const covers = (key) => { const at = revokedAt.get(key); return typeof at === 'number' && at >= approvedAt; };
  return !covers(keyOf(userId, chatId)) && !covers(keyOf(userId, null));
}

/** Whether `token` is still the newest turn's in this chat. */
function latest(userId, chatId, token) {
  return named(userId) && named(chatId) && typeof token === 'string' && TOKEN.test(token)
    && newest.get(keyOf(userId, chatId)) === token;
}

/**
 * A write fence (tool-write-fence.cjs) open while the turn is the chat's newest, `deleted()` answers false and
 * `signal` (the call's) is not aborted. `held` {approvedAt}: a held approval, open only while heldInForce.
 * `inner`, a grant's redeemed fence, must be open as well, and is the one told the call started.
 */
function fence(userId, chatId, token, { deleted = () => false, inner = null, signal = null, held = null, now = Date.now } = {}) {
  const gone = () => { try { return deleted() !== false; } catch { return true; } };
  const lapsed = () => held !== null && !heldInForce(userId, chatId, held?.approvedAt, now());
  return {
    open: () => latest(userId, chatId, token) && !signal?.aborted && !lapsed() && !gone() && (!inner || inner.open()),
    started: () => { inner?.started(); },
  };
}

module.exports = { start, startTurn, TURN, latest, known, revoke, heldInForce, fence, TOKEN, CAP, HELD_TTL_MS, SKEW_MS,
  size: () => newest.size, revocations: () => revokedAt.size };
