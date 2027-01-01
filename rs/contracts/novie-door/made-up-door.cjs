#!/usr/bin/env node
'use strict';
// A made-up door for tests, and nothing else: it speaks the format of examples.v1.json with a made-up Novie behind it.
//   made-up-door.cjs --serve <socket> [rpId] [origin]   the door, with its made-up passkey, until it is stopped
//   made-up-door.cjs --ask <socket>                     what stands in for `ssh`: one line in, the answer out
// Required as a module it gives `makeDoor` (web/qa/v2-stub-server.cjs). It is as strict as the real one about the shape of a request, and what
// she says depends on a word with a # in his message. No real key, no real words, no connection to anything.
const crypto = require('node:crypto');
const fs = require('node:fs');
const net = require('node:net');

const MARKER = 'MARKER-not-for-the-app';
const UUID = /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i;
const id = (kind) => `${kind}_${crypto.randomBytes(17).toString('base64url').slice(0, 22)}`;
const stamp = (ms) => `${new Date(ms).toISOString().slice(0, 19)}Z`;
const sha = (x) => crypto.createHash('sha256').update(x).digest();
/** What his passkey signs: never the door's bytes themselves (examples.v1.json, `what_his_passkey_signs`). */
const signed = (purpose, raw) => sha(Buffer.concat([Buffer.from(`noevia/agents-door/${purpose}/v1\0`), raw]));
for (const row of require('./examples.v1.json').what_his_passkey_signs) {
  if (signed(row.for, Buffer.from(row.door, 'base64url')).toString('base64url') !== row.browser) throw new Error(`the made-up door signs something else for ${row.for}`);
}
const wait = (ms) => new Promise((r) => { setTimeout(r, ms); });
class Problem extends Error { constructor(code, more = {}) { super(code); this.line = { event: 'error', code, retry_after: null, ...more }; } }

const text = (most, least = 1) => (v) => typeof v === 'string' && v.length >= least && v.length <= most;
const is = (...choices) => (v) => choices.includes(v);
const whole = (low, high) => (v) => Number.isInteger(v) && v >= low && v <= high;
const plain = (v) => !!v && typeof v === 'object' && !Array.isArray(v);
const fits = (body, must, may = {}) => Object.entries(must).every(([k, good]) => k in body && good(body[k]))
  && Object.keys(body).every((k) => k in must || (k in may && may[k](body[k])));
const anId = text(64), aNoteId = (v) => typeof v === 'string' && /^[A-Za-z0-9_-]{1,64}$/.test(v), piece = text(4096, 0);
const credential = (v) => plain(v)
  && fits(v, { id: piece, rawId: piece, type: piece, response: plain }, { clientExtensionResults: plain, authenticatorAttachment: (x) => x === null || piece(x) })
  && fits(v.response, { clientDataJSON: piece, authenticatorData: piece, signature: piece }, { userHandle: (x) => x === null || piece(x) });
const which = { run: anId, request: anId, generation: whole(0, 2 ** 53) };
const pass = { pass: text(128) };
const SHAPES = {
  unlock: [[{ step: is('begin') }], [{ step: is('answer'), challenge_id: anId, credential }], [{ step: is('lock'), ...pass }]],
  send: [[{ message_id: (v) => typeof v === 'string' && UUID.test(v), text: (v) => typeof v === 'string' }, { ...pass, while: is('steer'), run: anId, chat: anId, files: (v) => Array.isArray(v) && v.length > 0 && v.length <= 10 && v.every(anId) && new Set(v).size === v.length }]],
  file: [[{ name: text(1024), size: whole(1, 2 ** 40), sha256: (v) => typeof v === 'string' && /^[0-9a-f]{64}$/.test(v), ...pass }]],
  drop: [[{ files: (v) => Array.isArray(v) && v.length > 0 && v.length <= 10 && v.every(anId), ...pass }]],
  stop: [[{ run: anId }, { ...pass, helpers: (v) => v === true }]],
  approval: [[{ step: is('answer'), choice: is('deny'), ...which }], [{ step: is('begin'), choice: is('once'), ...which }, pass],
    [{ step: is('answer'), choice: is('once'), challenge_id: anId, credential, ...which }, pass], [{ step: is('answer'), choice: is('once'), ...which }, pass]],
  history: [[{ limit: whole(1, 100) }, { before: anId, ...pass }], [{ limit: whole(1, 100), chat: anId }, pass]],
  chats: [[{}, pass]],
  new_chat: [[{}, pass]],
  open_chat: [[{ chat: anId }, pass]],
  answer: [[{ message_id: (v) => typeof v === 'string' && UUID.test(v) }, pass]],
  status: [[{}, pass]],
  picture: [[{ picture: anId, ...pass }]],
  choices: [[{}, pass]],
  choose: [[{ thinking: text(20) }, { chat: anId, ...pass }]],
  made: [[{ made: anId, ...pass }]],
  made_all: [[{ limit: whole(1, 50), ...pass }, { before: anId }]],
  add_key: [[{ step: is('ask'), key: (v) => plain(v) && fits(v, { id: (x) => typeof x === 'string' && /^[\w-]{1,1400}$/.test(x), public: (x) => typeof x === 'string' && /^[\w-]{1,4096}$/.test(x) }) }, { name: text(40, 0) }],
    [{ step: is('wait', 'drop'), ask: anId }], [{ step: is('begin'), ask: anId, number: (v) => typeof v === 'string' && /^[0-9]{6}$/.test(v) }, pass],
    [{ step: is('answer'), ask: anId, challenge_id: anId, credential }, pass], [{ step: is('refuse', 'noted'), ask: anId }, pass]],
  // Section 18: he can open her with a password where no passkey works, and sees what is open.
  password: [[{ step: is('open'), password: text(4096), device: (v) => typeof v === 'string' && /^[\w-]{16,64}$/.test(v), name: text(60, 0) }, { from: text(60, 0) }],
    [{ step: is('set'), password: text(4096), ...pass }], [{ step: is('remove'), ...pass }]],
  sessions: [[{ ...pass }], [{ step: is('close', 'not_me'), session: anId, ...pass }], [{ step: is('close_all', 'seen'), ...pass }],
    [{ step: is('seen'), sessions: (v) => Array.isArray(v) && v.length > 0 && v.length <= 50 && v.every(anId), ...pass }]], // names: only with `seenNames`, as her door has them together with `openings`
  seen: [[{ mark: (v) => typeof v === 'string' && /^\d{13}$/.test(v) }, { chat: anId, ...pass }]],
  notes: [[{}, { mark: aNoteId, ...pass }]],
  note: [[{ note: aNoteId }, pass]],
  things: [[{}, pass]],
  log: [[{}, { before: anId, ...pass }]],
  thing: [[{ thing: anId }, pass]],
  'thing-set': [[{ thing: anId, base: whole(1, 2 ** 53), set: plain }, pass]],
  'thing-back': [[{ thing: anId, base: whole(1, 2 ** 53) }, pass]],
};

/** The little of CBOR that a passkey needs: numbers, bytes, text, lists and maps. */
function cbor(bytes) {
  let at = 0;
  const take = (n) => { if (at + n > bytes.length) throw new Error('cut'); at += n; return bytes.subarray(at - n, at); };
  const one = () => {
    const [head] = take(1), kind = head >> 5, low = head & 31;
    if (low > 26) throw new Error('not read here');
    const n = low < 24 ? low : take(2 ** (low - 24)).reduce((sum, b) => sum * 256 + b, 0);
    if (kind === 0) return n;
    if (kind === 1) return -1 - n;
    if (kind === 2) return Buffer.from(take(n));
    if (kind === 3) return take(n).toString('utf8');
    if (kind === 4) return Array.from({ length: n }, one);
    if (kind === 5) return new Map(Array.from({ length: n }, () => [one(), one()]));
    throw new Error('not read here');
  };
  const value = one();
  return { value, rest: bytes.subarray(at) };
}
/** A public key as COSE. ES256, EdDSA or RS256 of at least 2048 bits; anything else is none. */
function keyOf(cose) {
  try {
    const { value: k, rest } = cbor(cose), part = (n) => k.get(n).toString('base64url');
    if (rest.length) return null;
    const kind = `${k.get(1)} ${k.get(3)}`;
    if (kind === '2 -7' && k.get(-1) === 1) return crypto.createPublicKey({ format: 'jwk', key: { kty: 'EC', crv: 'P-256', x: part(-2), y: part(-3) } });
    if (kind === '1 -8' && k.get(-1) === 6) return crypto.createPublicKey({ format: 'jwk', key: { kty: 'OKP', crv: 'Ed25519', x: part(-2) } });
    if (kind === '3 -257' && k.get(-1).length >= 256) return crypto.createPublicKey({ format: 'jwk', key: { kty: 'RSA', n: part(-1), e: part(-2) } });
  } catch { /* not a key */ }
  return null;
}
/** Signs that show nothing and can hide or turn what stands beside them. */
const plainName = (v) => (v ?? '').replace(/[\p{Cc}\p{Cf}\u2028\u2029]/gu, '').trim() || null;

/** A passkey that exists only while this door runs. */
function makePasskey() {
  const { privateKey, publicKey } = crypto.generateKeyPairSync('ec', { namedCurve: 'P-256' });
  const raw = crypto.randomBytes(16), name = raw.toString('base64url');
  const { x, y } = publicKey.export({ format: 'jwk' }), h = (v) => Buffer.from(v, 'hex');
  const cose = Buffer.concat([h('a5010203262001215820'), Buffer.from(x, 'base64url'), h('225820'), Buffer.from(y, 'base64url')]);
  return {
    id: name, publicKey, cose: cose.toString('base64url'), privateKey: privateKey.export({ type: 'pkcs8', format: 'der' }).toString('base64'),
    /** What a browser gives back when this passkey is made. */
    made(options, origin, { flags = 0x45, rpId = options.rp.id, type = 'webauthn.create' } = {}) {
      const said = Buffer.from(JSON.stringify({ type, challenge: options.challenge, origin, crossOrigin: false }));
      const data = Buffer.concat([sha(rpId), Buffer.from([flags, 0, 0, 0, 0]), Buffer.alloc(16), h('0010'), raw, cose]);
      const word = (t) => Buffer.concat([Buffer.from([0x60 + t.length]), Buffer.from(t)]);
      const whole = Buffer.concat([h('a3'), word('fmt'), word('none'), word('attStmt'), h('a0'), word('authData'), Buffer.from([0x58, data.length]), data]);
      return { id: name, rawId: name, type: 'public-key', response: { clientDataJSON: said.toString('base64url'), attestationObject: whole.toString('base64url') } };
    },
    touch(options, origin, { flags = 0x05 } = {}) {
      const said = Buffer.from(JSON.stringify({ type: 'webauthn.get', challenge: options.challenge, origin, crossOrigin: false }));
      const data = Buffer.concat([sha(options.rpId), Buffer.from([flags, 0, 0, 0, 0])]);
      const signature = crypto.sign('sha256', Buffer.concat([data, sha(said)]), privateKey);
      return { id: name, rawId: name, type: 'public-key', clientExtensionResults: {}, authenticatorAttachment: 'platform',
        response: { clientDataJSON: said.toString('base64url'), authenticatorData: data.toString('base64url'), signature: signature.toString('base64url'), userHandle: null } };
    },
  };
}

