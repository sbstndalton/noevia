'use strict';
// `/api/novie-tab/*` for the stub server: the same addresses, statuses and cookie as the front (rs/bins/noevia-server/src/novie_tab.rs), with the made-up door behind
// it in place of `ssh`. The passkey is a real one of the browser: the script puts the door's made-up key into Chrome's virtual authenticator.
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');

const PREFIX = '/api/novie-tab';
const COOKIE = 'noevia_novie_pass';
const STATUS = { bad_request: 400, too_large: 413, bad_type: 415, pdf_not_yet: 415, locked: 423, touch_refused: 403, challenge_over: 409, not_found: 409, approval_over: 409, already_sent: 409, not_offered: 409, other_chat: 409, too_many: 429, busy: 409, wrong_number: 409, key_known: 409, keys_full: 409, bad_thing: 422, wrong: 403, weak: 422, need_passkey: 403, code_needed: 403 };
/** What the stub's account signs in to Noevia with (v2-stub-server.cjs): the front refuses it for Novie. */
const NOEVIAS = 'qa-v2-password';

/** Mirrors rs/bins/noevia-server/src/novie_tab/things.rs so QA planted-fault checks match the real front. */
function validThingSnapshot(t) {
  const plain = (v) => !!v && typeof v === 'object' && !Array.isArray(v);
  const disallowed = /[\u0000-\u001f\u007f-\u009f\u00ad\u061c\u180e\u200b\u200c\u200e\u200f\u2028-\u202e\u2060-\u206f\ufeff\ufff9-\ufffb\u{e0000}-\u{e007f}]/u;
  const line = (v, most) => typeof v === 'string' && !/^[\s\u200d\ufe0f]*$/.test(v) && [...v].length <= most && !disallowed.test(v);
  const varName = (k) => /^[a-z][a-z0-9_]{0,31}$/.test(k);
  if (!plain(t) || !Number.isInteger(t.rev) || t.rev < 1 || !plain(t.look) || !plain(t.values)) return false;
  if (Buffer.byteLength(JSON.stringify(t.look)) + Buffer.byteLength(JSON.stringify(t.values)) > 65536) return false;
  if (!line(t.look.title, 120) || !Array.isArray(t.look.parts) || t.look.parts.length < 1 || t.look.parts.length > 40) return false;
  if (Object.keys(t.look).some((k) => k !== 'title' && k !== 'parts')) return false;
  const names = new Set();
  for (const p of t.look.parts) {
    if (!plain(p) || p.kind !== 'list' || !varName(p.name) || names.has(p.name)) return false;
    if ('label' in p && p.label !== undefined && !line(p.label, 120)) return false;
    if (Object.keys(p).some((k) => k !== 'kind' && k !== 'name' && k !== 'label')) return false;
    names.add(p.name);
  }
  const vKeys = Object.keys(t.values);
  if (vKeys.length !== names.size || vKeys.some((k) => !names.has(k))) return false;
  for (const k of vKeys) {
    const arr = t.values[k];
    if (!Array.isArray(arr) || arr.length > 200) return false;
    for (const item of arr) {
      if (!plain(item) || !line(item.text, 200) || typeof item.done !== 'boolean' || Object.keys(item).some((x) => !['text', 'done', 'whose'].includes(x))) return false;
    }
  }
  if (!plain(t.last) || ['added', 'removed', 'ticked', 'unticked'].some((k) => !Array.isArray(t.last[k]) || t.last[k].some((x) => !line(x, 200)))) return false;
  return (t.by === 'him' || t.by === 'her') && typeof t.at === 'string' && typeof t.back === 'boolean';
}

