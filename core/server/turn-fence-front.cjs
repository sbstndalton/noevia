'use strict';
// port-15 step C (noevia-rs#706): with NOEVIA_RUST_TURN_FENCE=1 (strict, read once at start) the Rust front owns the
// turn fences (noevia-rs turn_fence_routes.rs, POST /v1/turn-fence/{start,check,revoke} on its private store
// listener) and is their ONE token issuer: chat.cjs's own turn and the native-prepare op (rust-chat-native.cjs
// `turn-fence`) both ask it through this module. Off (unset, empty, 0 or anything else), nothing here runs and
// turn-fence.cjs stays the owner, exactly as before.
//
// What Node keeps (memory only, this process):
// - `node`: this process's own 32-hex start id, sent on every call. The front wipes every chat's turn when it sees a
//   different one, so a card answered late can never write in a new Node process under the old process's token.
//   Node's own state starts empty with it. The web supervisor runs ONE Node process at a time (the pair lock; Node's
//   exit stops the front too), so the ids never interleave.
// - which chats started a turn in this process (`known`), with the token the front answered (null: the start failed,
//   so the chat's writes have no fence and are refused: `fenceless`).
// - a closing generation per chat and per account. A check's `open` answer is trusted only for `windowMs` (at most
//   WINDOW_MS) from the moment this process SENT that check (monotonic clock, never the reply time, never the wall
//   clock), and only while no close (a superseding start, a revoke, the front's closed push) happened since it was
//   sent: a reply overtaken by a close is never trusted.
// - its own revokes (turn-fence.cjs revoke()), applied in addition to the front's answer: the grants stay in Node
//   until step E, and the front keeps revokes in memory only.
// NOEVIA_RUST_CHAT_FENCE=1 (strict, beside TURN_FENCE; chat executor slice 2, steps E/F and noevia#3194) makes the
// front the turn-token owner ("owned") and fences the turns Node runs itself for a live client (guard(): a fresh
// front check before the write is sent, the write refused when the front does not say open).
// The switch here says what Node WANTS (`guarding`); `owned` tracks whether the front's latest answer carried the
// ownership word (OWNER_HEADER). Even while `owned` is true, Node keeps a local revoke copy in turn-fence.cjs for
// the hold window (HELD_TTL_MS, 5 min) and checks it in fence() (sbstndalton/noevia#3282, #3283): if the front
// restarts inside HELD_TTL_MS (especially with CHAT_FENCE off) or answers 200+OWNER_HEADER with revoked !== true,
// the revoke is still held locally and any held approval answered at or before it lapses. Turn tokens stay in the
// front alone (turn-fence.cjs keeps no turn records).
// Limit (sbstndalton/noevia#3347): that local revoke copy is Node memory only, like the held approvals themselves.
// A NODE restart inside HELD_TTL_MS loses it, together with the approvals it would lapse; the new process starts
// with a new `node` id, so the front wipes every chat's turn and nothing held under the old process can write.
// It covers a FRONT restart only, never a Node restart.
// Every failure is closed: no answer in time (check 2 s, start/revoke 2.5 s), a non-200, a missing capability header
// or a malformed body. Nothing is retried blindly (a retried start would reuse the same turn id; a revoke is asked
// again only when the user asks again). Nothing here logs ids, tokens or text.
const crypto = require('node:crypto');
const { performance } = require('node:perf_hooks');
const local = require('./turn-fence.cjs');
const { trustedFront } = require('./trusted-front.cjs');

const SWITCH = 'NOEVIA_RUST_TURN_FENCE';
const OWNED_SWITCH = 'NOEVIA_RUST_CHAT_FENCE';
const PROTOCOL = 'turn-fence-v1';
const CAPABILITY_HEADER = 'x-noevia-capability';
const CAPABILITY = 'turn-fence-owner';
// Set to '1' on every answer ONLY by a front that owns the fences (its own NOEVIA_RUST_CHAT_FENCE=1). Core drops its own
// revoke copy only after hearing it; an answer without it (a front that has the switch off, an older one) means: keep it.
const OWNER_HEADER = 'x-noevia-fence-owner';
// The front pushes here (store token) when a chat's (or an account's) fences closed; answered synchronously.
const CLOSED_PATH = '/internal/chat/turn-fence/closed';
// How long an `open` answer may be acted on, from when its check was sent (the front's WINDOW).
const WINDOW_MS = 2000;
const CHECK_TIMEOUT_MS = 2000;
// The front's route cap is 2.5 s (its ack-or-wait ends within 2 s); start and revoke wait at least that.
const CALL_TIMEOUT_MS = 2500;
const CAP = local.CAP;
// noevia#3232: maximum distinct concurrent in-flight lease renewals before failing closed.
const MAX_CONCURRENT_RENEWALS = 64;
const CHAT_ID_CAP = 400;
const USER_CAP = 200;
const TOKEN = local.TOKEN;
const TURN = local.TURN;

