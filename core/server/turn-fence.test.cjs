'use strict';
// noevia-core#413 (review BLOCKER): a revoke lasts as long as any held approval it covers can, however many other
// revokes follow; a repeated revoke never lowers its time; past CAP live revokes the module fails closed. Its own
// process (node --test runs each file alone), so the module's maps start empty. Synthetic ids only.
const assert = require('node:assert/strict');
const test = require('node:test');
const turnFence = require('./turn-fence.cjs');

const T0 = 1_800_000_000_000;

test('a revoke outlives a flood of other revokes while the approval it covers could still run', () => {
  const approvedAt = T0;
  turnFence.revoke('qa-user-a', 'qa-chat-a', T0 + 1);
  assert.equal(turnFence.heldInForce('qa-user-a', 'qa-chat-a', approvedAt, T0 + 2), false);
  // Every flood revoke is long past its own approvals' lifetime only after HELD_TTL_MS + SKEW_MS: here the flood runs
  // while chat a's approval is still live, then again once it has expired.
  const later = T0 + turnFence.HELD_TTL_MS + turnFence.SKEW_MS + 3;
  for (let i = 0; i < turnFence.CAP; i += 1) turnFence.revoke('qa-user-flood', `qa-chat-${i}`, T0 + 2);
  assert.equal(turnFence.heldInForce('qa-user-a', 'qa-chat-a', approvedAt, T0 + 3), false, 'let go to the flood, still refused');
  // An unrelated approval answered after every revoke so far is unaffected.
  assert.equal(turnFence.heldInForce('qa-user-b', 'qa-chat-b', T0 + 5, T0 + 6), true);
  // Once the covered approvals can no longer run, the old revokes are pruned instead of evicting live ones.
  for (let i = 0; i < turnFence.CAP; i += 1) turnFence.revoke('qa-user-flood-2', `qa-chat-${i}`, later);
  assert.ok(turnFence.revocations() <= turnFence.CAP);
  assert.equal(turnFence.heldInForce('qa-user-flood-2', 'qa-chat-1', later, later + 1), false);
  assert.equal(turnFence.heldInForce('qa-user-c', 'qa-chat-c', later + 5, later + 6), true, 'pruning raised no floor');
});

test('a repeated revoke keeps the later time', () => {
  const t = T0 + 10 * turnFence.HELD_TTL_MS;
  turnFence.revoke('qa-user-r', 'qa-chat-r', t + 100);
  turnFence.revoke('qa-user-r', 'qa-chat-r', t + 50);
  assert.equal(turnFence.heldInForce('qa-user-r', 'qa-chat-r', t + 80, t + 120), false, 'still revoked at t+100');
  assert.equal(turnFence.heldInForce('qa-user-r', 'qa-chat-r', t + 101, t + 120), true);
});

test('past CAP live revokes, the oldest lapses every held approval answered up to its time (fail closed)', () => {
  const t = T0 + 20 * turnFence.HELD_TTL_MS;
  turnFence.revoke('qa-user-old', 'qa-chat-old', t);
  for (let i = 0; i <= turnFence.CAP; i += 1) turnFence.revoke('qa-user-live', `qa-chat-${i}`, t + 10);
  assert.ok(turnFence.revocations() <= turnFence.CAP);
  // qa-user-old's revoke was let go, yet its approval still does not run, and neither does anyone's answered as early.
  assert.equal(turnFence.heldInForce('qa-user-old', 'qa-chat-old', t - 1, t + 20), false);
  assert.equal(turnFence.heldInForce('qa-user-other', 'qa-chat-other', t - 1, t + 20), false, 'over-wide, never lost');
  assert.equal(turnFence.heldInForce('qa-user-other', 'qa-chat-other', t + 11, t + 20), true);
});
