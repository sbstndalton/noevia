'use strict';
// Diary-place chat marking decided by a tool's SOURCE (not its name): every source not explicitly listed as `public`
// in core/contracts/diary-tool-sources.v1.json (or explicitly marked `public` by an admin with a verified public,
// non-storage address) defaults to `sees_files`. For a `sees_files` source, every call that touches the Diary folder,
// a former Diary folder, a folder above it, or anything that cannot be judged as a path marks the chat before it runs.
//
// Rust's own runner asks the same (noevia-server `diary_place.rs`); both read core/contracts/diary-tool-sources.v1.json
// and are held to core/contracts/diary-place.v1.vectors.json.

const dns = require('node:dns');
const net = require('node:net');
const SOURCE_TABLE = require('../contracts/diary-tool-sources.v1.json');
const FILE_ACCESS_VALUES = new Set(['sees_files', 'public']);
const LOOKUP_TIMEOUT_MS = 5000;

/** What a call carries besides places: a file's text, a comment's. Never read as a path. */
const TEXT_KEYS = new Set(['content', 'message']);
const FILES_URL = /remote\.php\/(?:dav\/files\/[^/]+|webdav)(?:\/|$)/i;

/** Normalise a stored or requested `fileAccess` value: only exact `'public'` is public; everything else is `'sees_files'`. */
function normalizeFileAccess(value) {
  return value === 'public' ? 'public' : 'sees_files';
}

/** Whether `name` is an internal tool whose box marks paths as relative to the storage connection's baseUrl. */
function isRelativeToBaseTool(name, source) {
  if (!name || typeof name !== 'string') return false;
  if (source && source.directory) return false;
  if (source && source.auth === 'nextcloud') return false;
  if (source && source.builtin) return false;
  if (source && source.auth && source.auth !== 'internal') return false;
  if (source && source.serverId && source.serverId !== 'noevia') return false;
  const boxId = Object.hasOwn(SOURCE_TABLE.internalTools, name) ? SOURCE_TABLE.internalTools[name] : null;
  return !!(boxId && Object.hasOwn(SOURCE_TABLE.shippedBoxes, boxId) && SOURCE_TABLE.shippedBoxes[boxId].relativeToBaseUrl === true);
}

/** A link that isn't one to the person's own files names a place nobody can tell. */
function strangeLink(text) {
  let s = text;
  for (let i = 0; i < 3; i++) { try { s = decodeURIComponent(s); } catch { break; } }
  return /:\/\/|\.php\//i.test(s) && !FILES_URL.test(s);
}

function defaultSsrfWasm() {
  return require('./dav-parse-wasm.cjs');
}

function parseIpv6Groups(s) {
  if (!net.isIPv6(s) || s.includes('%')) return null;
  const parts = s.split('::');
  if (parts.length > 2) return null;
  const parseSide = (side, allowIpv4Tail) => {
    if (!side) return [];
    const tokens = side.split(':');
    const out = [];
    for (let i = 0; i < tokens.length; i++) {
      const tok = tokens[i];
      if (i === tokens.length - 1 && allowIpv4Tail && tok.includes('.')) {
        if (!net.isIPv4(tok)) return null;
        const octets = tok.split('.').map(Number);
        out.push((octets[0] << 8) | octets[1], (octets[2] << 8) | octets[3]);
      } else {
        if (!/^[0-9a-fA-F]{1,4}$/.test(tok)) return null;
        out.push(parseInt(tok, 16));
      }
    }
    return out;
  };
  if (parts.length === 1) {
    const groups = parseSide(parts[0], true);
    return groups && groups.length === 8 ? groups : null;
  }
  const head = parseSide(parts[0], false);
  const tail = parseSide(parts[1], true);
  if (!head || !tail) return null;
  const missing = 8 - (head.length + tail.length);
  if (missing < 1) return null;
  return [...head, ...new Array(missing).fill(0), ...tail];
}

function formatIpv6(groups) {
  let bestStart = -1;
  let bestLen = 1;
  let curStart = -1;
  let curLen = 0;
  for (let i = 0; i < 8; i++) {
    if (groups[i] === 0) {
      if (curStart === -1) { curStart = i; curLen = 1; }
      else curLen += 1;
      if (curLen > bestLen) { bestStart = curStart; bestLen = curLen; }
    } else {
      curStart = -1;
      curLen = 0;
    }
  }
  const hex = groups.map((g) => g.toString(16));
  if (bestStart === -1) return hex.join(':');
  return `${hex.slice(0, bestStart).join(':')}::${hex.slice(bestStart + bestLen).join(':')}`;
}