/** What the front tells a page of whose line it is: his, hers, nothing for both, and `unknown` for any other word. */
/** What our server lets through of what she is doing (rs/bins/noevia-server/src/novie_tab/door.rs, `Doing::told`): while she answers him the time and the step, at night nothing. */
const doingTold = (d) => {
  const hers = d.kind === 'own' || d.kind === 'elsewhere', at = hers || d.kind === 'here', elsewhere = d.kind === 'elsewhere', words = hers && String(d.words ?? '').trim() ? d.words : null;
  return { kind: d.kind, done: words ? d.done ?? null : null, of: words ? d.of ?? null : null, words, since: at ? d.since ?? null : null, step: at && d.step !== 'diary' ? d.step ?? null : null, where: elsewhere ? d.where ?? null : null, thread: elsewhere && String(d.thread ?? '').trim() ? d.thread : null };
};
const told = (t) => ({ ...t, values: Object.fromEntries(Object.entries(t.values).map(([name, items]) => [name, items.map(({ whose, ...item }) => ({ ...item, ...(whose === undefined || whose === 'both' ? {} : { whose: ['him', 'her'].includes(whose) ? whose : 'unknown' }) }))])) });
/** As the front does (`his_change` in things.rs): what he sends is held against the door's own version, and his marks are never believed. Null: not his to make. */
const hisChange = (now, set) => {
  const mark = (item) => (item.whose === 'both' ? undefined : item.whose), his = (item) => [undefined, 'him'].includes(mark(item));
  const out = {};
  for (const [name, items] of Object.entries(set ?? {})) {
    const kept = now.values[name], seen = told(now).values[name];
    if (!kept || !Array.isArray(items) || items.length < kept.length) return null;
    if (items.some((x, i) => (kept[i] ? x.text !== kept[i].text || (mark(x) !== undefined && mark(x) !== mark(seen[i])) || (x.done !== kept[i].done && !his(kept[i])) : !his(x)))) return null;
    out[name] = items.map((x, i) => (kept[i] ? { ...kept[i], done: x.done } : x));
  }
  return out;
};

/** The front's own headers for its page, so that a check runs under the real rules; `open` as for the one account that may speak. */
function pageHeaders(open) {
  const reply = fs.readFileSync(path.join(__dirname, '..', '..', 'rs', 'bins', 'noevia-server', 'src', 'reply.rs'), 'utf8');
  const text = (name) => new RegExp(`pub const ${name}: &str = "([^"]+)"`).exec(reply)[1];
  return { 'content-security-policy': text('CSP'), 'permissions-policy': text(open ? 'PERMISSIONS_POLICY_HEARS' : 'PERMISSIONS_POLICY') };
}