const PIECE = 262144;
/** What her door shows, told by the first bytes. */
const kindOf = (b) => (b.subarray(0, 8).equals(Buffer.from('89504e470d0a1a0a', 'hex')) ? 'image/png' : b.subarray(0, 3).equals(Buffer.from('ffd8ff', 'hex')) ? 'image/jpeg' : /^GIF8[79]a/.test(b.toString('latin1', 0, 6)) ? 'image/gif' : /^RIFF[^]{4}WEBP/.test(b.toString('latin1', 0, 12)) ? 'image/webp' : null);
/** The largest file she can give him. */
const MADE = 5 * 1024 * 1024;
/** What is in a file she made: by its first bytes, and only among kinds of text by its name (section 16 of the format). */
const madeType = (b, name) => {
  if (kindOf(b)) return kindOf(b);
  if (b.subarray(0, 5).toString('latin1') === '%PDF-') return 'application/pdf';
  let words;
  try { words = new TextDecoder('utf-8', { fatal: true }).decode(b); } catch { return 'application/octet-stream'; }
  if (words.includes('\0')) return 'application/octet-stream';
  const ending = (/\.([^.]+)$/.exec(name) || [])[1]?.toLowerCase(), markup = words.trimStart().startsWith('<');
  if (markup && ending === 'svg') return 'image/svg+xml';
  if (markup && (ending === 'html' || ending === 'htm')) return 'text/html';
  return ending === 'md' || ending === 'markdown' ? 'text/markdown' : 'text/plain';
};
/** What she gives him for `#files`: one of each kind that is treated differently. */
const FILES = () => [
  { name: 'plan.md', data: '# Balcony\n\n- Water the lemon tree\n- Buy soil\n' }, { name: 'counter.html', data: '<!doctype html><h1 style="color:#c81e1e">Lemons: 7</h1><p>One more, please.</p>' },
  { name: 'lemon.svg', data: '<svg viewBox="0 0 120 80"><rect width="120" height="80" fill="#241830"/><ellipse cx="58" cy="40" rx="34" ry="22" fill="#ffd428"/></svg>' }, { name: 'plan.pdf', data: '%PDF-1.7\nmade up\n' },
  { name: 'seeds.bin', data: Buffer.from([0, 1, 2, 255]) },
];
/** A picture of hers: a lemon on a dark table, 48 by 32, made here pixel by pixel so that nothing has to be stored. */
const LEMON = (() => {
  const w = 48, h = 32, raw = Buffer.alloc((w * 3 + 1) * h);
  for (let y = 0; y < h; y += 1) for (let x = 0; x < w; x += 1) {
    const inside = ((x - 24) / 15) ** 2 + ((y - 16) / 10) ** 2 < 1, tip = ((x - 40) / 3) ** 2 + ((y - 16) / 2.5) ** 2 < 1;
    raw.set(inside || tip ? [255, 216 - Math.abs(y - 13) * 4, 40] : [38, 24 + y, 44], y * (w * 3 + 1) + 1 + x * 3);
  }
  const zlib = require('node:zlib'), chunk = (name, data) => { const body = Buffer.concat([Buffer.from(name), data]), len = Buffer.alloc(4), sum = Buffer.alloc(4); len.writeUInt32BE(data.length); sum.writeUInt32BE(zlib.crc32(body)); return Buffer.concat([len, body, sum]); };
  const head = Buffer.alloc(13); head.writeUInt32BE(w, 0); head.writeUInt32BE(h, 4); head.set([8, 2, 0, 0, 0], 8);
  return Buffer.concat([Buffer.from('89504e470d0a1a0a', 'hex'), chunk('IHDR', head), chunk('IDAT', zlib.deflateSync(raw)), chunk('IEND', Buffer.alloc(0))]);
})();
const COMMAND = 'rm -rf /tmp/made-up-folder';
/** Looks finished at the top; what matters is at its end. */
const LONG = `echo "tidy up"${'\n'.repeat(160)}rm -rf /tmp/made-up-folder/photos`;
const FOREIGN = '<img src=x onerror="window.__bad=1"><script>window.__bad=1</script>\n\n![away](https://elsewhere.invalid/p.png?q=secret) and [a link](javascript:window.__bad=1)\n\n**Bold** and `code`.';
const HOSTILE_THING_LINE = '<script>window.__bad=1</script> https://elsewhere.invalid [x](https://elsewhere.invalid) <img src=x onerror="window.__bad=1">';
const thingId = () => `h_${crypto.randomBytes(8).toString('base64url').slice(0, 10)}`;
const DISALLOWED_THING_CHAR = /[\u0000-\u001f\u007f-\u009f\u00ad\u061c\u180e\u200b\u200c\u200e\u200f\u2028-\u202e\u2060-\u206f\ufeff\ufff9-\ufffb\u{e0000}-\u{e007f}]/u;
const oneLine = (v, most) => typeof v === 'string' && !/^[\s\u200d\ufe0f]*$/.test(v) && [...v].length <= most && !DISALLOWED_THING_CHAR.test(v);
const diffLists = (prevValues, nextValues) => {
  const added = [], removed = [], ticked = [], unticked = [];
  for (const name of new Set([...Object.keys(prevValues || {}), ...Object.keys(nextValues || {})])) {
    const a = Array.isArray(prevValues?.[name]) ? prevValues[name] : [];
    const b = Array.isArray(nextValues?.[name]) ? nextValues[name] : [];
    // Prefix match first so in-place tick/untick is always exact even with duplicate texts.
    const usedA = new Set(), usedB = new Set();
    const common = Math.min(a.length, b.length);
    for (let i = 0; i < common; i += 1) {
      if (a[i].text === b[i].text) {
        usedA.add(i); usedB.add(i);
        if (!a[i].done && b[i].done) ticked.push(b[i].text);
        else if (a[i].done && !b[i].done) unticked.push(b[i].text);
      }
    }
    for (let i = 0; i < a.length; i += 1) {
      if (usedA.has(i)) continue;
      const match = b.findIndex((x, j) => !usedB.has(j) && x.text === a[i].text);
      if (match >= 0) {
        usedA.add(i); usedB.add(match);
        if (!a[i].done && b[match].done) ticked.push(b[match].text);
        else if (a[i].done && !b[match].done) unticked.push(b[match].text);
      } else { removed.push(a[i].text); }
    }
    for (let j = 0; j < b.length; j += 1) if (!usedB.has(j)) added.push(b[j].text);
  }
  return { added, removed, ticked, unticked };
};

/** Made-up notebook for section 12 tests and screenshots. No real notes. */
function defaultNotebook() {
  const entries = [
    { id: '0b7d4e1f22aa', title: 'Balcony', kind: null, line: null, changed: '2026-08-01T08:00:00Z', links: ['5f0c2a9b71de', '1a2b3c4d5e6f'], replaced_by: null,
      text: '- Narrow south-facing ledge with warm terracotta tiles.\n- Holds the [[Lemon tree|lemon tree]] and [[Herbs]].\n  about:: [[Window light]]\n' },
    { id: '7a8b9c0d1e2f', title: 'Drip timer', kind: 'system', line: 'Simple battery valve on the terrace tap.', changed: '2026-11-05T09:15:00Z', links: ['2b3c4d5e6f7a'], replaced_by: null,
      text: '- Set to six minutes at dawn.\n  source:: [[Watering routine]]\n- Battery lasts from April to October.\n' },
    { id: '1a2b3c4d5e6f', title: 'Herbs', kind: 'project', line: 'Basil, rosemary, and thyme along the south rail.', changed: '2026-12-12T11:30:00Z', links: ['0b7d4e1f22aa', '2b3c4d5e6f7a', '5e6f7a8b9c0d'], replaced_by: null,
      text: '- Planted fresh basil seedlings in May.\n  about:: [[Balcony]]\n- Rosemary likes [[Window light#afternoon]] and dry roots.\n- Follows the [[Watering routine]].\n' },
    { id: '5f0c2a9b71de', title: 'Lemon tree', kind: 'thing', line: 'Moved into the blue pot, with fresh soil.', changed: '2026-12-20T17:03:00Z', links: ['0b7d4e1f22aa', '2b3c4d5e6f7a', 'cf3a4b5c6d7e'], replaced_by: null,
      text: '- Moved into the blue pot, with fresh soil. See [[Balcony]].\n  noted:: [[Dec 20th, 2026]]\n- Prefers collected rainwater (secret-body-only-word).\n  because:: Tap water leaves pale salt marks.\n- ~~Stands in the red pot.~~\n  noted:: [[Dec 3rd, 2026]]\n  replaced:: [[Dec 20th, 2026]]\n- Formerly in [[Old pot]]. Follow [[Watering routine]].\n' },
    { id: 'cf3a4b5c6d7e', title: 'Old pot', kind: 'thing', line: 'Red clay pot that cracked during winter.', changed: '2026-12-03T16:40:00Z', links: ['5f0c2a9b71de'], replaced_by: null,
      text: '- Held the [[Lemon tree]] before the blue pot.\n- Cracked after a sudden frost night.\n' },
    { id: '3c4d5e6f7a8b', title: 'Old watering plan', kind: 'decision', line: 'Water every day regardless of soil.', changed: '2026-06-14T07:20:00Z', links: ['5f0c2a9b71de'], replaced_by: '2b3c4d5e6f7a',
      text: '- ~~Water the [[Lemon tree]] every morning.~~\n  replaced:: [[Watering routine]]\n' },
    { id: '8b9c0d1e2f3a', title: 'Plant book', kind: 'source', line: 'Short handbook on potted citrus care.', changed: '2026-09-18T19:00:00Z', links: ['5f0c2a9b71de'], replaced_by: null,
      text: '- Useful chapter on overwintering a [[Lemon tree]].\n' },
    { id: '6f7a8b9c0d1e', title: 'Quiet mornings', kind: 'preference', line: 'Keep reminders gentle before nine o’clock.', changed: '2026-10-02T08:10:00Z', links: ['2b3c4d5e6f7a'], replaced_by: null,
      text: '- Check the [[Watering routine]] after coffee.\n' },
    { id: '4d5e6f7a8b9c', title: 'Sam', kind: 'person', line: 'Neighbour who lent the watering can last spring.', changed: '2026-05-22T18:05:00Z', links: ['0b7d4e1f22aa'], replaced_by: null,
      text: '- Kindly watered the [[Balcony]] during the trip in July.\n' },
    { id: 'be2f3a4b5c6d', title: 'Soil drainage', kind: 'lesson', line: 'Clay pebbles stopped root rot after the wet autumn.', changed: '2026-11-28T13:50:00Z', links: ['5f0c2a9b71de', 'cf3a4b5c6d7e'], replaced_by: null,
      text: '- Added a layer of clay pebbles beneath the [[Lemon tree]].\n- Learned after losing herbs in [[Old pot]].\n' },
    { id: 'ad1e2f3a4b5c', title: 'Terrace bench', kind: 'idea', line: 'Cedar bench with hidden storage for soil bags.', changed: '2026-10-30T20:12:00Z', links: ['0b7d4e1f22aa'], replaced_by: null,
      text: '- Could fit along the west wall of the [[Balcony]].\n' },
    { id: '2b3c4d5e6f7a', title: 'Watering routine', kind: 'decision', line: 'Twice a week in summer, once every ten days in winter.', changed: '2026-12-18T10:00:00Z', links: ['5f0c2a9b71de', '1a2b3c4d5e6f', '3c4d5e6f7a8b'], replaced_by: null,
      text: '- Water [[Lemon tree]] and [[Herbs]] deeply when the top inch is dry.\n- Replaces [[Old watering plan]].\n  noted:: [[Dec 18th, 2026]]\n' },
    { id: '5e6f7a8b9c0d', title: 'Window light', kind: 'concept', line: 'South-facing glass gives six hours of direct sun.', changed: '2026-07-11T14:25:00Z', links: ['0b7d4e1f22aa', '1a2b3c4d5e6f'], replaced_by: null,
      text: '- Afternoon light reaches the [[Balcony]] and keeps [[Herbs]] compact.\n' },
    { id: '9c0d1e2f3a4b', title: 'Winter shelter', kind: 'question', line: 'Should the pot move indoors before frost?', changed: '2026-12-22T21:15:00Z', links: ['5f0c2a9b71de', '0b7d4e1f22aa'], replaced_by: null,
      text: '- Check forecast nights below 2 C for the [[Lemon tree]] on the [[Balcony]].\n' },
  ];
  const list = entries.map(({ text: _, ...meta }) => meta).sort((a, b) => a.title.localeCompare(b.title));
  const texts = new Map(entries.map((e) => [e.id, { title: e.title, text: e.text, cut: false }]));
  return { list, texts };
}