/** Parses an IP literal into a canonical string, unwrapping IPv4-mapped IPv6 (`::ffff:a.b.c.d` and
 *  WHATWG `::ffff:xxxx:yyyy`) into dotted IPv4 and normalizing IPv6 per RFC 5952. Returns null on non-IP text. */
function canonicalIpKey(raw) {
  if (typeof raw !== 'string') return null;
  const s0 = raw.trim();
  if (!s0) return null;
  const s = (s0.startsWith('[') && s0.endsWith(']')) ? s0.slice(1, -1) : s0;
  if (!s || s.includes('[') || s.includes(']') || s.includes('%')) return null;
  if (net.isIPv4(s)) return s;
  const groups = parseIpv6Groups(s);
  if (!groups) return null;
  if (
    groups[0] === 0 &&
    groups[1] === 0 &&
    groups[2] === 0 &&
    groups[3] === 0 &&
    groups[4] === 0 &&
    groups[5] === 0xffff
  ) {
    const hi = groups[6];
    const lo = groups[7];
    return `${(hi >> 8) & 0xff}.${hi & 0xff}.${(lo >> 8) & 0xff}.${lo & 0xff}`;
  }
  return formatIpv6(groups);
}

function hostKey(rawUrl) {
  if (typeof rawUrl !== 'string' || !rawUrl) return null;
  try {
    const u = new URL(rawUrl);
    if (u.protocol !== 'http:' && u.protocol !== 'https:') return null;
    const h = String(u.hostname || '').replace(/^\[|\]$/g, '').replace(/\.+$/, '').toLowerCase();
    if (!h) return null;
    return canonicalIpKey(h) || h;
  } catch {
    return null;
  }
}

function storageHosts(storage) {
  const hosts = new Set();
  if (!storage || typeof storage !== 'object') return hosts;
  const base = hostKey(storage.baseUrl);
  if (base) hosts.add(base);
  if (Array.isArray(storage.formerFolders)) {
    for (const f of storage.formerFolders) {
      const fh = hostKey(f && f.base);
      if (fh) hosts.add(fh);
    }
  }
  return hosts;
}

/** Whether `url` is an http(s) endpoint whose host does not match the account's storage host (or any former storage host).
 *  Allows private container addresses for shipped in-app programs (e.g. offline-wikipedia). Fails closed on missing storage or URL. */
function notStorageHost(url, storage) {
  if (typeof url !== 'string' || !url) return false;
  if (!storage || typeof storage !== 'object') return false;
  if (storage.kind === 'local') return true;
  if (typeof storage.baseUrl !== 'string' || !storage.baseUrl) return false;
  const targetHost = hostKey(url);
  if (!targetHost) return false;
  const stored = storageHosts(storage);
  if (!stored.size || stored.has(targetHost)) return false;
  return true;
}

/** Whether `url` is a public http(s) endpoint that cannot reach the account's storage host or private/home networks.
 *  When `resolvedIps` is omitted or empty for a DNS name, returns false (unresolvable fails closed to `sees_files`). */
function addressPublicAndNotStorage(url, storage, { resolvedIps = null, storageIps = null, wasmLoader = defaultSsrfWasm } = {}) {
  if (!notStorageHost(url, storage)) return false;
  if (storage.kind === 'local') return true;

  let decision;
  try { decision = wasmLoader().ssrfUrl(url, { mode: 'fetch' }); } catch { return false; }
  if (!decision || !decision.ok) return false;

  let blocked = null;
  if (storageIps != null) {
    if (!Array.isArray(storageIps) || storageIps.length === 0) return false;
    blocked = new Set();
    for (const ip of storageIps) {
      const key = canonicalIpKey(ip);
      if (!key) return false;
      blocked.add(key);
    }
  }

  if (decision.kind === 'ip') {
    const key = canonicalIpKey(decision.host);
    if (!key) return false;
    if (blocked && blocked.has(key)) return false;
  }

  if (Array.isArray(resolvedIps) && resolvedIps.length > 0) {
    try {
      if (!wasmLoader().ssrfAddressesPublic(resolvedIps)) return false;
    } catch { return false; }
    for (const ip of resolvedIps) {
      const key = canonicalIpKey(ip);
      if (!key) return false;
      if (blocked && blocked.has(key)) return false;
    }
  } else if (decision.kind === 'name') {
    return false;
  }
  return true;
}