// QA_NOVIE_HEAR=1: he may speak into the box, too. `hears` is that switch; POST /api/qa-novie-tab {"set":{"ear":"busy"}} makes the made-up listening service say
// no (any of its codes, `lost`, or `ok` again), {"set":{"closed":true}} serves the next page without leave for the microphone.
module.exports = (on, port, hears = false) => {
  if (!on) return { flag: {}, serve: () => false, hear: () => false, page: () => ({}), upgrade: () => false };
  const { makeDoor, signed, cbor, kindOf, PIECE } = require(path.join(__dirname, '..', '..', 'rs', 'contracts', 'novie-door', 'made-up-door.cjs'));
  const door = makeDoor({ rpId: 'localhost', origins: [`http://localhost:${port}`] });
  const ears = require(path.join(__dirname, '..', '..', 'rs', 'contracts', 'novie-hear', 'made-up-ear.cjs'));
  let gone = false, ear = 'ok', closed = false, place = 'internet';
  let screenCard = null, memoryPercent = null;
  const cardSockets = new Set();
  const cardScreen = require('./novie-screen-stub.cjs')('live');
  const sounds = [];
  // His tasks (qa/made-up-tasks.cjs). One whose words hold a `#` goes to the made-up door, in a talk of its own as the front does it; the others wait for what a script says.
  const { madeUpTasks } = require('./made-up-tasks.cjs'), tasks = madeUpTasks({
    flags: {
      tell: process.env.QA_NOVIE_TASK_TELL === '1',
      line: process.env.QA_NOVIE_TASK_LINE === '1',
      files: process.env.QA_NOVIE_TASK_FILES === '1',
      versions: process.env.QA_NOVIE_TASK_VERSIONS === '1',
    },
  }), cards = new Map();
  const toHer = (t, pass, text) => {
    const own = `made-up-key-of-${t.task}`, mine = t.round;
    ask({ do: 'send', pass, own, message_id: crypto.randomUUID(), text }, (l) => {
      if (t.round !== mine) return;
      if (l.event === 'accepted' || l.event === 'queued') t.run = l.run;
      if (l.event === 'approval') { const { event, ...card } = l; cards.set(t.task, { ...card, task: t.task }); tasks.hers.wantsToRun(t.task); }
      if (l.event === 'approval_over') { cards.delete(t.task); tasks.hers.is(t.task, 'working'); }
      if (l.event !== 'reply') return;
      const [, before, question, rest] = /^([^]*?)(?:^|\n)TASK-QUESTION: (.+)((?:\n- .+)*)$/.exec(l.text) ?? [];
      if (l.result === 'stopped') tasks.hers.is(t.task, 'stopped'); else if (l.result === 'failed') tasks.hers.is(t.task, 'failed', { why: l.code }); else if (question) tasks.hers.asks(t.task, question, rest.split('\n- ').slice(1), before.trim() || null); else tasks.hers.ends(t.task, l.text);
    }, () => {});
  };
  /** The challenges for a passkey of a new device, each good once. */
  const given = new Map();
  /** The door's lines for one request, without what belongs to the line itself. */
  const ask = (fields, each, over) => {
    if (gone) { over('lost'); return; }
    let last = null;
    door.handle(JSON.stringify({ v: 1, id: crypto.randomUUID(), ...fields }), (text) => {
      const { v, id, n, ...line } = JSON.parse(text);
      last = line.event;
      each(line);
    }, () => over(last === 'end' || last === 'error' ? null : 'lost'));
  };
  const all = (fields) => new Promise((resolve) => { const lines = []; ask(fields, (l) => lines.push(l), (lost) => resolve(lost ? [{ event: 'error', code: lost, retry_after: null }] : lines)); });
  const cookies = (value, age) => [PREFIX, '/api/auth/logout'].map((at) => `${COOKIE}=${value}; Path=${at}; Max-Age=${age}; HttpOnly; Secure; SameSite=Strict`);

  async function answer(req, res, route, b, query) {
    const said = (status, body, more = {}) => { res.writeHead(status, { 'content-type': 'application/json', 'cache-control': 'no-store', date: new Date().toUTCString(), ...more }); res.end(JSON.stringify(body)); };
    const pass = (/(?:^|;\s*)noevia_novie_pass=([^;]+)/.exec(req.headers.cookie || '') || [])[1];
    const refuse = (e) => said(STATUS[e.code] ?? 503, e, e.code === 'locked' ? { 'set-cookie': cookies('', 0) } : {});
    const locked = () => refuse({ event: 'error', code: 'locked', retry_after: null });
    const one = async (fields, good) => { const [first] = await all(fields); if (first.event === 'error') refuse(first); else { const { event, for: _, ...rest } = first; good(rest); } };
    // As the front does: his passkey never signs the door's own bytes.
    const toSign = (purpose, x) => ({ ...x, options: { ...x.options, challenge: signed(purpose, Buffer.from(x.options.challenge, 'base64url')).toString('base64url') } });
    if (route === 'GET /status') { await one({ do: 'status', ...(pass ? { pass } : {}) }, (s) => {
      const its = s.unlocked && tasks.on ? { tasks: tasks.number, approval: s.approval ?? [...cards.values()][0] ?? null } : {}, { own, own_busy: _, ...rest } = s;
      const card = s.unlocked && screenCard === true ? { screen: { shown: true } } : {};
      const mem = s.unlocked && Number.isInteger(memoryPercent) && memoryPercent >= 0 && memoryPercent <= 100 ? { memory_percent: memoryPercent } : {};
      said(200, { ...rest, ...its, ...card, ...mem, ...(s.doing ? { doing: doingTold(s.doing) } : {}) });
    }); return; }
    if (['GET /tasks', 'GET /task', 'GET /task-write', 'GET /task-version', 'POST /task'].includes(route)) {
      if (gone) { refuse({ event: 'error', code: 'lost', retry_after: null }); return; }
      const [now] = await all({ do: 'status', ...(pass ? { pass } : {}) }), old = tasks.all().find((t) => t.task === b?.task), was = old?.round, [status, v] = tasks.handle(...route.split(' '), Object.fromEntries(query), b, now.unlocked === true);
      said(status, v);
      const t = v.task && tasks.all().find((x) => x.task === v.task.task);
      if (route !== 'POST /task' || !t || status !== 200) return;
      if (b.act === 'stop' && t.run && t.stopping) { await all({ do: 'stop', own: `made-up-key-of-${t.task}`, run: t.run }); return; }
      const words = t.talk.findLast((l) => l.who === 'him').text;
      if (t.round !== was && words.includes('#')) toHer(t, pass, words);
      return;
    }
    if (route === 'GET /history') {
      if (!pass) { locked(); return; }
      const lines = await all({ do: 'history', pass, limit: Number(query.get('limit') || 50), ...(query.get('before') ? { before: query.get('before') } : {}) });
      if (lines[0].event === 'error') { refuse(lines[0]); return; }
      said(200, { messages: lines.filter((l) => l.event === 'message').map(({ event, ...m }) => m), older: lines.find((l) => l.event === 'page').older });
      return;
    }
    if (route === 'GET /notes') {
      if (!pass) { locked(); return; }
      for (const k of query.keys()) if (k !== 'mark') { refuse({ event: 'error', code: 'bad_request', retry_after: null }); return; }
      const mark = query.get('mark');
      await one({ do: 'notes', pass, ...(mark ? { mark } : {}) }, (x) => said(200, x));
      return;
    }
    if (route === 'GET /note') {
      if (!pass) { locked(); return; }
      for (const k of query.keys()) if (k !== 'note') { refuse({ event: 'error', code: 'bad_request', retry_after: null }); return; }
      const note = query.get('note');
      if (!note) { refuse({ event: 'error', code: 'bad_request', retry_after: null }); return; }
      await one({ do: 'note', pass, note }, (x) => said(200, x));
      return;
    }
    if (route === 'GET /chats') {
      if (!pass) { locked(); return; }
      // As the front does: whatever a door lists, nothing of his Diary.
      await one({ do: 'chats', pass }, (x) => said(200, { now: x.now, list: x.list.filter((c) => !('talk' in c) && !('day' in c)).map(({ chat, began, last }) => ({ chat, began, last })), more: x.more }));
      return;
    }
    if (route === 'POST /new-chat' || route === 'POST /open-chat') {
      if (!pass) { locked(); return; }
      await one({ do: route === 'POST /new-chat' ? 'new_chat' : 'open_chat', pass, ...b }, (x) => (b.chat && x.chat !== b.chat ? refuse({ event: 'error', code: 'door_failed', retry_after: null }) : said(200, { chat: x.chat })));
      return;
    }
    if (route === 'GET /opening') {
      if (!pass) { locked(); return; }
      let more = { chat: query.get('chat') }, first = null;
      for (let n = 0; n < 3; n += 1) {
        const lines = await all({ do: 'history', pass, limit: 100, ...more });
        if (lines[0].event === 'error') { refuse(lines[0]); return; }
        first = lines.find((l) => l.event === 'message' && l.who === 'him' && l.text.trim())?.text.replace(/\s/g, ' ') ?? first;
        const { older } = lines.find((l) => l.event === 'page');
        if (!older) { said(200, { words: first && [...first].length > 80 ? `${[...first].slice(0, 79).join('')}\u2026` : first }); return; }
        more = { before: older };
      }
      said(200, { words: null });
      return;
    }
    // As the front does: a door that can looks itself which talk is open; for an older one it is asked right before.
    if ((route === 'POST /send' || route === 'POST /choose') && pass && b.chat) {
      const [state] = await all({ do: 'status', pass });
      if (state.event === 'state' && !state.chat_check) { if (state.chat && state.chat !== b.chat) { refuse({ event: 'error', code: 'other_chat', retry_after: null }); return; } delete b.chat; }
    }
    if (route === 'GET /choices' || route === 'POST /choose') {
      if (!pass) { locked(); return; }
      await one({ do: route === 'GET /choices' ? 'choices' : 'choose', pass, ...(route === 'GET /choices' ? {} : b) }, (x) => said(200, { thinking: x.thinking ?? null }));
      return;
    }
    if (route === 'POST /unlock') { await one({ do: 'unlock', ...b, ...(b.step === 'lock' ? { pass } : {}) }, (x) => (x.pass ? said(200, { until: x.until }, { 'set-cookie': cookies(x.pass, 43200) }) : said(200, x.options ? toSign('unlock', x) : x))); return; }
    if (route === 'POST /stop') { await one({ do: 'stop', ...b }, () => said(200, { stopping: true })); return; }
    if (route === 'POST /drop') { if (!pass) { locked(); return; } await one({ do: 'drop', pass, ...b }, () => said(200, { dropped: true })); return; }
    if (route === 'POST /file') {
      if (!pass) { locked(); return; }
      const f = new URLSearchParams(String(req.headers['x-novie-file'])), bytes = Buffer.concat(req.qaBytes ?? []);
      if (f.get('for') === 'task') {
        const bad = tasks.checkUpload(String(req.headers['x-novie-file'] ?? ''));
        if (bad) { refuse({ event: 'error', code: bad, retry_after: null }); return; }
      }
      const lines = [];
      await new Promise((r) => {
        const line = door.handle(JSON.stringify({ v: 1, id: crypto.randomUUID(), do: 'file', pass, name: f.get('name'), size: Number(f.get('size')), sha256: f.get('sha256') }), (x) => lines.push(JSON.parse(x)), r);
        for (let at = lines[0]?.have ?? 0; line?.more && at < bytes.length; at += PIECE) line.more(JSON.stringify({ data: bytes.subarray(at, at + PIECE).toString('base64') }));
      });
      const end = lines.at(-1);
      if (end.event === 'error') refuse({ event: 'error', code: end.code, retry_after: end.retry_after }); else said(200, { file: lines[0].file });
      return;
    }
    if (route === 'GET /picture') {
      if (!pass) { locked(); return; }
      const lines = await all({ do: 'picture', pass, picture: query.get('picture') });
      if (lines[0].event === 'error') { refuse(lines[0]); return; }
      const bytes = Buffer.concat(lines.filter((l) => l.event === 'piece').map((l) => Buffer.from(l.data, 'base64')));
      res.writeHead(200, { 'content-type': bytes[0] === 0x47 ? 'image/gif' : bytes[0] === 0x89 ? 'image/png' : 'image/jpeg', 'cache-control': 'no-store', 'content-security-policy': "default-src 'none'; sandbox" });
      res.end(bytes);
      return;
    }
    if (route === 'GET /made-all') {
      if (!pass) { locked(); return; }
      await one({ do: 'made_all', pass, limit: Number(query.get('limit') || 30), ...(query.get('before') ? { before: query.get('before') } : {}) }, ({ list, ...more }) => said(200, { ...more, list: list.map(({ own, chat: _, diary: __, ...x }) => ({ ...x, task: own?.replace('made-up-key-of-', '') ?? null })) }));
      return;
    }
    if (route === 'GET /made') {
      if (!pass) { locked(); return; }
      const lines = await all({ do: 'made', pass, made: query.get('made') });
      if (lines.at(-1).event === 'error') { refuse(lines.at(-1)); return; }
      const bytes = Buffer.concat(lines.filter((l) => l.event === 'piece').map((l) => Buffer.from(l.data, 'base64')));
      if (bytes.length > 5 * 1024 * 1024) { refuse({ event: 'error', code: 'too_large', retry_after: null }); return; }
      // As the front (made.rs, `served_as`): by the bytes alone, and never as a page or a drawing.
      const words = () => { try { return !new TextDecoder('utf-8', { fatal: true }).decode(bytes).includes('\0'); } catch { return false; } };
      const type = kindOf(bytes) ?? (bytes.subarray(0, 5).toString('latin1') === '%PDF-' ? 'application/pdf' : words() ? 'text/plain; charset=utf-8' : 'application/octet-stream');
      res.writeHead(200, { 'content-type': type, 'content-length': bytes.length, 'content-disposition': 'attachment; filename="file"', 'x-content-type-options': 'nosniff', 'cache-control': 'no-store', 'content-security-policy': "default-src 'none'; sandbox" });
      res.end(bytes);
      return;
    }
    if (route === 'POST /seen') { if (!pass) { locked(); return; } await one({ do: 'seen', pass, ...b }, (x) => said(200, x)); return; }
    if (route === 'POST /key') {
      const { step, ask: which } = b, late = () => refuse({ event: 'error', code: 'challenge_over', retry_after: null });
      if (['begin', 'answer', 'refuse', 'noted'].includes(step) && !pass) { locked(); return; }
      if (step === 'can') { const [x] = await all({ do: 'add_key', step: 'wait', ask: `k_${'0'.repeat(22)}` }); said(200, { can: x.event === 'key_state' }); return; }
      if (step === 'make') {
        const token = crypto.randomBytes(16).toString('base64url'), challenge = crypto.randomBytes(32).toString('base64url');
        given.set(token, challenge);
        said(200, { token, options: { challenge, rp: { name: 'noevia', id: 'localhost' }, user: { id: crypto.randomBytes(32).toString('base64url'), name: 'Novie', displayName: 'Novie' }, pubKeyCredParams: [-8, -7, -257].map((alg) => ({ alg, type: 'public-key' })), timeout: 60000, attestation: 'none', excludeCredentials: [], authenticatorSelection: { residentKey: 'preferred', userVerification: 'required', requireResidentKey: false }, extensions: { credProps: true }, hints: [] } });
        return;
      }
      if (step === 'ask') {
        // The front checks the registration with the code of its own passkeys and reads the key out of it; this reads the same places.
        const challenge = given.get(b.token), { response } = b.credential;
        given.delete(b.token);
        if (!challenge) { late(); return; }
        const client = JSON.parse(Buffer.from(response.clientDataJSON, 'base64url')), data = cbor(Buffer.from(response.attestationObject, 'base64url')).value.get('authData'), long = data.readUInt16BE(53);
        if (client.challenge !== challenge || client.type !== 'webauthn.create' || client.origin !== `http://localhost:${port}` || (data[32] & 0x45) !== 0x45) { refuse({ event: 'error', code: 'touch_refused', retry_after: null }); return; }
        const rest = data.subarray(55 + long), key = rest.subarray(0, rest.length - cbor(rest).rest.length);
        await one({ do: 'add_key', step, key: { id: data.subarray(55, 55 + long).toString('base64url'), public: key.toString('base64url') }, name: b.name }, (x) => said(200, { ask: x.ask, number: x.number, until: x.until }));
        return;
      }
      await one({ do: 'add_key', ...b, ...(pass && !['wait', 'drop'].includes(step) ? { pass } : {}), ask: which }, (x) => said(200, x.options ? toSign('add-key', x) : x.state ? { state: x.state } : step === 'answer' ? { name: x.name, at: x.at, count: x.count } : { [step === 'refuse' ? 'refused' : 'noted']: true }));
      return;
    }
    if (route === 'GET /log') {
      if (!pass) { locked(); return; }
      // As log.rs does it: nothing of her private time, no length, nothing of her own before it is over or without words, and a page is filled up from the ones behind it.
      let running = null, before = query.get('before'); const entries = [];
      do {
        const lines = await all({ do: 'log', pass, ...(before ? { before } : {}) });
        if (lines[0]?.event === 'error') { refuse(lines[0]); return; }
        running ??= lines[0].chat;
        entries.push(...lines.filter((l) => l.event === 'entry' && l.kind !== 'private' && (l.kind === 'chat' || (l.end && /[^\s\u200d\ufe0f]/.test(l.line ?? '')))).map(({ event, seconds, ...x }) => x));
        before = lines.find((l) => l.event === 'page').older;
      } while (before && entries.length <= 100);
      said(200, { running, entries: entries.slice(0, 100), older: entries.length > 100 ? entries[99].entry : null });
      return;
    }
    if (route === 'POST /password') {
      const { step, password, device, name } = b, flat = (keys) => Object.keys(b).sort().join() === keys;
      if (step === 'can' && flat('step')) { const [x] = await all({ do: 'sessions', pass: `p_${'0'.repeat(40)}` }); if (x.code === 'locked' || x.code === 'bad_request') said(200, { can: x.code === 'locked' }); else refuse(x); return; }
      if (step === 'open' && flat('device,name,password,step')) {
        await one({ do: 'password', step, password, device, name, from: place }, (x) => said(200, { until: x.until, with: x.with }, { 'set-cookie': cookies(x.pass, 14400) }));
        return;
      }
      if (!((step === 'set' && flat('password,step')) || (step === 'remove' && flat('step')))) { refuse({ event: 'error', code: 'bad_request', retry_after: null }); return; }
      if (!pass) { locked(); return; }
      if (step === 'set') {
        const [now] = await all({ do: 'status', pass });
        if (now.event === 'error') { refuse(now); return; }
        if (!now.unlocked) { locked(); return; }
        if (now.with !== 'passkey') { refuse({ event: 'error', code: 'need_passkey', retry_after: null }); return; }
        if (password.trim() === NOEVIAS) { refuse({ event: 'error', code: 'weak', retry_after: null, why: 'noevia' }); return; }
      }
      await one({ do: 'password', step, pass, ...(step === 'set' ? { password } : {}) }, (x) => said(200, { set: x.set }));
      return;
    }
    if (route === 'POST /sessions') {
      if (!pass) { locked(); return; }
      await one({ do: 'sessions', pass, ...(b.step === 'list' ? {} : b) }, (x) => said(200, { list: x.list, ...(x.openings ? { openings: x.openings, openings_dropped: x.openings_dropped } : {}) }));
      return;
    }
    if (route === 'GET /things') {
      if (!pass) { locked(); return; }
      const lines = await all({ do: 'things', pass });
      if (lines[0]?.event === 'error') { refuse(lines[0]); return; }
      const list = lines.filter((l) => l.event === 'thing').map(({ event, ...t }) => t);
      if (list.some((t) => !validThingSnapshot(t))) { refuse({ event: 'error', code: 'bad_thing', retry_after: null }); return; }
      said(200, { things: list.map(told) });
      return;
    }
    if (route === 'GET /thing') {
      if (!pass) { locked(); return; }
      const id = query.get('thing');
      if (!id) { refuse({ event: 'error', code: 'bad_request', retry_after: null }); return; }
      await one({ do: 'thing', pass, thing: id }, (x) => {
        if (!validThingSnapshot(x)) { refuse({ event: 'error', code: 'bad_thing', retry_after: null }); return; }
        said(200, told(x));
      });
      return;
    }
    if (route === 'POST /thing') {
      if (!pass) { locked(); return; }
      if (b?.set) {
        const [now] = await all({ do: 'thing', pass, thing: b.thing });
        if (now.event === 'error') { refuse(now); return; }
        const { event: _, ...present } = now;
        if (!validThingSnapshot(present)) { refuse({ event: 'error', code: 'bad_thing', retry_after: null }); return; }
        if (present.rev !== b.base) { said(409, { changed: true, ...told(present) }); return; }
        b.set = hisChange(present, b.set);
        if (!b.set) { refuse({ event: 'error', code: 'bad_thing', retry_after: null }); return; }
      }
      const reqFields = b?.back === true ? { do: 'thing-back', pass, thing: b.thing, base: b.base } : { do: 'thing-set', pass, thing: b?.thing, base: b?.base, set: b?.set };
      const [first] = await all(reqFields);
      if (first.event === 'error') { refuse(first); return; }
      const { event, ...rest } = first;
      if (!validThingSnapshot(rest)) { refuse({ event: 'error', code: 'bad_thing', retry_after: null }); return; }
      if (event === 'changed') { said(409, { changed: true, ...told(rest) }); return; }
      said(200, told(rest));
      return;
    }
    if (route === 'POST /approval') {
      if (b.choice === 'once' && !pass) { locked(); return; }
      const { task, ...rest } = b;
      await one({ do: 'approval', ...rest, ...(task ? { own: `made-up-key-of-${task}` } : {}), ...(b.choice === 'once' ? { pass } : {}) }, (x) => said(200, x.choice ? { choice: x.choice } : toSign('once', x)));
      return;
    }
    if (route !== 'POST /send') { said(404, { error: 'Not found' }); return; }
    if (!pass) { locked(); return; }
    res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-store, no-transform', date: new Date().toUTCString() });
    const tell = (l) => { if (!res.destroyed) res.write(`data: ${JSON.stringify(l)}\n\n`); };
    ask({ do: 'send', pass, ...b }, tell, (lost) => { if (lost) tell({ event: 'error', code: lost, retry_after: null }); res.end(); });
  }

  return {
    // QA_TRY_NEW=1: the server names this account among those who may try what is new.
    flag: { novieTab: true, ...(process.env.QA_TRY_NEW === '1' ? { tryNew: true } : {}), ...(hears ? { novieHears: true } : {}) },
    page: () => (hears ? pageHeaders(!closed) : {}),
    /** Before the stub reads a body as text: this one is sound. */
    hear(req, res, p) {
      if (!hears || p !== `${PREFIX}/hear` || req.method !== 'POST') return false;
      const pieces = [];
      req.on('data', (d) => pieces.push(d));
      req.on('end', async () => {
        const sound = Buffer.concat(pieces);
        const say = (status, body) => { res.writeHead(status, { 'content-type': 'application/json', 'cache-control': 'no-store' }); res.end(JSON.stringify(body)); };
        const no = (code, status) => say(status, { event: 'error', code });
        const pass = (/(?:^|;\s*)noevia_novie_pass=([^;]+)/.exec(req.headers.cookie || '') || [])[1];
        const [state] = pass ? await all({ do: 'status', pass }) : [];
        if (!state?.unlocked) { no('locked', 423); return; }
        if (sound.length > ears.LONGEST) { no('too_long', 413); return; }
        const view = new Int16Array(sound.buffer.slice(sound.byteOffset, sound.byteOffset + sound.length));
        sounds.push({ bytes: sound.length, loudest: view.reduce((top, v) => Math.max(top, Math.abs(v)), 0), type: req.headers['content-type'] });
        if (ear !== 'ok') { no(ear, ear === 'busy' ? 429 : 503); return; }
        const said = ears.answer({ v: 1, id: 'qa', do: 'hear', bytes: sound.length }, sound);
        setTimeout(() => { if (said.event === 'text') say(200, { text: said.text }); else no(said.code, 400); }, 700);
      });
      return true;
    },
    serve(req, res, p, b) {
      if (p === '/api/qa-novie-tab') {
        // `tasks`: what happens to them, one after the other: ["add", title] or what she does, by name (qa/made-up-tasks.cjs). `withTasks`: whether the server has them at all.
        for (const [what, ...more] of b.set?.tasks ?? []) if (what === 'add') tasks.add(...more); else tasks.hers[what](...more);
        if ('withTasks' in (b.set ?? {})) tasks.on = b.set.withTasks;
        if ('screenCard' in (b.set ?? {})) {
          screenCard = b.set.screenCard;
          if (screenCard !== true) for (const s of [...cardSockets]) { try { s.write(Buffer.from([0x88, 0x02, 0x03, 0xe8])); s.end(); } catch {} }
        }
        if ('memoryPercent' in (b.set ?? {})) memoryPercent = b.set.memoryPercent;
        if (b.set?.taskFlags && typeof b.set.taskFlags === 'object') Object.assign(tasks.flags, b.set.taskFlags);
        if (b.set) { door.set(b.set); if ('gone' in b.set) gone = b.set.gone; if ('ear' in b.set) ear = b.set.ear; if ('closed' in b.set) closed = b.set.closed; if ('place' in b.set) place = b.set.place; }
        res.writeHead(200, { 'content-type': 'application/json' });
        res.end(JSON.stringify({ sounds, tasks: tasks.all(), acts: tasks.acts, asked: tasks.asked, key: { id: door.key.id, privateKey: door.key.privateKey }, heard: door.heard.map((h) => ({ ...h, pass: h.pass ? 'yes' : undefined, ...(h.password ? { password: 'yes', signs: [...h.password].length } : {}) })), touches: door.touches, history: door.history, dropped: door.dropped, things: [...door.things.values()].map((e) => e.versions[e.versions.length - 1]) }));
        return true;
      }
      if (!p.startsWith(`${PREFIX}/`)) return false;
      void answer(req, res, `${req.method} ${p.slice(PREFIX.length)}`, b, new URL(req.url, 'http://h').searchParams);
      return true;
    },
    /** Opt-in WebSocket upgrade for /api/novie-tab/screen-card during QA runs. */
    upgrade(req, socket) {
      const { pathname } = new URL(req.url, 'http://h');
      if (pathname !== `${PREFIX}/screen-card`) return false;
      const hasPass = /(?:^|;\s*)noevia_novie_pass=[^;]+/.test(req.headers.cookie || '');
      if (screenCard !== true || !hasPass) { socket.write('HTTP/1.1 404 Not Found\r\ncache-control: no-store\r\n\r\n'); socket.destroy(); return true; }
      cardSockets.add(socket);
      socket.on('close', () => cardSockets.delete(socket));
      const origUrl = req.url;
      req.url = '/api/novie-screen/live';
      cardScreen.upgrade(req, socket);
      req.url = origUrl;
      return true;
    },
  };
};