function noteMark(list, leftOut) {
  return `n_${sha(JSON.stringify([list, leftOut])).toString('base64url').slice(0, 22)}`;
}

/** As her door does it (activity.py, `_left_out` and `_untimed`). */
function hiding(all) {
  const gone = new Set(), at = (e) => Date.parse(e.at) / 1000;
  for (let e of all.filter((x) => x.kind === 'private')) while (e && !gone.has(e.entry)) { gone.add(e.entry); const { of } = e; e = all.find((x) => x.entry === of); }
  const entries = all.filter((e) => !gone.has(e.entry)).map((e) => ({ ...e })), begins = entries.map(at);
  for (const hole of all.filter((e) => gone.has(e.entry))) {
    const ends = hole.open ? Infinity : at(hole) + (hole.seconds ?? 0), before = Math.max(-Infinity, ...begins.filter((t) => t <= at(hole))), after = Math.min(Infinity, ...begins.filter((t) => t >= ends));
    for (const e of entries) if ('seconds' in e && at(e) <= after && at(e) + e.seconds >= before) delete e.seconds;
  }
  return { entries, kinds: ['heartbeat', 'chat', 'helper', 'job'] };
}

function makeDoor({ rpId = 'app.example', origins = ['https://app.example'], challengeMs = 120000, approvalMs = 300000, pauseMs = 30000, passwordMs = 4 * 3600000, askingMs = 300000, lockMs = 900000, stepMs = 40, aliveMs = 15000 } = {}) {
  const key = makePasskey();
  const nb = defaultNotebook();
  const door = { key, rpId, origins, novie: 'awake', wakes: null, heard: [], kept: [], passes: new Map(), away: false, touches: 0, left: 0, helped: 0, dropped: [], added: [], attach: [],
    notes: nb.list, noteTexts: nb.texts, notebook: 'ok', leftOut: 0, laidOverride: undefined, thinking: 'low', levels: ['off', 'low', 'high'], choice: 0, checks: true };
  /** His talks on this page; `diary` is one of his Diary, which is in no list and can't be opened. What belongs to the open one, `door` has under its own name. */
  const aTalk = ({ chat = id('t'), began = null, history = [], diary = false } = {}) => ({ chat, began, history, diary, begun: null, seenTo: '0000000000000' });
  const talks = [aTalk()];
  let present = talks[0];
  for (const k of ['chat', 'history', 'begun', 'seenTo']) Object.defineProperty(door, k, { enumerable: true, get: () => present[k], set: (v) => { present[k] = v; } });
  const listed = (chat) => { const it = talks.find((x) => x.chat === chat && !x.diary); if (!it) throw new Problem('not_found'); return it; };
  const notBusy = () => { if (runs.size || door.kept.length) throw new Problem('busy'); };
  const toTalk = (it) => { if (it !== present) { present = it; door.thinking = 'low'; } return [{ event: 'chat', chat: door.falsely?.chat ?? it.chat, began: it.began }]; };
  const challenges = new Map(), runs = new Map(), messages = new Map(), pages = new Map();
  /** Files she made: they stay over a restart. */
  const mades = new Map();
  /** All of them in one list, the newest first, each with the talk it was given in. */
  const madeAll = [];
  const files = new Map(), pictures = new Map(), things = new Map(), rawThings = new Map();
  let hadThings = false;
  const clone = (x) => JSON.parse(JSON.stringify(x));
  const show = (bytes) => { const picture = `p_${sha(bytes).toString('base64url').slice(0, 22)}`; pictures.set(picture, bytes); return { picture, type: kindOf(bytes), size: bytes.length }; };
  /** She gives him a file. `says` is what a door that isn't hers any more would say of it. */
  const attach = ({ name, data, base64, fill, says }) => {
    const bytes = fill ? Buffer.alloc(fill, 'a') : Buffer.isBuffer(data) ? data : Buffer.from(base64 ?? data ?? '', base64 ? 'base64' : 'utf8');
    const made = `a_${Array.from(crypto.randomBytes(10), (b) => 'abcdefghijklmnopqrstuvwxyz0123456789'[b % 36]).join('')}`;
    if (bytes.length > MADE && !says) throw new Error('she is told that it is too large');
    mades.set(made, bytes);
    return { made, name, type: madeType(bytes, name), size: bytes.length, ...says };
  };
  const createThing = ({ id: givenId, title, parts, values, by = 'her', at = stamp(Date.now()) }) => {
    const tid = givenId || thingId();
    const look = { title, parts: parts ?? [{ kind: 'list', name: 'items' }] };
    const snap = { thing: tid, rev: 1, look: clone(look), values: clone(values), by, at, back: false, last: diffLists({}, values) };
    things.set(tid, { id: tid, versions: [snap] });
    hadThings = true;
    return snap;
  };
  const updateThing = (tid, { look, values, by = 'her', at = stamp(Date.now()) }) => {
    const entry = things.get(tid);
    if (!entry) return null;
    const prev = entry.versions[entry.versions.length - 1];
    const nextLook = clone(look ?? prev.look), nextValues = clone(values ?? prev.values);
    const snap = { thing: tid, rev: prev.rev + 1, look: nextLook, values: nextValues, by, at, back: true, last: diffLists(prev.values, nextValues) };
    entry.versions.push(snap);
    if (entry.versions.length > 500) entry.versions.splice(0, entry.versions.length - 500);
    return snap;
  };
  const openRefs = (refs) => (refs || []).filter((r) => things.has(r.thing) || rawThings.has(r.thing)).slice(0, 4);
  let refused = 0;
  let news = 0;
  /** Adding a key: the one request that waits, how it ended for those that asked, the wrong numbers and until when adding is locked. */
  let asking = null, wrong = [], shut = 0;
  const MOST = 8, TRIES = 3;
  const request = () => { if (asking && asking.until <= Date.now()) asking = null; return asking; };
  const allKeys = () => [{ id: key.id, publicKey: key.publicKey }, ...door.added];
  const notShut = () => { if (shut > Date.now()) throw new Problem('too_many', { retry_after: Math.ceil((shut - Date.now()) / 1000) }); };
  /** The password: only a salted hash of it is kept. `misses` in a row, until when it isn't looked at, and the devices that have opened her with it. */
  let secret = null, misses = 0, paused = 0, signins = 0;
  const known = new Set(), opened = new Map();
  const hashOf = (word, salt) => crypto.scryptSync(word, salt, 32, { N: 1024 });
  /** A new pass: what it was made with and what the list says of it. `opened` goes by the same fingerprint as `door.passes`. */
  const newPass = (how, more = {}) => {
    const pass = `p_${crypto.randomBytes(32).toString('base64url')}`, print = sha(pass).toString('hex'), now = Date.now(), at = now + (how === 'password' ? passwordMs : 12 * 3600000);
    door.passes.set(print, at);
    opened.set(print, { session: id('s'), with: how, until: at, opened: now, last: now, name: null, from: null, new: false, ...more });
    if (how === 'password') record(opened.get(print));
    return { event: 'unlocked', pass, until: stamp(at), ...(lacks('password') ? {} : { with: how, session: opened.get(print).session }) };
  };
  const printOf = (body) => sha(body.pass || '').toString('hex');
  const withPassword = (body) => opened.get(printOf(body))?.with === 'password';
  const needTouch = (body) => { if (withPassword(body)) throw new Problem('need_passkey'); };
  /** Every opening with the password, oldest first, kept past its end (only told with `seenNames`), and how many had to go unanswered. */
  let records = [], droppedOnes = 0, everOpened = 0;
  const record = (s) => {
    everOpened += 1;
    records.push({ session: s.session, opened: s.opened, until: s.until, ended: null, how: null, said: null, name: s.name, from: s.from, new: s.new });
    while (records.length > (door.keepsOpenings ?? 100)) { let at = records.slice(0, -1).findIndex((o) => o.said); if (at < 0) { at = 0; droppedOnes += 1; } records.splice(at, 1); }
  };
  const ends = (s, how) => { const o = records.find((x) => x.session === s.session); if (o && !o.ended && Date.now() < o.until) { o.ended = Date.now(); o.how = how; } };
  const openings = () => ({ openings_dropped: droppedOnes, openings: [...records].reverse().map((o) => { const over = !o.ended && o.until <= Date.now(); return { session: o.session, opened: stamp(o.opened), ended: over ? stamp(o.until) : o.ended && stamp(o.ended), how: over ? 'time' : o.how, said: o.said, name: o.name, from: o.from, new: o.new }; }) });
  const shutAll = (which, how = () => 'closed') => { for (const [print, s] of opened) if (which(s)) { ends(s, how(s)); opened.delete(print); door.passes.delete(print); } };
  /** What a password is too weak for. The house's own words with little else are among the usual ones. */
  const weakness = (word) => {
    const signs = [...word].length, low = word.toLowerCase();
    if (signs < 12) return 'short';
    if (signs > 200) return 'long';
    if (/^(.{1,4})\1+$/s.test(low) || /^(0123456789|1234567890|abcdefghijkl|qwertyuiop)/.test(low) || low.replace(/novie|noevia|password|passwort|[\d\W_]/g, '').length < 3) return 'common';
    return null;
  };
  /** `older`: 'keys' is the last one before `add_key`, and has all the rest; true is a door from before steps and reasons, 'days' the one that was installed first (novie 8c27f1d6), 'waiting' one that lists what waits
   *  and can't be told anything in the middle of an answer, 'steer' one before files and began, 'silent' the last one before she could write first,
   *  'notes' the one before section 12, 'notes_no_names' a notes door without `names` map,
   *  'unmarked' the last one that doesn't know whose line in a list is whose, and has all the rest,
   *  'choices' one that only can't say how much she thinks, 'chats' one with a single talk, 'made' the
   *  last one before the files she makes, 'password' the last one before section 18, both with all the rest too. */
  const lacks = (what) => {
    if (what === 'notes') return !!door.older && !['notes_no_names', 'choices', 'chats'].includes(door.older);
    if (what === 'choices') return !!door.older && !['notes_no_names', 'chats'].includes(door.older);
    if (what === 'chats') return !!door.older && !['notes_no_names', 'choices'].includes(door.older);
    const older = ['notes_no_names', 'choices', 'chats'].includes(door.older) ? null : door.older;
    if (what === 'own') return !!older || !!door.noOwn;
    if (what === 'made_all') return !!older || !!door.noMadeAll;
    if (what === 'here_step') return !!older || !!door.noStep;
    if (what === 'password') return !!older;
    if (what === 'made') return !!older && older !== 'password';
    if (what === 'whose') return !!older && !['made', 'password'].includes(older);
    if (what === 'keys') return !!older && !['unmarked', 'made', 'password'].includes(older);
    const base = ['keys', 'unmarked', 'made', 'password', 'notes'].includes(older) ? null : older;
    return base === true || (what === 'began' && !!base) || (what === 'files' && (base === 'days' || base === 'steer' || !!door.noFiles)) || (base === 'waiting' && what === 'steer') || (base === 'days' && what !== 'steps' && what !== 'days');
  };
  /** Where she is in the answer she writes, for `status`: only the kind, `thinking` between two steps. Nothing before she has begun, while she waits for him, and for his Diary. */
  const stepOf = (run) => (!run.begun || run.approval ? null : run.step);
  const named = (f) => ({ file: f.id, name: f.name, size: f.size });
  const waits = (r, why) => ({ run: r.id, message_id: r.message_id, since: r.since, why, text: r.his.slice(0, 4096), cut: r.his.length > 4096, ...(lacks('files') ? {} : { files: r.files.map(named) }) });
  /** She reads one message after the other, in the order they came. */
  let turn = Promise.resolve();

  const until = (body) => { const at = door.passes.get(printOf(body)); if (!(at > Date.now())) return null; const s = opened.get(printOf(body)); if (s) s.last = Date.now(); return at; };
  const needPass = (body) => { if (!until(body)) throw new Problem('locked'); };
  const challenge = (purpose, bound) => {
    if (refused >= 10) throw new Problem('too_many', { retry_after: 600 });
    const raw = sha(JSON.stringify(['made-up-door', 1, purpose, crypto.randomBytes(32).toString('hex'), bound]));
    const name = id('c');
    challenges.set(name, { raw, purpose, bound: JSON.stringify(bound), until: Date.now() + challengeMs });
    // `falsely` is what a door that is not hers any more would send instead.
    return { event: 'challenge', challenge_id: name, for: door.falsely?.for ?? purpose, options: { challenge: raw.toString('base64url'), rpId, allowCredentials: allKeys().map((k) => ({ type: 'public-key', id: k.id })), userVerification: 'required', timeout: challengeMs, ...door.falsely?.options }, expires: stamp(Date.now() + challengeMs) };
  };
  const touched = (body, purpose, bound) => {
    if (refused >= 10) throw new Problem('too_many', { retry_after: 600 });
    const kept = challenges.get(body.challenge_id);
    challenges.delete(body.challenge_id);
    if (!kept || kept.until <= Date.now()) throw new Problem('challenge_over');
    let good = false;
    try {
      const c = body.credential, its = allKeys().find((k) => k.id === c.id), said = Buffer.from(c.response.clientDataJSON, 'base64url'), client = JSON.parse(said);
      const data = Buffer.from(c.response.authenticatorData, 'base64url');
      good = kept.purpose === purpose && kept.bound === JSON.stringify(bound) && !!its && client.type === 'webauthn.get'
        && client.challenge === signed(purpose, kept.raw).toString('base64url') && origins.includes(client.origin) && data.subarray(0, 32).equals(sha(rpId)) && (data[32] & 5) === 5
        && crypto.verify(its.publicKey.asymmetricKeyType === 'ed25519' ? null : 'sha256', Buffer.concat([data, sha(said)]), its.publicKey, Buffer.from(c.response.signature, 'base64url'));
    } catch { good = false; }
    if (!good) { refused += 1; throw new Problem('touch_refused'); }
    door.touches += 1;
  };
  const card = (run) => { const a = run.approval; return a && { run: run.id, request: a.request, generation: a.generation, command: a.command, reason: a.reason, choices: a.choices, expires: stamp(a.until) }; };
  /** A run belongs to one talk: his open one (no `own`), or that of one task. Asked for in another, it isn't there. */
  const aRun = (name, own) => { const run = runs.get(name); if (!run || run.own !== (own ?? null)) throw new Problem('not_found'); return run; };
  /** The talks of tasks, by the app's key. `touched`: she has looked into the Diary in it. `became`: what came of each message. */
  const owns = new Map(), became = new Map();
  const talkOf = (own) => { if (!own) return door; if (!owns.has(own)) owns.set(own, { history: [], touched: false }); return owns.get(own); };

  /** Her side of one message. `say` reaches whoever still listens; she goes on without anybody. */
  async function play(run, his) {
    /** The talk he wrote it in: what comes late belongs there, whichever is open by then. */
    const here = present, talk = run.own ? talkOf(run.own) : here, ends = (state, more = {}) => became.set(run.message_id, { own: run.own, state, run: run.id, ...more });
    ends('waiting', { why: 'behind' });
    // Her first sign in this answer, and the first after a sleep: from then on `status` says since when she is at it.
    const say = (event, fields = {}) => { if (event === 'asleep') run.began = null; else if (['text', 'aside', 'step', 'tool', 'approval'].includes(event)) run.began ??= Date.now(); run.tell({ event, ...fields }); };
    const has = (word) => his.includes(`#${word}`);
    const words = async (all, ms = stepMs) => { for (const w of all.match(/\S+\s*/g) || []) { if (run.stopped) return false; run.said += w; say('text', { add: w }); await wait(ms); } return true; };
    const ask = async (command, reason, choices = ['once', 'deny']) => {
      const a = run.approval = { request: id('a'), generation: 7, command, reason, choices, until: Date.now() + approvalMs };
      const answer = new Promise((r) => { a.answer = r; });
      const late = setTimeout(() => a.answer('expired'), approvalMs);
      say('approval', card(run));
      const result = await answer;
      clearTimeout(late);
      run.approval = null;
      say('approval_over', { request: a.request, result });
      return result;
    };
    const began = Date.now();
    let steps = 0;
    /** One thing she does, as both forms of it: `tool`, which goes some day, and `step`. */
    const uses = async (name, kind, title, detail, ms = stepMs * 10) => {
      const step = { step: id('s'), kind, title, detail, since: Date.now() };
      steps += 1;
      say('tool', { name, state: 'started' }); say('step', { ...step, state: 'started' });
      run.step = kind === 'diary' ? null : kind;
      run.isAt('step');
      for (const end = Date.now() + ms; Date.now() < end && !run.stopped;) await wait(stepMs);
      say('tool', { name, state: 'completed' }); say('step', { ...step, state: 'done' });
      run.step = 'thinking';
      // What he has told her meanwhile she reads now, one after the other: a message of its own, after the step.
      const h = run.hints.shift();
      if (h) { run.read.push(h.text); talk.history.push({ message: id('m'), at: stamp(Date.now()), who: 'him', text: h.text, cut: false, pictures: 0 }); h.out({ event: 'read' }); h.out({ event: 'end' }); h.done(); }
      run.isAt('thought');
    };
    // `yesMs`: so long she has it before she says so.
    if (door.yesMs) await wait(door.yesMs);
    say(run.late || (!run.own && [...runs.values()].some((r) => r.own)) ? 'queued' : 'accepted', { run: run.id });
    const before = turn;
    let next = () => {};
    turn = new Promise((r) => { next = r; });
    if (has('silent')) next();
    await Promise.race([before, run.left]);
    if (run.stopped) { // taken back before she read it: she never has
      runs.delete(run.id); ends('taken_back');
      say('reply', { run: run.id, result: 'stopped', code: null, text: '', cut: false, pictures: 0, steps: 0, seconds: 0 });
      run.end();
      void before.then(next);
      return;
    }
    run.begun = !has('asleep');
    const hisLaid = !run.own && /lemon/i.test(his) && !lacks('notes') && door.notebook === 'ok' ? ['5f0c2a9b71de', '0b7d4e1f22aa'] : undefined;
    ends(has('asleep') ? 'waiting' : 'running', has('asleep') ? { why: 'asleep' } : {});
    talk.history.push({ message: id('m'), at: stamp(Date.now()), who: 'him', text: his, cut: false, pictures: run.shown.length, files: run.names, shown: run.shown, ...(run.own ? { message_id: run.message_id } : {}), ...(hisLaid ? { laid: hisLaid } : {}) });
    if (has('notes')) talk.history.push({ message: id('m'), at: stamp(Date.now()), who: 'novie', text: 'Let me look first.', cut: false, pictures: 0, note: true });
    door.seenTo = String(Date.now()); // his own message says that he has seen what she began before it
    if (has('asleep')) { say('asleep', { until: stamp(door.wakes ?? Date.now() + 3600000) }); await wait(stepMs * 20); while (has('night') && !run.stopped && door.novie === 'asleep') await wait(stepMs); run.begun = true; }
    if (has('cut')) run.hangUp();
    if (has('silent')) { run.listening = false; run.quiet = true; await wait(3600000); }
    if (has('newer')) say('mood', { colour: 'green', text: MARKER });
    if (has('extra')) { say('session_meta', { text: MARKER }); say('tool', { name: 'terminal', state: 'started', args: MARKER, preview: MARKER, output: MARKER }); say('text', { add: 'Hm. ', messages: [MARKER] }); }
    if (has('tool')) { say('aside', { text: 'Let me look that up.' }); await uses('memory', 'memory', 'Remembering', null); }
    if (has('thinks')) await wait(stepMs * 25); // one long thought, and then the steps
    if (has('steps')) for (let i = 0; i < 6 && !run.stopped; i += 1) await uses('search_files', 'searching', 'Searching', `folder ${i + 1}`);
    if (has('tillstop')) await uses('terminal', 'terminal', 'Running a program', null, 60000); // until he stops it
    if (has('search')) await uses('search_files', 'searching', 'Searching', his.slice(0, 60)); // his own words: they may pass, and stay nowhere
    if (has('badstep')) { say('step', { step: 'no id!', kind: 7, title: MARKER }); say('step', { step: id('s'), kind: 'juggling', title: 'Juggling \u202e\nwith three balls', detail: 'x'.repeat(5000), since: Date.now(), state: 'started', output: MARKER }); say('step', { state: 'done' }); }
    if (has('dozes')) { await words('Let me think. '); say('asleep', { until: stamp(door.wakes ?? Date.now() + 3600000) }); await wait(stepMs * 40); }
    // `set({ says: [{ steps: [[kind, title, detail]], text }] })`: her next answers, word for word. `#asks` ends with a question for the app's tasks, once.
    const told = /^\[Noevia task /.test(his) ? door.says?.shift() : null;
    for (const [kind, title, detail] of told?.steps ?? []) if (!run.stopped) await uses(kind, kind, title, detail ?? null, told.ms);
    let answer = 'All good here. Nothing on fire, nothing waiting on you. What\u2019s up with you?';
    let result = 'completed', code = null;
    if (/lemon/i.test(his)) answer = 'Bertha, of course.';
    if (has('diary')) { talk.touched = true; if (!has('diary-unseen')) await uses('diary', 'diary', 'Diary', null); }
    if (has('asks')) answer = 'I can do that two ways.\n\nTASK-QUESTION: Which one do you want?\n- The short one\n- The long one';
    if (has('badask')) answer = 'TASK-QUESTION: Which one?\n- a\nand then more words';
    if (told) answer = told.text;
    if (run.read.length) answer = `Thanks, that helped: ${run.read.join(' ')}`;
    if (has('foreign')) answer = FOREIGN;
    if (has('slow')) answer = Array.from({ length: 400 }, (_, i) => `word${i + 1}`).join(' ');
    if (has('fail')) { answer = told ? told.text : 'I was about to say'; result = 'failed'; code = (/#fail-([a-z_]+)/.exec(his) || [])[1] || 'failed'; if (/#fail-\S+ #quiet/.test(his)) answer = ''; }
    if (has('command') || has('long') || has('unreadable')) {
      await words('I want to clear out a folder. ');
      const said = await ask(has('long') ? LONG : has('unreadable') ? '' : COMMAND, 'deletes a folder with everything in it', has('unreadable') ? ['deny'] : undefined);
      if (said === 'once' && has('holds')) await uses('terminal', 'terminal', 'Running a program', null, 20000); // it runs until he stops it
      answer = said === 'once' ? 'Done. The folder is gone.' : 'Fine, I left it alone.';
    }
    if (has('list-hostile')) answer = 'Here is a list with unusual words.';
    else if (has('list-update')) answer = 'Ticked on your side, I see it. I added the roof felt, 5 m is enough for 2 x 2 m.';
    else if (has('list')) answer = 'Here it is. I put in what we need first. Change whatever you like.';
    if (!(await words(answer)) || run.stopped) result = 'stopped';
    const all = run.said.trim();
    const drawn = has('draw') && result === 'completed' ? (has('many') ? Array.from({ length: 9 }, (_, i) => show(Buffer.concat([LEMON, Buffer.from([i])]))) : [show(LEMON)]) : [];
    const madeThings = [];
    if (result === 'completed' && !lacks('things')) {
      if (has('list-hostile')) {
        const snap = createThing({
          title: HOSTILE_THING_LINE.slice(0, 120),
          parts: [{ kind: 'list', name: 'items', label: HOSTILE_THING_LINE.slice(0, 120) }],
          values: { items: [{ text: HOSTILE_THING_LINE, done: false }] },
        });
        madeThings.push({ thing: snap.thing, title: snap.look.title });
      } else if (has('list-whose') && !lacks('whose')) {
        const snap = createThing({
          title: 'Garden shed',
          values: {
            items: [
              { text: 'Measure the floor', done: true },
              { text: 'Pick the color of the door', done: false, whose: 'him' },
              { text: 'Look up when the paint is dry', done: false, whose: 'her' },
              { text: 'Four posts', done: false },
            ],
          },
        });
        madeThings.push({ thing: snap.thing, title: snap.look.title });
      } else if (has('list-update') && things.size > 0) {
        const entry = [...things.values()].at(-1);
        const prev = entry.versions[entry.versions.length - 1];
        const nextItems = [...(prev.values.items || []), { text: 'Roof felt, 5 m', done: false }];
        const snap = updateThing(entry.id, { values: { ...prev.values, items: nextItems }, by: 'her' });
        madeThings.push({ thing: snap.thing, title: snap.look.title });
      } else if (has('list')) {
        const snap = createThing({
          title: 'Garden shed',
          values: {
            items: [
              { text: 'Measure the floor', done: true },
              { text: 'Screws, 5 x 60 mm', done: false },
              { text: 'Four posts', done: false },
              { text: 'Ask the neighbor for the long ladder', done: false },
              { text: 'Paint the door', done: false },
            ],
          },
        });
        madeThings.push({ thing: snap.thing, title: snap.look.title });
      }
    }
    const missed = has('missing') ? 1 : 0;
    // Said by one `reply`; in the history under her first answer after it, so perhaps under her next one.
    const attached = (has('files') ? FILES() : []).concat(door.attach.splice(0)).slice(0, 10).map(attach);
    /** Those no answer of hers stands above yet, in this talk. */
    const given = talk.given ??= [];
    given.push(...attached);
    for (const it of attached) madeAll.unshift({ ...it, at: stamp(Date.now()), diary: door.diary === true, ...(run.own ? { own: run.own } : { chat: here.chat }) });
    const hers = (t) => talk.history.push({ message: id('m'), at: stamp(Date.now()), who: 'novie', text: t, cut: false, pictures: drawn.length + missed, files: [], shown: drawn, ...(madeThings.length ? { things: madeThings } : {}), ...(given.length ? { made: given.splice(0, 10) } : {}) });
    if (result !== 'failed') code = null;
    if ((all || !run.read.length) && (!code || code === 'limit')) hers(all);
    // What she keeps is not in the history until she gets to it; what the broken line hid may be there a little later.
    if (code === 'kept') { const i = talk.history.findLastIndex((m) => m.who === 'him' && m.text === his), [mine] = talk.history.splice(i, 1); const it = waits(run, 'kept'); door.kept.push(it); setTimeout(() => { door.kept = door.kept.filter((k) => k !== it); talk.history.push(mine); hers('Here I am again.'); ends('answered'); }, stepMs * 100); }
    if (code === 'away' && !has('never')) setTimeout(() => { hers('I had it after all.'); ends('answered'); }, stepMs * 60);
    ends(code === 'kept' ? 'waiting' : result === 'completed' ? 'answered' : result, code === 'kept' ? { why: 'kept' } : { code });
    runs.delete(run.id);
    // Not read before the end: her next message now, once. After a Stop it went nowhere, and he is told.
    for (const h of run.hints.splice(0)) { if (run.stopped) { messages.delete(h.message_id); h.out(new Problem('not_read').line); h.done(); } else h.next(); }
    say('reply', { run: run.id, result, code, text: all, cut: false, pictures: drawn.length + missed, ...(lacks('picture') ? {} : { shown: drawn }), ...(madeThings.length ? { things: madeThings } : {}), ...(attached.length && !lacks('made') ? { made: attached } : {}), steps, seconds: Math.round((Date.now() - began) / 1000), ...(run.own && door.helpers ? { helpers: door.helpers } : {}), ...(run.own && door.diary !== 'missing' ? { diary: door.diary ?? talk.touched } : {}), ...(door.clean === undefined || door.clean === null ? {} : { clean: door.clean }), ...(has('extra') ? { messages: [MARKER], usage: { model: MARKER } } : {}) });
    run.end();
    next();
  }

  /** What is set. Which model it is, the app passes on to nobody. */
  const set = () => ({ model: { now: MARKER, name: MARKER, list: [], holds: 'everywhere' }, ...(door.levels ? { thinking: { now: door.thinking, list: door.levels, holds: 'talk', rereads: true } } : {}) });
  const answers = {
    chats(body) {
      needPass(body);
      const last = (x) => x.history.at(-1)?.at ?? x.began ?? stamp(Date.now()), list = talks.filter((x) => !x.diary).map((x) => ({ chat: x.chat, began: x.began, last: last(x) })).sort((a, b) => (a.last < b.last ? 1 : -1));
      return [{ event: 'chats', now: present.chat, list: [...list, ...(door.falsely?.chats ?? [])].slice(0, 100), more: list.length > 100 }];
    },
    new_chat(body) { needPass(body); notBusy(); if (present.history.length) talks.push(aTalk({ began: stamp(Date.now()) })); return toTalk(present.history.length ? talks.at(-1) : present); },
    open_chat(body) { needPass(body); const it = listed(body.chat); notBusy(); return toTalk(it); },
    choices(body) { needPass(body); return [{ event: 'choices', ...set() }]; },
    choose(body) {
      needPass(body);
      if (!door.levels?.includes(body.thinking)) throw new Problem('not_offered');
      if (body.thinking !== door.thinking) { door.thinking = body.thinking; door.choice += 1; }
      if (door.falsely?.chosen) { door.thinking = door.falsely.chosen; door.choice += 1; }
      return [{ event: 'chosen', ...set(), from: 'next_message' }];
    },
    unlock(body) {
      if (body.step === 'begin') return [challenge('unlock', [])];
      if (body.step === 'lock') { const s = opened.get(printOf(body)); if (s) ends(s, 'locked'); door.passes.delete(printOf(body)); opened.delete(printOf(body)); return [{ event: 'locked' }]; }
      touched(body, 'unlock', []);
      misses = 0; paused = 0; // a passkey opens the way with the password again
      return [newPass('passkey')];
    },
    password(body) {
      if (body.step === 'open') {
        if (paused > Date.now()) throw new Problem('too_many', { retry_after: Math.ceil((paused - Date.now()) / 1000) });
        if (misses >= 50) throw new Problem('too_many');
        const right = !!secret && crypto.timingSafeEqual(hashOf(body.password, secret.salt), secret.hash);
        if (!right) {
          misses += 1;
          const pause = misses < 3 ? 0 : Math.min(pauseMs * 2 ** (misses - 3), 3600000);
          paused = pause ? Date.now() + pause : 0;
          throw new Problem('wrong', { retry_after: pause ? Math.ceil(pause / 1000) : null, ...door.falsely?.wrong });
        }
        misses = 0; paused = 0;
        const fresh = !known.has(body.device);
        known.add(body.device);
        if (fresh) signins += 1;
        return [{ ...newPass('password', { name: plainName(body.name), from: plainName(body.from), new: fresh }), ...door.falsely?.unlocked }];
      }
      needPass(body);
      if (body.step === 'set' || !door.seenNames) needTouch(body); // to take it away only makes less open
      if (body.step === 'set') {
        const why = weakness(body.password);
        if (why) throw new Problem('weak', { why });
        const salt = crypto.randomBytes(16);
        secret = { salt, hash: hashOf(body.password, salt) };
      } else secret = null;
      shutAll((s) => s.with === 'password', () => 'password');
      return [{ event: 'password', set: !!secret, ...door.falsely?.password }];
    },
    sessions(body) {
      needPass(body);
      const { step } = body, mine = opened.get(printOf(body)), it = [...opened.values()].find((s) => s.session === body.session), weak = mine.with === 'password';
      const past = step === 'not_me' && door.seenNames ? records.find((o) => o.session === body.session) : null;
      const how = (s) => (s === mine ? 'locked' : weak ? 'closed_by_password' : 'closed'), keeps = door.falsely?.keepsOpen;
      if (step === 'seen' || step === 'not_me') needTouch(body);
      if (body.session && !it && !past) throw new Problem('not_found');
      if (it?.with === 'passkey') needTouch(body);
      if (step === 'close' && !keeps) shutAll((s) => s === it, how);
      if (step === 'not_me') { secret = null; if (past) past.said = 'not_me'; if (!keeps) shutAll((s) => s === it || s.with === 'password', (s) => (s === it ? 'not_me' : 'password')); }
      if (step === 'close_all') shutAll((s) => !weak || s.with === 'password', how);
      if (step === 'seen') {
        for (const s of opened.values()) if (!body.sessions || body.sessions.includes(s.session)) s.new = false;
        for (const o of records) if (body.sessions?.includes(o.session)) o.said ??= 'me';
      }
      const list = [...opened].filter(([print]) => door.passes.get(print) > Date.now()).map(([print, s]) => ({ session: s.session, with: s.with, here: s === mine, opened: stamp(s.opened), last: stamp(s.last), until: stamp(door.passes.get(print)), name: s.name, from: s.from, new: s.new })).reverse();
      return [{ event: 'sessions', list, ...(door.seenNames ? openings() : {}), ...door.falsely?.sessions }];
    },
    stop(body) { const run = aRun(body.run, body.own); run.stopped = true; run.leaveIt(); run.approval?.answer('stopped'); if (!run.begun) for (const f of run.files) files.set(f.id, f); return [{ event: 'stopping', run: run.id }]; },
    drop(body) { needPass(body); for (const f of body.files) { files.delete(f); door.dropped.push(f); } return [{ event: 'dropped' }]; },
    approval(body) {
      // `byTap`: a "once" without any touch is enough, but not with `needKey`. One that has a touch is checked as ever. Who opened her with the password has only the tap.
      const bare = body.choice === 'once' && body.challenge_id === undefined && body.credential === undefined;
      if (body.choice === 'once') { needPass(body); if (!(bare && door.byTap && body.step === 'answer')) needTouch(body); }
      const run = aRun(body.run, body.own), a = run.approval;
      if (!a || a.request !== body.request || a.generation !== body.generation || a.until <= Date.now()) throw new Problem('approval_over');
      if (!a.choices.includes(body.choice)) throw new Problem('bad_request');
      const bound = [run.id, a.request, a.generation, body.choice, sha(a.command).toString('hex')];
      if (body.step === 'begin') return [challenge('once', bound)];
      if (bare && (!door.byTap || door.needKey)) throw new Problem('need_passkey');
      if (body.choice === 'once' && !bare) touched(body, 'once', bound);
      a.answer(body.choice);
      // The yes was passed on, and nothing came back: hers says the same word then as when it can't reach her at all.
      if (door.yesLost) throw new Problem('away');
      return [{ event: 'answered', request: a.request, choice: body.choice, ...door.falsely?.answered }];
    },
    /** What became of one message of a task. Its state alone, never its words. */
    answer(body) {
      needPass(body);
      if (door.noAnswer) throw new Problem('away');
      const it = became.get(body.message_id);
      if (!it || it.own !== body.own) throw new Problem('not_found');
      const { own: _, words, ...rest } = it, mine = talkOf(body.own).history.findLast((m) => m.who === 'novie' && !m.note);
      // As hers: also while she is at it the word is "waiting". `noMessage`: she has answered, and the newest of her talk doesn't show it.
      return [{ event: 'answer', message_id: body.message_id, run: null, why: null, until: null, code: null, ...rest, state: rest.state === 'running' ? 'waiting' : rest.state === 'taken_back' ? 'stopped' : rest.state, message: rest.state === 'answered' && !door.noMessage ? mine?.message ?? null : null, ...(door.helpers ? { helpers: door.helpers } : {}), ...(door.diary === 'missing' ? {} : { diary: door.diary ?? talkOf(body.own).touched }) }];
    },
    history(body) {
      needPass(body);
      if (door.noTalk && body.own) throw new Problem('door_failed');
      if (body.before && pages.get(body.before)?.own !== (body.own ?? null)) throw new Problem('not_found');
      const { of, end } = body.before ? pages.get(body.before) : ((it) => ({ of: it, end: it.history.length }))(body.own ? talkOf(body.own) : body.chat ? listed(body.chat) : present), start = Math.max(0, end - body.limit);
      let older = null;
      if (start > 0) { older = id('m'); pages.set(older, { of, end: start, own: body.own ?? null }); }
      return [...of.history.slice(start, end).map(({ began, laid, shown, files: keptFiles, things: msgThings, made: mine, ...m }) => {
        const live = !lacks('things') && m.who === 'novie' ? openRefs(msgThings) : [];
        return { event: 'message', ...m, ...(lacks('files') ? {} : { files: keptFiles ?? [] }), ...(lacks('picture') ? {} : { shown: shown ?? [] }), ...(live.length ? { things: live } : {}), ...(mine?.length && m.who === 'novie' && !lacks('made') ? { made: mine } : {}), ...(began && !lacks('began') ? { began } : {}), ...(laid && m.who === 'him' && !body.own && !lacks('notes') ? { laid } : {}) };
      }), { event: 'page', older }];
    },
    picture(body) {
      needPass(body);
      const bytes = pictures.get(body.picture);
      if (!bytes) throw new Problem('not_found');
      const lines = [];
      for (let at = 0; at < bytes.length; at += PIECE) lines.push({ event: 'piece', at: door.falsely === 'piece' ? at + 1 : at, data: bytes.subarray(at, at + PIECE).toString('base64') });
      return lines;
    },
    made_all(body) {
      needPass(body);
      const list = (door.madeList ?? madeAll).map((x) => ({ gone: !mades.has(x.made), ...x })), from = body.before ? list.findIndex((x) => x.made === body.before) + 1 : 0;
      if (body.before && !from) throw new Problem('not_found');
      const some = list.slice(from, from + body.limit);
      return [{ event: 'made_all', list: some, older: from + some.length < list.length ? some.at(-1).made : null, complete: !door.madeUnlisted }];
    },
    made(body) {
      needPass(body);
      const bytes = mades.get(body.made);
      if (!bytes) throw new Problem('not_found');
      const lines = [];
      for (let at = 0; at < bytes.length; at += PIECE) lines.push({ event: 'piece', at: door.falsely === 'piece' ? at + 1 : at, data: bytes.subarray(at, at + PIECE).toString('base64') });
      return lines;
    },
    add_key(body) {
      const { step } = body;
      if (['begin', 'answer', 'refuse', 'noted'].includes(step)) { needPass(body); needTouch(body); }
      if (step === 'ask') {
        notShut();
        const publicKey = keyOf(Buffer.from(body.key.public, 'base64url'));
        if (!publicKey) throw new Problem('bad_request');
        if (request()) throw new Problem('busy', { retry_after: Math.ceil((asking.until - Date.now()) / 1000) });
        const same = (k) => k.id === body.key.id || k.publicKey.export({ type: 'spki', format: 'der' }).equals(publicKey.export({ type: 'spki', format: 'der' }));
        if (allKeys().some(same)) throw new Problem('key_known');
        if (allKeys().length >= MOST) throw new Problem('keys_full');
        const now = Date.now();
        asking = { ask: id('k'), id: body.key.id, publicKey, public: body.key.public, name: plainName(body.name), since: now, until: now + askingMs, number: String(crypto.randomInt(1e6)).padStart(6, '0') };
        return [{ event: 'key_asked', ask: asking.ask, number: asking.number, until: stamp(asking.until), ...door.falsely?.key }];
      }
      const mine = request()?.ask === body.ask ? asking : null;
      if (step === 'wait' || step === 'drop') {
        if (step === 'drop' && mine) asking = null;
        const state = door.added.some((k) => k.ask === body.ask) ? 'added' : mine && step === 'wait' ? 'waiting' : 'over';
        return [{ event: 'key_state', ask: body.ask, state, ...door.falsely?.key }];
      }
      if (step === 'noted') {
        const it = door.added.find((k) => k.ask === body.ask);
        if (!it) throw new Problem('not_found');
        it.noted = true;
        return [{ event: 'key_noted', ask: it.ask, ...door.falsely?.key }];
      }
      if (step === 'refuse') {
        if (!mine) throw new Problem('not_found');
        asking = null;
        return [{ event: 'key_refused', ask: body.ask, ...door.falsely?.key }];
      }
      notShut();
      if (!mine) throw new Problem('not_found');
      const bound = [mine.ask, sha(mine.public).toString('hex')];
      if (step === 'begin') {
        if (body.number !== mine.number) {
          wrong = [...wrong.filter((at) => at > Date.now() - lockMs), Date.now()];
          if (wrong.length < TRIES) throw new Problem('wrong_number', { left: TRIES - wrong.length });
          asking = null; wrong = []; shut = Date.now() + lockMs;
          notShut();
        }
        return [challenge('add-key', bound)];
      }
      touched(body, 'add-key', bound);
      asking = null;
      const it = { id: mine.id, publicKey: mine.publicKey, ask: mine.ask, name: mine.name, at: stamp(Date.now()), noted: false };
      door.added.unshift(it);
      return [{ event: 'key_added', ask: it.ask, name: it.name, at: it.at, count: allKeys().length, ...door.falsely?.key }];
    },
    seen(body) {
      needPass(body);
      if (body.chat && body.chat !== door.chat) throw new Problem('not_found');
      const now = String(Math.max(Date.now(), news)), upTo = body.mark > now ? now : body.mark;
      if (upTo > door.seenTo) door.seenTo = upTo;
      return [{ event: 'seen', mark: door.seenTo }];
    },
    notes(body) {
      needPass(body);
      if (door.notebook === 'missing') return [{ event: 'notes', mark: null, notes: [], left_out: 0, reason: 'no_notebook' }];
      if (door.notebook === 'unreadable') return [{ event: 'notes', mark: null, notes: [], left_out: 0, reason: 'unreadable' }];
      const mark = noteMark(door.notes, door.leftOut);
      if (body.mark && body.mark === mark) return [{ event: 'notes', mark, same: true }];
      return [{ event: 'notes', mark, notes: door.notes, left_out: door.leftOut, reason: null }];
    },
    note(body) {
      needPass(body);
      if (door.notebook !== 'ok') throw new Problem('not_found');
      const found = door.noteTexts instanceof Map ? door.noteTexts.get(body.note) : door.noteTexts?.[body.note];
      if (!found) throw new Problem('not_found');
      const names = {};
      if (door.older !== 'notes_no_names') {
        if (plain(found.names)) {
          for (const [k, v] of Object.entries(found.names)) {
            if (Object.keys(names).length >= 100) break;
            if (k && k.length <= 120 && aNoteId(v)) names[k] = v;
          }
        } else {
          const byTitle = new Map();
          for (const n of door.notes) {
            const k = n.title.toLowerCase();
            byTitle.set(k, byTitle.has(k) ? null : n.id);
          }
          for (const m of String(found.text || '').matchAll(/\[\[([^\]|#]+)(?:#[^\]|]*)?(?:\|[^\]]*)?\]\]/g)) {
            const key = m[1].trim();
            if (!key || key.length > 120 || Object.hasOwn(names, key)) continue;
            const target = byTitle.get(key.toLowerCase());
            if (target && Object.keys(names).length < 100) names[key] = target;
          }
        }
      }
      return [{ event: 'note', note: body.note, title: found.title, text: found.text, cut: !!found.cut, ...(door.older === 'notes_no_names' ? {} : { names }) }];
    },
    /** Her live log (section 17), as a test has set it: `door.log` is `{ number, entries }`, newest first, and one with `open` runs. Without it this is a door from before the log.
     *  With `hides` it is the door since Dec 29, 2026: her private time is left out with every turn it came out of (`of`), and lines beside it tell no length. */
    log(body) {
      needPass(body);
      if (door.falsely?.log) return clone(door.falsely.log);
      const { entries, kinds } = door.log.hides ? hiding(door.log.entries) : { entries: door.log.entries, kinds: ['heartbeat', 'chat', 'helper', 'job', 'private'] }, from = body.before ? entries.findIndex((e) => e.entry === body.before) + 1 || entries.length : 0, shown = entries.slice(from, from + 100);
      const running = Object.fromEntries(kinds.map((k) => [k, entries.filter((e) => e.open && e.kind === k).length]));
      return [{ event: 'running', ...running }, ...shown.map(({ open: _, of: __, ...e }) => ({ event: 'entry', ...e })), { event: 'page', older: from + 100 < entries.length ? shown.at(-1).entry : null }];
    },
    things(body) {
      needPass(body);
      return [...things.values()].map((e) => ({ event: 'thing', ...clone(e.versions[e.versions.length - 1]) }));
    },
    thing(body) {
      needPass(body);
      if (rawThings.has(body.thing)) return [{ event: 'thing', ...clone(rawThings.get(body.thing)) }];
      const entry = things.get(body.thing);
      if (!entry) throw new Problem('not_found');
      const snap = clone(entry.versions[entry.versions.length - 1]);
      if (door.falsely === 'thing-id') snap.thing = 'h_wrong00001';
      return [{ event: 'thing', ...snap }];
    },
    'thing-set'(body) {
      needPass(body);
      const entry = things.get(body.thing);
      if (!entry) throw new Problem('not_found');
      const cur = entry.versions[entry.versions.length - 1];
      if (door.falsely === 'thing-old-rev') return [{ event: 'thing', ...clone(cur), rev: Math.max(1, body.base - 1) }];
      if (door.falsely === 'thing-same-changed') return [{ event: 'changed', ...clone(cur), rev: body.base }];
      if (body.base !== cur.rev) return [{ event: 'changed', ...clone(cur) }];
      const names = new Set(cur.look.parts.map((p) => p.name));
      const setKeys = Object.keys(body.set);
      if (!setKeys.length || setKeys.some((k) => !names.has(k))) throw new Problem('bad_thing');
      const nextValues = clone(cur.values);
      for (const name of setKeys) {
        const next = body.set[name], prev = cur.values[name] || [];
        if (!Array.isArray(next) || next.length > 200 || next.length < prev.length) throw new Problem('bad_thing');
        for (let i = 0; i < next.length; i += 1) {
          const item = next[i];
          if (!plain(item) || !fits(item, { text: (x) => oneLine(x, 200), done: (x) => typeof x === 'boolean' }, lacks('whose') ? {} : { whose: () => true })) throw new Problem('bad_thing');
          const kept = prev[i], mark = item.whose === 'both' ? undefined : item.whose;
          // On a line that is there he changes neither its words nor its mark (nothing said of it: it stays), and ticks it only when it is his or
          // theirs together. One he adds is his or theirs together, and one that is only his doesn't start ticked.
          if (kept ? item.text !== kept.text || (mark !== undefined && JSON.stringify(mark) !== JSON.stringify(kept.whose)) || (item.done !== kept.done && ![undefined, 'him'].includes(kept.whose))
            : ![undefined, 'him'].includes(mark) || (mark === 'him' && item.done)) throw new Problem('bad_thing');
        }
        nextValues[name] = next.map(({ text: t, done: d, whose }, i) => { const mark = prev[i] ? prev[i].whose : whose === 'both' ? undefined : whose; return { text: t, done: d, ...(mark === undefined ? {} : { whose: mark }) }; });
      }
      if (Buffer.byteLength(JSON.stringify(cur.look)) + Buffer.byteLength(JSON.stringify(nextValues)) > 65536) throw new Problem('bad_thing');
      if (JSON.stringify(nextValues) === JSON.stringify(cur.values)) return [{ event: 'thing', ...clone(cur) }];
      return [{ event: 'thing', ...clone(updateThing(entry.id, { values: nextValues, by: 'him' })) }];
    },
    'thing-back'(body) {
      needPass(body);
      const entry = things.get(body.thing);
      if (!entry) throw new Problem('not_found');
      const cur = entry.versions[entry.versions.length - 1];
      if (door.falsely === 'thing-back-same') return [{ event: 'thing', ...clone(cur), rev: body.base }];
      if (body.base !== cur.rev) return [{ event: 'changed', ...clone(cur) }];
      if (entry.versions.length < 2) throw new Problem('bad_thing');
      const prev = entry.versions[entry.versions.length - 2];
      return [{ event: 'thing', ...clone(updateThing(entry.id, { look: prev.look, values: prev.values, by: 'him' })) }];
    },
    status(body) {
      const at = until(body);
      if (!at) return [{ event: 'state', unlocked: false }];
      if (body.own) {
        // Only this, as hers says it of a talk of its own.
        const its = [...runs.values()].filter((r) => r.own === body.own);
        return [{ event: 'state', unlocked: true, until: stamp(at), own: true, ...(door.ownHas ? { own_has: door.ownHas } : {}), novie: door.away ? 'away' : its.length && door.novie === 'awake' ? 'answering' : door.novie, doing: its.length ? { kind: 'here', since: its[0].began, step: stepOf(its[0]) } : null, runs: its.map((r) => r.id), waiting: its.filter((r) => !r.begun).map((r) => waits(r, door.novie === 'asleep' ? 'asleep' : 'behind')), approval: its.map(card).find(Boolean) ?? null }];
      }
      const open = [...runs.values()].filter((r) => !r.own), busy = [...runs.values()].some((r) => r.own);
      const lastHis = door.history.findLast((m) => m.who === 'him');
      const laid = door.laidOverride !== undefined ? door.laidOverride : (lastHis?.laid?.length ? { ids: lastHis.laid, at: lastHis.at } : null);
      const thingRevs = !lacks('things') && hadThings ? { things: [...things.values()].map((e) => ({ thing: e.id, rev: e.versions[e.versions.length - 1].rev })) } : {};
      return [{ event: 'state', unlocked: true, until: stamp(at), ...(door.ownHas ? { own_has: door.ownHas } : {}), novie: door.away ? 'away' : open.length && door.novie === 'awake' ? 'answering' : door.novie, wakes: door.novie === 'asleep' ? stamp(door.wakes ?? Date.now() + 3600000) : null, runs: open.map((r) => r.id), ...(lacks('made_all') ? {} : { made_all: true }), ...(lacks('files') ? {} : { files: true }), ...(door.log ? { log: door.log.number } : {}), ...(lacks('steer') ? {} : { steer: true, added: open.flatMap((r) => r.hints.map((h) => ({ run: r.id, message_id: h.message_id, since: h.since, at: r.at, text: h.text.slice(0, 4096), cut: h.text.length > 4096 }))) }), ...(lacks('doing') ? {} : { doing: door.away ? null : door.doing ?? (door.novie === 'asleep' ? { kind: 'night', words: null, done: null, of: null, since: null, step: null, where: null, thread: null } : busy ? { kind: 'elsewhere', words: null, done: null, of: null, since: null, step: null, where: null, thread: null } : open.length ? { kind: 'here', words: null, done: null, of: null, since: open[0].began, ...(lacks('here_step') ? {} : { step: stepOf(open[0]), where: null, thread: null }) } : null) }), ...(lacks('waiting') ? {} : { waiting: [...door.kept, ...open.filter((r) => !r.begun).map((r) => waits(r, door.novie === 'asleep' ? 'asleep' : 'behind'))] }), ...(lacks('began') ? {} : { chat: door.chat, ...(door.checks && !door.older ? { chat_check: true } : {}), ...(door.mute ? {} : { began: door.begun && { ...door.begun, seen: door.begun.mark <= door.seenTo } }) }), ...(lacks('notes') ? {} : { laid }), ...thingRevs, ...(lacks('own') ? {} : { own: true, ...(busy ? { own_busy: true } : {}) }), ...(lacks('whose') ? {} : { whose: true }), approval: open.map(card).find(Boolean) ?? null, ...(lacks('choices') ? {} : { choice: door.choice }), ...(lacks('keys') ? {} : { keys: { most: MOST, asking: request() && { ask: asking.ask, name: asking.name, since: stamp(asking.since), until: stamp(asking.until) },
        list: [...door.added.map(({ ask, name, at: when, noted }) => ({ ask, name, at: when, noted })), { ask: null, name: null, at: null, noted: true }] }, ...(door.byTap ? { once_touch: false } : {}), ...door.falsely?.state }), ...(lacks('password') ? {} : { password: { set: !!secret, ...(door.seenNames ? { seen_names: true } : {}), ...(door.countsOpened ? { opened: everOpened } : {}) }, with: opened.get(printOf(body))?.with ?? 'passkey', session: opened.get(printOf(body))?.session, signins }) }];
    },
  };

  /** A whole file: says how much is there, then takes piece after piece. */
  const takeFile = (body, out, done, fail) => {
    needPass(body);
    if (body.size > 25 * 1024 * 1024) throw new Problem('too_large');
    if (door.fileFail) throw new Problem(door.fileFail, { retry_after: 60 });
    const key = JSON.stringify([body.name, body.size, body.sha256]);
    let file = [...files.values()].find((f) => f.key === key);
    if (!file) { file = { id: id('f'), key, name: body.name, size: body.size, sha256: body.sha256, bytes: Buffer.alloc(0) }; files.set(file.id, file); }
    const tell = () => out({ event: 'file', file: file.id, have: file.bytes.length });
    tell();
    if (file.bytes.length === file.size) { out({ event: 'end' }); done(); return undefined; }
    let over = false;
    const leave = () => { over = true; };
    leave.more = (line) => {
      if (over) return;
      try {
        let b;
        try { b = JSON.parse(line); } catch { throw new Problem('bad_request'); }
        const piece = Buffer.from(typeof b?.data === 'string' && Object.keys(b).length === 1 ? b.data : '', 'base64');
        if (!piece.length || piece.length > PIECE || file.bytes.length + piece.length > file.size) throw new Problem('bad_request');
        file.bytes = Buffer.concat([file.bytes, piece]);
        if (door.breakFile > 0) { door.breakFile -= 1; if (door.breakFile === 0) { over = true; done(); return; } }
        tell();
        if (file.bytes.length < file.size) return;
        over = true;
        if (sha(file.bytes).toString('hex') !== file.sha256) { files.delete(file.id); throw new Problem('file_broken'); }
        out({ event: 'end' });
        done();
      } catch (e) { over = true; fail(e); }
    };
    return leave;
  };

  /** One request. `write(line)` gets each line of the answer; `done()` closes the line. */
  door.handle = (line, write, done) => {
    let n = 0, name = null;
    const out = (body) => {
      if (lacks('steps')) {
        if (body.event === 'step') return;
        if (body.event === 'reply') { const { code, steps, seconds, ...rest } = body; body = rest; }
      }
      write(`${JSON.stringify({ v: door.version ?? 1, id: name, n, ...body })}\n`);
      n += 1;
    };
    const fail = (e) => { out(e instanceof Problem ? e.line : new Problem('door_failed').line); done(); };
    try {
      let body;
      try { body = JSON.parse(line); } catch { throw new Problem('bad_request'); }
      if (!plain(body) || typeof body.id !== 'string' || !UUID.test(body.id)) throw new Problem('bad_request');
      name = body.id;
      door.heard.push(body);
      const { v, id: _, do: what, ...rest } = body;
      // The talk of a task, named by the app.
      const { own } = rest;
      delete rest.own;
      if (own !== undefined && (lacks('own') || typeof own !== 'string' || !/^[\w-]{16,64}$/.test(own) || !['send', 'history', 'stop', 'approval', 'answer', 'status'].includes(what))) throw new Problem('bad_request');
      if (v !== 1 || (what === 'answer' && !own) || (what === 'seen' && lacks('began')) || ((what === 'notes' || what === 'note') && lacks('notes')) || (what === 'picture' && lacks('picture')) || ((what === 'choices' || what === 'choose') && lacks('choices')) || (((what === 'history' && 'chat' in rest) || ['chats', 'new_chat', 'open_chat'].includes(what)) && lacks('chats')) || (what === 'made' && lacks('made')) || (what === 'made_all' && lacks('made_all')) || (what === 'add_key' && lacks('keys')) || (what === 'log' && !door.log) || ((what === 'password' || what === 'sessions') && lacks('password')) || (what === 'sessions' && 'sessions' in rest && !door.seenNames) || (['things', 'thing', 'thing-set', 'thing-back'].includes(what) && lacks('things')) || ((what === 'file' || what === 'drop' || (what === 'send' && 'files' in rest)) && lacks('files')) || !(SHAPES[what] || []).some(([must, may]) => fits(rest, must, may))) throw new Problem('bad_request');
      if ((what === 'send' || what === 'choose') && 'chat' in rest) {
        if (!door.checks || door.older) throw new Problem('bad_request');
        needPass(rest);
        if (rest.chat !== present.chat && !(what === 'send' && messages.has(rest.message_id))) throw new Problem('other_chat');
      }
      if (own) rest.own = own;
      if (what === 'send' && ('while' in rest || 'run' in rest) && (lacks('steer') || 'files' in rest || !('while' in rest && 'run' in rest))) throw new Problem('bad_request');
      if (door.fail) throw new Problem(door.fail);
      if (what === 'file') return takeFile(rest, out, done, fail);
      // The line breaks in the middle of a file.
      if (what === 'made' && door.falsely === 'breaks') { out(answers.made(rest)[0]); done(); return; }
      // A Stop whose answer ends or breaks before the door has said that it takes it: nothing was stopped.
      if (what === 'stop' && ['ends', 'breaks'].includes(door.falsely)) { if (door.falsely === 'ends') out({ event: 'end' }); done(); return; }
      // `helpers` with a Stop: only a door that says `stop_helpers` knows it. Any other refuses all of it, and stops nothing.
      if (what === 'stop' && 'helpers' in rest) {
        if (door.falsely === 'forgets' || !door.ownHas?.includes('stop_helpers') || rest.helpers !== true) throw new Problem('bad_request');
        const { ms = 0, line: says = true, ...count } = door.counts ?? {}, first = answers.stop(rest)[0], known = !!rest.pass;
        out(first); setTimeout(() => { if (says) out({ event: 'helpers', ...(known ? count : { ended: null, left: null }) }); out({ event: 'end' }); done(); }, ms); return;
      }
      // `helpsMs`: a Stop is taken at once, and so long after it the door says what became of the helpers she had sent, whether anybody still listens or not.
      if (what === 'stop' && door.helpsMs) { out(answers.stop(rest)[0]); setTimeout(() => { door.helped += 1; out({ event: 'helpers', ended: 1, left: 0 }); out({ event: 'end' }); done(); }, door.helpsMs); return; }
      if (what !== 'send') { for (const a of answers[what](rest)) out(a); out({ event: 'end' }); done(); return; }
      needPass(rest);
      if (Buffer.byteLength(rest.text) > 65536) throw new Problem('too_large');
      if ((!rest.text.trim() && !rest.files) || rest.text.includes('\0')) throw new Problem('bad_request');
      const before = messages.get(rest.message_id);
      if (before) throw new Problem('already_sent', { run: before });
      if (door.away || rest.text.includes('#away')) throw new Problem('away');
      const sent = (rest.files ?? []).map((f) => { const file = files.get(f); if (!file) throw new Problem('not_found'); if (file.bytes.length < file.size) throw new Problem('unfinished'); return file; });
      const start = (late) => {
        const run = { id: id('r'), own: rest.own ?? null, message_id: rest.message_id, his: rest.text, since: Date.now(), begun: false, began: null, step: 'thinking', files: sent, shown: sent.filter((f) => kindOf(f.bytes)).map((f) => show(f.bytes)), names: sent.filter((f) => !kindOf(f.bytes)).map((f) => f.name), said: '', listening: true, late, at: 'thought', hints: [], read: [], isAt(at) { run.at = at; for (const h of run.hints) h.out({ event: 'added', run: run.id, at }); }, tell(x) { if (run.listening) out(x); } };
        const alive = setInterval(() => run.tell({ event: 'alive' }), aliveMs);
        run.hangUp = () => { run.listening = false; clearInterval(alive); done(); };
        run.end = () => { if (run.listening) out({ event: 'end' }); run.hangUp(); };
        run.leave = () => { if (runs.has(run.id) && !run.quiet) door.left += 1; run.listening = false; clearInterval(alive); };
        run.left = new Promise((r) => { run.leaveIt = r; });
        for (const f of sent) files.delete(f.id);
        runs.set(run.id, run);
        messages.set(rest.message_id, run.id);
        void play(run, rest.text);
        return run;
      };
      const target = rest.while && runs.get(rest.run);
      if (target && !target.stopped) {
        // A hint for the answer she is giving.
        if (target.hints.length >= 5) throw new Problem('too_many', { retry_after: 5 });
        let there = true;
        const alive = setInterval(() => { if (there) out({ event: 'alive' }); }, aliveMs);
        const hint = { message_id: rest.message_id, text: rest.text, since: Date.now(), out: (x) => { if (there) out(x); }, done: () => { clearInterval(alive); if (there) done(); there = false; },
          next: () => { clearInterval(alive); const late = start(true); if (!there) late.listening = false; hint.gone = late.leave; } };
        messages.set(rest.message_id, target.id);
        target.hints.push(hint);
        out({ event: 'added', run: target.id, at: target.at });
        return () => { if (hint.gone) hint.gone(); else { there = false; clearInterval(alive); } };
      }
      if (door.full || runs.size >= 5) throw new Problem('too_many', { retry_after: 10 });
      return start(!!rest.while).leave;
    } catch (e) { fail(e); }
    return undefined;
  };
  /** She writes first: a message that answers nothing. The mark says which is newer; two in the same millisecond still differ. */
  door.begin = (said) => {
    news = Math.max(Date.now(), news + 1);
    const m = { message: id('m'), at: stamp(news), who: 'novie', text: said, cut: false, pictures: 0, began: true };
    door.history.push(m);
    door.begun = { message: m.message, at: m.at, mark: String(news) };
  };
  door.set = (what) => {
    if (what.begins) for (const said of [what.begins].flat()) door.begin(said);
    if (what.seenTo) door.seenTo = what.seenTo;
    if ('noteTexts' in what) door.noteTexts = what.noteTexts instanceof Map ? what.noteTexts : new Map(Object.entries(what.noteTexts || {}));
    for (const k of ['novie', 'wakes', 'away', 'fail', 'version', 'history', 'falsely', 'older', 'doing', 'mute', 'chat', 'begun', 'notes', 'notebook', 'leftOut', 'laidOverride', 'fileFail', 'breakFile', 'noFiles', 'thinking', 'levels', 'choice', 'checks', 'byTap', 'needKey', 'log', 'seenNames', 'noStep', 'says', 'noOwn', 'noMadeAll', 'madeList', 'madeUnlisted', 'diary', 'noMessage', 'helpers', 'full', 'yesLost', 'noTalk', 'noAnswer', 'yesMs', 'helpsMs', 'keepsOpenings', 'countsOpened', 'ownHas', 'counts', 'clean']) if (k in what) door[k] = what[k];
    // Talks from before; `goTo` is another device of his that opens one, `later` something of hers that comes into one that isn't open.
    for (const one of what.talks ?? []) talks.push(aTalk(one));
    if (what.goTo) toTalk(what.goTo === 'new' ? talks[talks.push(aTalk({ began: stamp(Date.now()) })) - 1] : listed(what.goTo));
    if (what.later) listed(what.later.chat).history.push({ message: id('m'), at: stamp(Date.now()), who: 'novie', text: what.later.text, cut: false, pictures: 0 });
    if (what.forget) { door.passes.clear(); opened.clear(); }
    if ('password' in what) { const salt = crypto.randomBytes(16); secret = what.password ? { salt, hash: hashOf(what.password, salt) } : null; }
    if (what.pastMs) for (const o of records) { o.opened -= what.pastMs; o.until -= what.pastMs; if (o.ended) o.ended -= what.pastMs; }
    if ('misses' in what) misses = what.misses;
    if ('pausedMs' in what) paused = Date.now() + what.pausedMs;
    if (what.passwordMs) passwordMs = what.passwordMs;
    if (what.pauseMs) pauseMs = what.pauseMs;
    if (what.forgetPages) pages.clear();
    // Her door remembers a message for some days only.
    if (what.forgetMessages) became.clear();
    // The talk of every task goes on under this name, and her answers in it are gone.
    // His words and her small notes are all that is left.
    if (what.moved) { for (const it of became.values()) if (it.own) it.own = what.moved; const [was] = owns.values(); owns.clear(); if (was) owns.set(what.moved, { ...was, history: was.history.filter((m) => m.who === 'him' || m.note) }); }
    if (what.forgetFiles) files.clear();
    if (what.forgetPictures) pictures.clear();
    if (what.attach) door.attach.push(...what.attach);
    if (what.forgetMade) mades.clear();
    // Under a message that is there already, for a page that is opened afterwards.
    if (what.attached) for (const { message, files: some } of what.attached) { const m = door.history.find((x) => x.message === message); m.made = some.map(attach); for (const it of m.made) madeAll.unshift({ ...it, at: m.at, diary: false, chat: door.chat }); }
    if (what.picture) door.pictureId = show(Buffer.from(what.picture, 'base64')).picture;
    if (what.openThing) createThing(what.openThing);
    if (what.herThingEdit) updateThing(what.herThingEdit.thing, { ...what.herThingEdit, by: 'her' });
    if (what.closeThing) things.delete(what.closeThing);
    if (what.rawThing) { rawThings.set(what.rawThing.thing, what.rawThing); hadThings = true; }
    if (what.clearRawThings) rawThings.clear();
    if (what.forgetHints) for (const r of runs.values()) for (const h of r.hints.splice(0)) h.done();
    if (what.approvalMs) approvalMs = what.approvalMs;
    if (what.askingMs) askingMs = what.askingMs;
    if (what.lockMs) lockMs = what.lockMs;
    if (what.restart) { asking = null; wrong = []; shut = 0; challenges.clear(); }
    if (what.challengeMs) challengeMs = what.challengeMs;
  };
  door.things = things;
  door.owns = () => [...owns].map(([own, { history }]) => ({ own, history }));
  return door;
}

/** Passkeys that a test has made and the door doesn't know. */
const others = new Map();
/** What only a test may ask, on the same socket: `{"test": ...}`. */
const forTests = (door, b) => {
  if (b.test === 'heard') return { heard: door.heard, touches: door.touches };
  if (b.test === 'key') { const { x, y } = door.key.publicKey.export({ format: 'jwk' }); return { id: door.key.id, x, y }; }
  if (b.test === 'touch') return (others.get(b.with) ?? door.key).touch(b.options, b.origin ?? door.origins[0], b);
  if (b.test === 'make') { const one = others.get(b.with) ?? makePasskey(); others.set(one.id, one); return { credential: one.made(b.options, b.origin ?? door.origins[0], b), cose: one.cose }; }
  if (b.test === 'set') { door.set(b); return { ok: true }; }
  return { passes: door.passes.size, history: door.history, left: door.left, helped: door.helped, owns: door.owns() };
};

if (require.main === module) {
  const [how, at, rpId, origin] = process.argv.slice(2);
  if (how === '--serve') {
    const door = makeDoor({ aliveMs: 300, ...(rpId ? { rpId } : {}), ...(origin ? { origins: [origin] } : {}) });
    fs.rmSync(at, { force: true });
    net.createServer({ allowHalfOpen: true }, (s) => {
      let got = '', more = '', leave;
      s.on('error', () => leave?.());
      s.on('close', () => leave?.());
      s.setEncoding('utf8');
      s.on('data', (d) => {
        if (got === null) {
          if (!leave?.more) return;
          more += d;
          for (let i = more.indexOf('\n'); i !== -1; i = more.indexOf('\n')) { const line = more.slice(0, i); more = more.slice(i + 1); leave.more(line); }
          return;
        }
        got += d;
        if (!got.includes('\n')) return;
        const line = got.slice(0, got.indexOf('\n'));
        got = null;
        let b = null;
        try { b = JSON.parse(line); } catch { /* the door says so */ }
        if (b?.test) { s.end(`${JSON.stringify(forTests(door, b))}\n`); return; }
        leave = door.handle(line, (x) => s.write(x), () => s.end());
      });
    }).listen(at, () => process.stdout.write('ready\n'));
  } else if (how === '--ask') {
    const s = net.connect(at);
    s.on('error', () => process.exit(0));
    process.stdin.pipe(s);
    s.pipe(process.stdout);
  } else { process.stderr.write('usage: made-up-door.cjs --serve|--ask <socket>\n'); process.exit(2); }
}
module.exports = { makeDoor, makePasskey, cbor, signed, kindOf, COMMAND, LONG, MARKER, LEMON, PIECE, HOSTILE_THING_LINE };