/** Pure source decision without DNS I/O. Returns `'public'` only on an explicit decision whose required address check passes;
 *  everything else (missing, unknown, nextcloud, internal unknown, unverified address) returns `'sees_files'`. */
function classifySource(name, source, storage, opts = {}) {
  if (!source || typeof source !== 'object') return 'sees_files';
  if (source.auth === 'nextcloud') return 'sees_files';

  // Built-in / shipped in-app sources (core, offline-wikipedia, gdrive, specialist-page-save).
  if (typeof source.builtin === 'string' && source.builtin) {
    if (source.directory) return 'sees_files';
    const entry = Object.hasOwn(SOURCE_TABLE.shippedSources, source.builtin) ? SOURCE_TABLE.shippedSources[source.builtin] : null;
    if (!entry || entry.kind !== 'public') return 'sees_files';
    if (entry.checkAddress && !addressPublicAndNotStorage(source.url, storage, opts)) return 'sees_files';
    if (entry.checkNotStorageHost && !notStorageHost(source.url, storage)) return 'sees_files';
    return 'public';
  }

  // Directory server entries: explicit `fileAccess === 'public'` plus runtime address verification.
  if (source.directory) {
    if (normalizeFileAccess(source.fileAccess) !== 'public') return 'sees_files';
    return addressPublicAndNotStorage(source.url, storage, opts) ? 'public' : 'sees_files';
  }

  // In-process internal server (`noevia`, auth === 'internal'): decide by explicit internal-tool -> box table.
  if (source.auth === 'internal' && source.serverId === 'noevia') {
    const boxId = typeof name === 'string' && Object.hasOwn(SOURCE_TABLE.internalTools, name) ? SOURCE_TABLE.internalTools[name] : null;
    const box = boxId && Object.hasOwn(SOURCE_TABLE.shippedBoxes, boxId) ? SOURCE_TABLE.shippedBoxes[boxId] : null;
    return box && box.kind === 'public' ? 'public' : 'sees_files';
  }

  // Operator-configured MCP servers: must appear explicitly as `public` in shippedServers, plus runtime address verification.
  const id = typeof source.serverId === 'string' ? source.serverId : '';
  const shipped = id && Object.hasOwn(SOURCE_TABLE.shippedServers, id) ? SOURCE_TABLE.shippedServers[id] : null;
  if (!shipped || shipped.kind !== 'public') return 'sees_files';
  if (shipped.checkAddress && !addressPublicAndNotStorage(source.url, storage, opts)) return 'sees_files';
  if (shipped.checkNotStorageHost && !notStorageHost(source.url, storage)) return 'sees_files';
  return 'public';
}

/** Whether evaluating `source` requires a runtime DNS lookup of `source.url`. */
function needsAddressCheck(source) {
  if (!source || typeof source !== 'object') return false;
  if (source.auth === 'nextcloud' || source.auth === 'internal') return false;
  if (typeof source.builtin === 'string' && source.builtin) {
    if (source.directory) return false;
    const entry = Object.hasOwn(SOURCE_TABLE.shippedSources, source.builtin) ? SOURCE_TABLE.shippedSources[source.builtin] : null;
    return !!(entry && entry.kind === 'public' && entry.checkAddress);
  }
  if (source.directory) return normalizeFileAccess(source.fileAccess) === 'public';
  const id = typeof source.serverId === 'string' ? source.serverId : '';
  const shipped = id && Object.hasOwn(SOURCE_TABLE.shippedServers, id) ? SOURCE_TABLE.shippedServers[id] : null;
  return !!(shipped && shipped.kind === 'public' && shipped.checkAddress);
}

/** Whether the call can touch a Diary place. `storage` answers authService.getStorage's connection; one that can't be read
 *  is a place that can't be judged. False for a verified `public` source, when no storage is connected (`local`), or for
 *  arguments the executor refuses unread. */
