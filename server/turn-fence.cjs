'use strict';
// noevia-rs#566: the newest chat turn this process began, per (account, chat). Every turn takes a token as it starts
// (chat.cjs, before it keeps the turn or hands it off), so a later turn in the chat (a resend, retry or regenerate,
// whatever its text) replaces it. A card the front answered after its client left runs only while its turn's token is
// still the newest: the front carries it to the execute bridge (rust-chat-native.cjs), where the fence is checked as
// the call arrives and again, synchronously, at the call's outbound write (tool-write-fence.cjs), after every await of
// the front's own checks. In memory, as the open cards are (a restart clears both). Past CAP chats the oldest entry is
// let go: its token is then never the newest, so its late approval runs nothing.
const crypto = require('node:crypto');

const CAP = 10000;
const TOKEN = /^[0-9a-f]{32}$/;
const newest = new Map();
const keyOf = (userId, chatId) => JSON.stringify([userId, chatId]);
const named = (v) => typeof v === 'string' && v.length > 0;

/** The token of a turn starting now in this chat (null without an account or a chat). */
function start(userId, chatId) {
  if (!named(userId) || !named(chatId)) return null;
  const key = keyOf(userId, chatId);
  const token = crypto.randomBytes(16).toString('hex');
  newest.delete(key);
  newest.set(key, token);
  while (newest.size > CAP) newest.delete(newest.keys().next().value);
  return token;
}

/** Whether `token` is still the newest turn's in this chat. */
function latest(userId, chatId, token) {
  return named(userId) && named(chatId) && typeof token === 'string' && TOKEN.test(token)
    && newest.get(keyOf(userId, chatId)) === token;
}

/**
 * A write fence (tool-write-fence.cjs) open while the turn is the chat's newest and `deleted()` answers false.
 * `inner`, a grant's redeemed fence, must be open as well, and is the one told the call started.
 */
function fence(userId, chatId, token, { deleted = () => false, inner = null } = {}) {
  const gone = () => { try { return deleted() !== false; } catch { return true; } };
  return {
    open: () => latest(userId, chatId, token) && !gone() && (!inner || inner.open()),
    started: () => { inner?.started(); },
  };
}

module.exports = { start, latest, fence, TOKEN, CAP, size: () => newest.size };