/** Strict: only '1' is on (the front refuses to start on anything but unset, '', '0' or '1'). */
function enabled(env = process.env) { return env[SWITCH] === '1'; }
/** NOEVIA_RUST_CHAT_FENCE, strict like the above; it acts only beside NOEVIA_RUST_TURN_FENCE=1 (no front owner without). */
function ownedEnabled(env = process.env) { return env[OWNED_SWITCH] === '1'; }

const named = (v, cap) => typeof v === 'string' && v.length > 0 && v.length <= cap;
const stripped = (chat) => require('./chat-lists.cjs').safeChatId(chat);
const keyOf = (user, chat) => JSON.stringify([user, chat]);

/**
 * `call(op, payload, timeoutMs)` -> {status, body, capability} (project-store-client.cjs turnFence); it may throw.
 * `monotonic` is Node's monotonic clock (ms), `wall` the wall clock the held approvals and revokes are in.
 */
function createFrontFence({ call, monotonic = () => performance.now(), wall = Date.now, fences = local,
  node = crypto.randomBytes(16).toString('hex'), cap = CAP, owned: wanted = false,
  maxConcurrentRenewals = MAX_CONCURRENT_RENEWALS } = {}) {
  if (typeof call !== 'function' || !TOKEN.test(node)) throw new Error('turn fence front: call and a 32-hex node id are required');
  const known = new Map(); // key -> token | null
  const closedAt = new Map(); // key -> generation
  const userClosedAt = new Map(); // user -> generation
  // noevia#3232: merge concurrent renewals with the same (user, chat, token, approvedAt) and cap distinct in-flight checks.
  const inFlightRenewals = new Map(); // renewKey -> Promise<ticket | null>
  const renewalCap = Number.isInteger(maxConcurrentRenewals) && maxConcurrentRenewals > 0 ? maxConcurrentRenewals : MAX_CONCURRENT_RENEWALS;
  const renewKeyOf = (user, chat, token, approvedAt) => JSON.stringify([user, chat, token, approvedAt ?? null]);
  let generation = 0;
  // A generation dropped for room: every check sent before it is untrusted (fail closed, never a lost close).
  let floor = 0;
  // Whether the front's latest answer said it owns the fences (see the header). Starts false: nothing heard.
  let frontOwns = false;

  const bounded = (map) => {
    while (map.size > cap) {
      const [k, g] = map.entries().next().value;
      map.delete(k);
      if (typeof g === 'number') floor = Math.max(floor, g);
    }
  };
  /** Closes this process's trust in every earlier `open` answer for the chat (null: every chat of the account). */
  function close(user, chat) {
    const g = ++generation;
    if (chat === null) { userClosedAt.delete(user); userClosedAt.set(user, g); bounded(userClosedAt); }
    else { const k = keyOf(user, chat); closedAt.delete(k); closedAt.set(k, g); bounded(closedAt); }
    return g;
  }
  const closedSince = (user, chat, g) => floor > g
    || (closedAt.get(keyOf(user, chat)) ?? 0) > g || (userClosedAt.get(user) ?? 0) > g;

  async function ask(op, payload, timeoutMs) {
    // Ownership is believed only for as long as the front keeps saying so: a good answer carrying the word sets it, EVERY
    // other outcome (no answer, a timeout, a non-200, a missing capability, a front that came back without the switch)
    // clears it. (Not cleared while a call is in flight: overlapping revokes would otherwise see each other's flight.)
    try {
      const r = await call(op, { ...payload, node }, timeoutMs);
      if (!r || r.status !== 200 || r.capability !== CAPABILITY || !r.body || typeof r.body !== 'object') { frontOwns = false; return null; }
      frontOwns = wanted === true && r.fenceOwner === '1';
      return r.body;
    } catch { frontOwns = false; return null; }
  }

  /** The token of a turn starting now in this chat, from the front (null: none, and the chat's writes are refused).
   *  `turn` (32 hex) names the turn: the same turn asking again gets its token back (the front's startTurn). */
  async function start(user, chat, turn = crypto.randomBytes(16).toString('hex')) {
    if (!named(user, USER_CAP) || !named(chat, CHAT_ID_CAP) || stripped(chat) !== chat || typeof turn !== 'string' || !TURN.test(turn)) return null;
    const k = keyOf(user, chat);
    // Any earlier token of the chat stops being trusted here at once; the front answers the new one only once the
    // older open answers ran out (or Node acknowledged their close).
    close(user, chat);
    known.delete(k); known.set(k, null);
    bounded(known);
    const body = await ask('start', { user, chat, turn }, CALL_TIMEOUT_MS);
    const token = body && typeof body.token === 'string' && TOKEN.test(body.token) ? body.token : null;
    if (token && known.has(k)) { known.delete(k); known.set(k, token); }
    return token;
  }

  /** Whether a turn has begun in this chat since this process started (a failed start counts: fenceless). */
  const isKnown = (user, chat) => named(user, USER_CAP) && named(chat, CHAT_ID_CAP) && known.has(keyOf(user, chat));

  /** Asks the front whether `token` is the chat's newest (and, with `approvedAt`, that held approval in force).
   *  Answers a trust ticket {user, chat, sentAt, until, generation}, or null (closed). */
  async function check(user, chat, token, approvedAt = null) {
    if (!named(user, USER_CAP) || !named(chat, CHAT_ID_CAP) || stripped(chat) !== chat || typeof token !== 'string' || !TOKEN.test(token)) return null;
    const g = generation;
    const sentAt = monotonic();
    const body = await ask('check', { user, chat, token, ...(approvedAt !== null && approvedAt !== undefined ? { approvedAt } : {}) }, CHECK_TIMEOUT_MS);
    if (!body || body.open !== true || !(Number.isFinite(body.windowMs) && body.windowMs > 0)) return null;
    if (closedSince(user, chat, g)) return null;
    return Object.freeze({ user, chat, token, approvedAt: approvedAt ?? null, generation: g, until: sentAt + Math.min(body.windowMs, WINDOW_MS) });
  }

  /** noevia#3232: coalesce concurrent renewals for the same (user, chat, token, approvedAt) into one in-flight check
   *  and cap total distinct concurrent renewals (failing closed at the cap). Never merges across tokens or approvedAt. */
  function renewTicket(user, chat, token, approvedAt) {
    const rk = renewKeyOf(user, chat, token, approvedAt);
    const existing = inFlightRenewals.get(rk);
    if (existing) return existing;
    if (inFlightRenewals.size >= renewalCap) return Promise.resolve(null);
    const pending = check(user, chat, token, approvedAt).finally(() => {
      if (inFlightRenewals.get(rk) === pending) inFlightRenewals.delete(rk);
    });
    inFlightRenewals.set(rk, pending);
    return pending;
  }

  /** A ticket's write fence (tool-write-fence.cjs): open while its trust lasts, nothing closed it since, the chat is not
   *  deleted, the call not aborted, Node's own revokes do not cover a held approval, and `inner` (a grant's redeemed
   *  fence) is open as well. Synchronous. */
  function fence(ticket, { deleted = () => false, inner = null, signal = null, held = null, now = wall } = {}) {
    let current = ticket;
    const gone = () => { try { return deleted() !== false; } catch { return true; } };
    const trusted = () => !!current && monotonic() < current.until && !closedSince(current.user, current.chat, current.generation);
    // Always consult local revokes as well as the time bound (sbstndalton/noevia#3282): heldInForce enforces the
    // HELD_TTL_MS/SKEW_MS time bound on the held approval AND lapses any held approval covered by a local revoke
    // even if the front restarted inside the hold window (including with CHAT_FENCE off).
    const lapsed = () => held !== null && !fences.heldInForce(ticket?.user, ticket?.chat, held?.approvedAt, now());
    const rest = () => !signal?.aborted && !lapsed() && !gone() && (!inner || inner.open());
    return {
      open: () => trusted() && rest(),
      started: () => { inner?.started(); },
      /** noevia#3195: the front-run write (Drive, MCP, page save) asks this fence again right before each effect, and
       *  its connections, credentials and retries can take longer than the trust window. A window that merely ran out is
       *  not a close: ask the front afresh (the same token and held time, a new check sent now) and trust that answer
       *  for its own window. Nothing that closed it is renewed: a superseding start, a revoke or the front's closed push
       *  since the ticket was issued (the generation), an aborted call, a deleted chat, a lapsed held approval, a closed
       *  inner fence. A front that does not answer, or answers closed, renews nothing. True only when the fence is open
       *  again; the caller reads open() with no await after it. */
      renew: async () => {
        if (!ticket || !current || closedSince(ticket.user, ticket.chat, current.generation) || !rest()) return false;
        const fresh = await renewTicket(ticket.user, ticket.chat, ticket.token, ticket.approvedAt);
        if (!fresh) return false;
        current = fresh;
        return trusted() && rest();
      },
    };
  }

  /** The chat's (null: the account's) held approvals answered up to `at` lapse. Node's trust closes at once and stays
   *  closed until a fresh check says open; Node keeps its own revoke too. True only once the front confirmed it (it
   *  answers after Node acknowledged the close or the window ran out): only then may the user be told. */
  async function revoke(user, chat, at = wall()) {
    if (!named(user, USER_CAP) || (chat !== null && (!named(chat, CHAT_ID_CAP) || stripped(chat) !== chat))) return false;
    close(user, chat);
    // Always keep a local revoke copy for HELD_TTL_MS (sbstndalton/noevia#3282, #3283): survives a front restart
    // inside the hold window (even with CHAT_FENCE off) and covers a 200+OWNER_HEADER reply where revoked !== true.
    fences.revoke(user, chat, at);
    const body = await ask('revoke', { user, chat, ...(Number.isSafeInteger(at) && at > 0 ? { at } : {}) }, CALL_TIMEOUT_MS);
    return !!body && body.revoked === true;
  }

  /**
   * noevia#3194: the fence for a write Node's OWN turn (a live client; not the front's executor) is about to send.
   * Only when owned: asks the front afresh, with this turn's token (`tokenReady`: the start the turn sent when it
   * began), and answers a write fence (tool-write-fence.cjs) open on that answer; `inner` (a redeemed grant's fence)
   * stays inside it. null = the write must not run: no chat id, no token (the start failed: fenceless), the front
   * does not say open (a newer turn, a revoke, a deleted chat, no answer in time), or the call was aborted.
   * undefined = not owned, the caller keeps what it had. Never throws.
   */
  async function guard(user, chat, tokenReady, { signal = null, deleted = () => false, inner = null } = {}) {
    if (!wanted) return undefined;
    try {
      if (!named(user, USER_CAP) || !named(chat, CHAT_ID_CAP) || stripped(chat) !== chat) return null;
      let token = null;
      try { token = await tokenReady; } catch { token = null; }
      if (typeof token !== 'string' || !TOKEN.test(token)) return null;
      const ticket = await check(user, chat, token);
      if (!ticket) return null;
      const f = fence(ticket, { deleted, inner, signal });
      return f.open() ? f : null;
    } catch { return null; }
  }

  /** The front's closed push: closes synchronously, then acknowledges. */
  function closedRoute({ secret, json, readJson }) {
    return async (req, res) => {
      if (String(req.url || '').split('?')[0] !== CLOSED_PATH) return false;
      if (req.method !== 'POST' || !trustedFront(req, secret)) { json(res, 404, { error: 'Not found' }); return true; }
      let body = null;
      try { body = await readJson(req); } catch { body = null; }
      const plain = body && typeof body === 'object' && !Array.isArray(body);
      const user = plain ? body.user : null, chat = plain ? body.chat : undefined;
      const chatOk = chat === null || (named(chat, CHAT_ID_CAP) && stripped(chat) === chat);
      if (!plain || body.protocol !== PROTOCOL || !named(user, USER_CAP) || !chatOk) { json(res, 400, { error: 'Invalid request' }); return true; }
      close(user, chat);
      // No await between the close and the acknowledgement.
      json(res, 200, { ack: true, protocol: PROTOCOL });
      return true;
    };
  }

  return { node, get owned() { return frontOwns; }, guarding: wanted === true, start, known: isKnown, check, fence, guard, revoke, close, closedRoute,
    size: () => known.size, inFlightRenewals: () => inFlightRenewals.size };
}

// The process's one instance (index.cjs configures it at start when the switch is on); null when off.
let active = null;
function configure(env, deps) { active = enabled(env) ? createFrontFence({ ...deps, owned: ownedEnabled(env) }) : null; return active; }

module.exports = { SWITCH, OWNED_SWITCH, OWNER_HEADER, ownedEnabled, PROTOCOL, CAPABILITY_HEADER, CAPABILITY, CLOSED_PATH, WINDOW_MS, CHECK_TIMEOUT_MS, CALL_TIMEOUT_MS, MAX_CONCURRENT_RENEWALS,
  enabled, createFrontFence, configure, active: () => active,
  /** Tests only. */
  setActiveForTest: (f) => { active = f; } };