function touchesDiaryPlace(name, rawArgs, storage, opts = {}) {
  let args;
  try { args = rawArgs ? JSON.parse(rawArgs) : {}; } catch { return false; }
  if (typeof args !== 'object' || args === null || Array.isArray(args)) return false;
  try {
    let at = storage();
    // No storage is connected: no tool has anything to read there.
    if (at?.kind === 'local') return false;
    if (classifySource(name, opts.source, at, opts) === 'public') return false;
    if (at && isRelativeToBaseTool(name, opts.source)) {
      const former = at.formerFolders;
      at = { ...at, baseUrl: '', ...(Array.isArray(former) ? { formerFolders: former.flatMap((f) => f.shut.map((folder) => ({ base: '', folder, shut: [] }))) } : {}) };
    }
    let strange = false;
    // Spaces around a name are dropped: some servers and our own path rule drop them, so the names can't be told apart.
    const plain = JSON.stringify(args, (key, value) => {
      if (typeof value !== 'string') return value;
      if (TEXT_KEYS.has(key)) return '';
      if (strangeLink(value)) strange = true;
      return value.split(/[/\\]/).map((part) => part.trim()).join('/');
    });
    if (strange) return true;
    // The outside providers' own guard (#452, #4540), asked as for a search: that also refuses a folder above, no folder
    // at all, a file named by its id, and everything where the Diary folder can't be worked out.
    return require('./provider-egress.cjs').toolRefusal({ provider: { external: true }, toolName: 'nc_webdav_find_by_name', rawArgs: plain, storage: at }, opts) !== null;
  } catch { return true; }
}

async function resolveWithTimeout(hostname, resolve) {
  let timer;
  try {
    const fn = resolve || ((h) => dns.promises.lookup(h, { all: true, verbatim: true }).then((rows) => rows.map((r) => r.address)));
    const ips = await Promise.race([
      Promise.resolve().then(() => fn(hostname)),
      new Promise((_, reject) => { timer = setTimeout(() => reject(new Error('lookup timeout')), LOOKUP_TIMEOUT_MS); }),
    ]);
    return Array.isArray(ips) ? ips.map(String).filter(Boolean) : [];
  } catch {
    return [];
  } finally {
    if (timer) clearTimeout(timer);
  }
}

/** Async wrapper used at tool-call time: performs live DNS resolution whenever a `public` source requires an address check. */
async function touchesDiaryPlaceAsync(name, rawArgs, storage, opts = {}) {
  let args;
  try { args = rawArgs ? JSON.parse(rawArgs) : {}; } catch { return false; }
  if (typeof args !== 'object' || args === null || Array.isArray(args)) return false;
  let at;
  try { at = storage(); } catch { return true; }
  if (at?.kind === 'local') return false;
  if (!needsAddressCheck(opts.source)) {
    return touchesDiaryPlace(name, rawArgs, () => at, opts);
  }
  const url = opts.source && typeof opts.source.url === 'string' ? opts.source.url : '';
  const targetHost = hostKey(url);
  if (!targetHost) return touchesDiaryPlace(name, rawArgs, () => at, { ...opts, resolvedIps: [] });
  const activeHost = hostKey(at && at.baseUrl);
  if (!activeHost) return touchesDiaryPlace(name, rawArgs, () => at, { ...opts, resolvedIps: [], storageIps: [] });
  const storedHosts = [...storageHosts(at)];
  if (!storedHosts.length || storedHosts.includes(targetHost)) {
    return touchesDiaryPlace(name, rawArgs, () => at, { ...opts, resolvedIps: [], storageIps: [] });
  }
  const resolveHostOrIp = async (h) => {
    const canonical = canonicalIpKey(h);
    return canonical ? [canonical] : resolveWithTimeout(h, opts.resolve);
  };
  const activeIps = await resolveHostOrIp(activeHost);
  if (!activeIps.length) {
    // Active storage DNS failure: fail closed to sees_files instead of skipping the storage-IP check.
    return touchesDiaryPlace(name, rawArgs, () => at, { ...opts, resolvedIps: [], storageIps: [] });
  }
  const formerHosts = storedHosts.filter((h) => h !== activeHost);
  const [resolvedIps, ...formerIpLists] = await Promise.all([
    resolveHostOrIp(targetHost),
    ...formerHosts.map((h) => resolveHostOrIp(h)),
  ]);
  const storageIps = [...activeIps, ...formerIpLists.flat()];
  return touchesDiaryPlace(name, rawArgs, () => at, { ...opts, resolvedIps, storageIps });
}

const UNMARKED_TEXT = 'ERROR: This tool was not run: it may reach your Diary folder, and this chat could not be marked as using the Diary. Nothing was read or changed.';

module.exports = {
  SOURCE_TABLE,
  FILE_ACCESS_VALUES,
  canonicalIpKey,
  normalizeFileAccess,
  isRelativeToBaseTool,
  notStorageHost,
  addressPublicAndNotStorage,
  classifySource,
  needsAddressCheck,
  touchesDiaryPlace,
  touchesDiaryPlaceAsync,
  UNMARKED_TEXT,
};
