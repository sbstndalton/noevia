'use strict';
// Goal Item 72 — Separate-origin Diary handover client tests.
// Uses strictly RFC 2606 example domains and synthetic tokens (never real Diary paths or hostnames).
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const WEB_ROOT = path.resolve(__dirname, '../..');
const SRC = path.join(WEB_ROOT, 'src');

const APP_ORIGIN = 'https://app.example.test';
const DIARY_ORIGIN = 'https://diary.example.test';
const VALID_TICKET = 'AbCdEf0123456789._~-xyzXYZ_0123456789';
const VALID_HANDOVER_URL = `${DIARY_ORIGIN}/diary/_handover#${VALID_TICKET}`;
const VAULT_CSRF = 'V'.repeat(43);
const PUBLIC_CSRF = 'P'.repeat(43);
const LEGACY_CSRF = 'L'.repeat(43);

async function withModules(fn) {
  const { createServer } = require('./vite-ssr-server.cjs');
  const server = await createServer({
    configFile: false,
    root: WEB_ROOT,
    server: { middlewareMode: true },
    appType: 'custom',
  });

  const saved = {
    fetch: globalThis.fetch,
    document: globalThis.document,
    hasDocument: 'document' in globalThis,
    window: globalThis.window,
    hasWindow: 'window' in globalThis,
    localStorage: globalThis.localStorage,
    hasLocalStorage: 'localStorage' in globalThis,
    sessionStorage: globalThis.sessionStorage,
    hasSessionStorage: 'sessionStorage' in globalThis,
    consoleLog: console.log,
    consoleInfo: console.info,
    consoleWarn: console.warn,
    consoleError: console.error,
    consoleDebug: console.debug,
  };

  const sink = {
    console: [],
    local: [],
    session: [],
  };

  const recordConsole = (level) => (...args) => {
    sink.console.push({ level, text: args.map((a) => String(a)).join(' ') });
  };

  console.log = recordConsole('log');
  console.info = recordConsole('info');
  console.warn = recordConsole('warn');
  console.error = recordConsole('error');
  console.debug = recordConsole('debug');

  globalThis.document = { cookie: '' };
  globalThis.window = {
    location: { origin: APP_ORIGIN, pathname: '/' },
    dispatchEvent() {},
  };
  globalThis.localStorage = {
    getItem: (k) => { sink.local.push(`get:${k}`); return null; },
    setItem: (k, v) => { sink.local.push(`set:${k}=${v}`); },
    removeItem: (k) => { sink.local.push(`del:${k}`); },
    clear: () => { sink.local.push('clear'); },
  };
  globalThis.sessionStorage = {
    getItem: (k) => { sink.session.push(`get:${k}`); return null; },
    setItem: (k, v) => { sink.session.push(`set:${k}=${v}`); },
    removeItem: (k) => { sink.session.push(`del:${k}`); },
    clear: () => { sink.session.push('clear'); },
  };

  try {
    const handover = await server.ssrLoadModule('/src/v2/data/diary-handover.ts');
    const api = await server.ssrLoadModule('/src/shared/api.ts');
    return await fn({ handover, api, sink });
  } finally {
    globalThis.fetch = saved.fetch;
    if (saved.hasDocument) globalThis.document = saved.document; else delete globalThis.document;
    if (saved.hasWindow) globalThis.window = saved.window; else delete globalThis.window;
    if (saved.hasLocalStorage) globalThis.localStorage = saved.localStorage; else delete globalThis.localStorage;
    if (saved.hasSessionStorage) globalThis.sessionStorage = saved.sessionStorage; else delete globalThis.sessionStorage;
    console.log = saved.consoleLog;
    console.info = saved.consoleInfo;
    console.warn = saved.consoleWarn;
    console.error = saved.consoleError;
    console.debug = saved.consoleDebug;
    await server.close();
  }
}

function assertNoSecretLeak(sink, label) {
  const all = [
    ...sink.console.map((e) => e.text),
    ...sink.local,
    ...sink.session,
  ].join('\n');
  assert.equal(all.includes(VALID_TICKET), false, `${label}: ticket leaked into console/storage`);
  assert.equal(all.includes(VALID_HANDOVER_URL), false, `${label}: handoverUrl leaked into console/storage`);
  assert.equal(all.includes('/diary/_handover#'), false, `${label}: handover fragment leaked into console/storage`);
}

function jsonResp(status, body) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

test('validateDiaryHandoverTargetPath accepts valid /diary paths and rejects traversal/control/handover paths', () => withModules(async ({ handover }) => {
  for (const ok of ['/diary', '/diary/', '/diary/journal', '/diary/2027/01', '/diary/a_b-c']) {
    assert.equal(handover.validateDiaryHandoverTargetPath(ok), ok, `expected valid: ${ok}`);
  }
  const badList = [
    '',
    '/',
    '/chat',
    '/diaryx',
    '/diary/_handover',
    '/diary/_handover/sub',
    '/diary/../etc',
    '/diary//double',
    '/diary/a?x=1',
    '/diary/a#frag',
    '/diary/%2e%2e',
    '/diary/a\\b',
    '/diary/a b',
    ' /diary',
    '/diary ',
    '/diary/\u0000',
    '/diary/\u200b',
    `/diary/${'a'.repeat(260)}`,
    null,
    123,
  ];
  for (const bad of badList) {
    assert.equal(handover.validateDiaryHandoverTargetPath(bad), null, `expected rejected: ${String(bad)}`);
  }
}));

test('validateDiaryHandoverUrl enforces strict separate-origin HTTPS /diary/_handover#<ticket>', () => withModules(async ({ handover }) => {
  assert.equal(handover.validateDiaryHandoverUrl(VALID_HANDOVER_URL, APP_ORIGIN), VALID_HANDOVER_URL);
  assert.equal(
    handover.validateDiaryHandoverUrl(`${DIARY_ORIGIN}:8443/diary/_handover#${VALID_TICKET}`, APP_ORIGIN),
    `${DIARY_ORIGIN}:8443/diary/_handover#${VALID_TICKET}`,
  );

  const adversarial = [
    // Same-origin MUST fail closed
    `${APP_ORIGIN}/diary/_handover#${VALID_TICKET}`,
    `${APP_ORIGIN.toUpperCase()}/diary/_handover#${VALID_TICKET}`,
    // Non-HTTPS schemes
    `http://diary.example.test/diary/_handover#${VALID_TICKET}`,
    `javascript:alert(1)//#${VALID_TICKET}`,
    `data:text/html,hi#${VALID_TICKET}`,
    `blob:${DIARY_ORIGIN}/1234567890abcdef`,
    `/diary/_handover#${VALID_TICKET}`,
    // Userinfo
    `https://user:pass@diary.example.test/diary/_handover#${VALID_TICKET}`,
    `https://user@diary.example.test/diary/_handover#${VALID_TICKET}`,
    // Wrong path / query string
    `${DIARY_ORIGIN}/diary#${VALID_TICKET}`,
    `${DIARY_ORIGIN}/diary/_handover/extra#${VALID_TICKET}`,
    `${DIARY_ORIGIN}/diary/_handover?next=/#${VALID_TICKET}`,
    `${DIARY_ORIGIN}/diary/_handover?a=1#${VALID_TICKET}`,
    // Ticket validation
    `${DIARY_ORIGIN}/diary/_handover`,
    `${DIARY_ORIGIN}/diary/_handover#`,
    `${DIARY_ORIGIN}/diary/_handover#short`,
    `${DIARY_ORIGIN}/diary/_handover#${'a'.repeat(513)}`,
    `${DIARY_ORIGIN}/diary/_handover#bad ticket with spaces!!`,
    `${DIARY_ORIGIN}/diary/_handover#ticket%20encoded12345`,
    // Whitespace / control / invisible / oversized
    ` ${VALID_HANDOVER_URL}`,
    `${VALID_HANDOVER_URL} `,
    `${VALID_HANDOVER_URL}\n`,
    `${DIARY_ORIGIN}/diary/_handover#${VALID_TICKET}\u200b`,
    `${DIARY_ORIGIN}/diary/_handover#${VALID_TICKET}\u0000`,
    `https://${'a'.repeat(2040)}.example.test/diary/_handover#${VALID_TICKET}`,
    '',
    null,
    undefined,
    42,
  ];
  for (const bad of adversarial) {
    assert.equal(handover.validateDiaryHandoverUrl(bad, APP_ORIGIN), null, `expected rejected: ${String(bad).slice(0, 80)}`);
  }
  // Opaque/invalid currentOrigin fails closed
  assert.equal(handover.validateDiaryHandoverUrl(VALID_HANDOVER_URL, 'null'), null);
  assert.equal(handover.validateDiaryHandoverUrl(VALID_HANDOVER_URL, 'not-a-url'), null);
}));

test('mintDiaryHandover maps status codes, rejects poisoned payloads, and never leaks tickets', () => withModules(async ({ handover, sink }) => {
  // Invalid targetPath rejects without invoking fetch
  let called = false;
  const badTarget = await handover.mintDiaryHandover({
    targetPath: '/diary/../secret',
    currentOrigin: APP_ORIGIN,
    fetchImpl: async () => { called = true; return jsonResp(200, {}); },
  });
  assert.deepEqual(badTarget, { kind: 'error', reason: 'invalid_target' });
  assert.equal(called, false);

  // 404 -> disabled (Option A OFF seamless fallback)
  const calls = [];
  const offRes = await handover.mintDiaryHandover({
    targetPath: '/diary',
    currentOrigin: APP_ORIGIN,
    fetchImpl: async (url, init) => {
      calls.push({ url, init });
      return jsonResp(404, { error: 'not_found' });
    },
  });
  assert.deepEqual(offRes, { kind: 'disabled' });
  assert.equal(calls.length, 1);
  assert.equal(calls[0].url, '/api/diary/handover');
  assert.equal(calls[0].init.method, 'POST');
  assert.equal(calls[0].init.credentials, 'same-origin');
  assert.equal(calls[0].init.cache, 'no-store');
  assert.deepEqual(JSON.parse(calls[0].init.body), { targetPath: '/diary' });

  // 200 valid
  const expiresAtMs = 1_800_000_015_000;
  const okRes = await handover.mintDiaryHandover({
    targetPath: '/diary',
    currentOrigin: APP_ORIGIN,
    fetchImpl: async () => jsonResp(200, { ok: true, handoverUrl: VALID_HANDOVER_URL, expiresAtMs }),
  });
  assert.deepEqual(okRes, { kind: 'ready', handoverUrl: VALID_HANDOVER_URL, expiresAtMs });
  assertNoSecretLeak(sink, '200-ready');

  // 403 step_up_required
  const stepUpRes = await handover.mintDiaryHandover({
    currentOrigin: APP_ORIGIN,
    fetchImpl: async () => jsonResp(403, { error: 'step_up_required', code: 'step_up_required' }),
  });
  assert.deepEqual(stepUpRes, { kind: 'step_up_required' });

  // 403 diary_disabled
  const disabledRes = await handover.mintDiaryHandover({
    currentOrigin: APP_ORIGIN,
    fetchImpl: async () => jsonResp(403, { error: 'diary_disabled', code: 'diary_disabled' }),
  });
  assert.deepEqual(disabledRes, { kind: 'diary_disabled' });

  // 403 other
  const other403 = await handover.mintDiaryHandover({
    currentOrigin: APP_ORIGIN,
    fetchImpl: async () => jsonResp(403, { error: 'forbidden_origin', code: 'forbidden_origin' }),
  });
  assert.deepEqual(other403, { kind: 'error', reason: 'http_error' });

  // 429 rate_limited
  const limitedRes = await handover.mintDiaryHandover({
    currentOrigin: APP_ORIGIN,
    fetchImpl: async () => jsonResp(429, { error: 'capacity_exceeded', code: 'capacity_exceeded' }),
  });
  assert.deepEqual(limitedRes, { kind: 'rate_limited' });

  // 401 unauthorized
  const unauthRes = await handover.mintDiaryHandover({
    currentOrigin: APP_ORIGIN,
    fetchImpl: async () => jsonResp(401, { error: 'unauthorized' }),
  });
  assert.deepEqual(unauthRes, { kind: 'unauthorized' });

  // 500 -> http_error
  const err500 = await handover.mintDiaryHandover({
    currentOrigin: APP_ORIGIN,
    fetchImpl: async () => jsonResp(500, { error: 'server_error' }),
  });
  assert.deepEqual(err500, { kind: 'error', reason: 'http_error' });

  // Poisoned / malformed 200 payloads
  const poisonedProto = JSON.parse(`{"ok":true,"handoverUrl":"${VALID_HANDOVER_URL}","expiresAtMs":1800000015000,"__proto__":{"polluted":true}}`);
  const poisonedCtor = JSON.parse(`{"ok":true,"handoverUrl":"${VALID_HANDOVER_URL}","expiresAtMs":1800000015000,"constructor":{}}`);
  const poisonedPrototype = JSON.parse(`{"ok":true,"handoverUrl":"${VALID_HANDOVER_URL}","expiresAtMs":1800000015000,"prototype":{}}`);
  const badPayloads = [
    poisonedProto,
    poisonedCtor,
    poisonedPrototype,
    [],
    null,
    { ok: false, handoverUrl: VALID_HANDOVER_URL, expiresAtMs },
    { ok: 'true', handoverUrl: VALID_HANDOVER_URL, expiresAtMs },
    { ok: true, handoverUrl: VALID_HANDOVER_URL, expiresAtMs: -0 },
    { ok: true, handoverUrl: VALID_HANDOVER_URL, expiresAtMs: 0 },
    { ok: true, handoverUrl: VALID_HANDOVER_URL, expiresAtMs: -10 },
    { ok: true, handoverUrl: VALID_HANDOVER_URL, expiresAtMs: 1.5 },
    { ok: true, handoverUrl: VALID_HANDOVER_URL, expiresAtMs: Number.MAX_SAFE_INTEGER + 1 },
    { ok: true, handoverUrl: `${APP_ORIGIN}/diary/_handover#${VALID_TICKET}`, expiresAtMs },
    { ok: true, handoverUrl: `http://diary.example.test/diary/_handover#${VALID_TICKET}`, expiresAtMs },
  ];
  for (const payload of badPayloads) {
    const res = await handover.mintDiaryHandover({
      currentOrigin: APP_ORIGIN,
      fetchImpl: async () => jsonResp(200, payload),
    });
    assert.deepEqual(res, { kind: 'error', reason: 'invalid_response' }, `expected invalid_response for ${JSON.stringify(payload)}`);
    assert.equal(JSON.stringify(res).includes(VALID_TICKET), false);
    assert.equal(JSON.stringify(res).includes(VALID_HANDOVER_URL), false);
  }
  assert.equal(({}).polluted, undefined, 'prototype must not be polluted');

  // Abort & network errors
  const ctrl = new AbortController();
  ctrl.abort();
  const aborted = await handover.mintDiaryHandover({
    currentOrigin: APP_ORIGIN,
    signal: ctrl.signal,
    fetchImpl: async () => { throw new DOMException('aborted', 'AbortError'); },
  });
  assert.deepEqual(aborted, { kind: 'error', reason: 'aborted' });

  const netErr = await handover.mintDiaryHandover({
    currentOrigin: APP_ORIGIN,
    fetchImpl: async () => { throw new Error(`boom ${VALID_HANDOVER_URL}`); },
  });
  assert.deepEqual(netErr, { kind: 'error', reason: 'network' });
  assert.equal(JSON.stringify(netErr).includes(VALID_TICKET), false);

  assertNoSecretLeak(sink, 'end-of-mint-test');
}));

test('lockDiaryVault posts to /api/diary/lock with same-origin no-store and handles errors', () => withModules(async ({ handover, api }) => {
  const calls = [];
  globalThis.document.cookie = `__Host-noevia_diary_csrf=${VAULT_CSRF}`;
  globalThis.fetch = async (url, init = {}) => {
    calls.push({ url, method: init.method, credentials: init.credentials, cache: init.cache, headers: new Headers(init.headers) });
    return jsonResp(200, { ok: true });
  };
  assert.equal(await handover.lockDiaryVault(api.apiFetch), true);
  assert.equal(calls.length, 1);
  assert.equal(calls[0].url, '/api/diary/lock');
  assert.equal(calls[0].method, 'POST');
  assert.equal(calls[0].credentials, 'same-origin');
  assert.equal(calls[0].cache, 'no-store');
  assert.equal(calls[0].headers.get('X-CSRF-Token'), VAULT_CSRF);

  assert.equal(await handover.lockDiaryVault(async () => jsonResp(401, { error: 'unauthorized' })), false);
  assert.equal(await handover.lockDiaryVault(async () => { throw new Error('offline'); }), false);
}));

test('csrfToken reads __Host-noevia_diary_csrf when __Host-noevia_csrf is absent and prefers __Host-noevia_csrf', () => withModules(async ({ api }) => {
  globalThis.document.cookie = `__Host-noevia_diary_csrf=${VAULT_CSRF}`;
  assert.equal(api.csrfToken(), VAULT_CSRF);

  globalThis.document.cookie = `__Host-noevia_diary_csrf=${VAULT_CSRF}; __Host-noevia_csrf=${PUBLIC_CSRF}`;
  assert.equal(api.csrfToken(), PUBLIC_CSRF);

  globalThis.document.cookie = `cowork_csrf=${LEGACY_CSRF}; __Host-noevia_diary_csrf=${VAULT_CSRF}`;
  assert.equal(api.csrfToken(), VAULT_CSRF);

  // Malformed or duplicated vault cookie fails closed without falling back to legacy cookie
  globalThis.document.cookie = `cowork_csrf=${LEGACY_CSRF}; __Host-noevia_diary_csrf=too-short`;
  assert.equal(api.csrfToken(), '');

  globalThis.document.cookie = `cowork_csrf=${LEGACY_CSRF}; __Host-noevia_diary_csrf=${VAULT_CSRF}; __Host-noevia_diary_csrf=${PUBLIC_CSRF}`;
  assert.equal(api.csrfToken(), '');
}));

test('isDiaryVaultOriginContext requires both valid vault CSRF cookie and /diary path', () => withModules(async ({ handover }) => {
  const validCookie = `__Host-noevia_diary_csrf=${VAULT_CSRF}`;
  assert.equal(handover.isDiaryVaultOriginContext({ pathname: '/diary' }, validCookie), true);
  assert.equal(handover.isDiaryVaultOriginContext({ pathname: '/diary/' }, validCookie), true);
  assert.equal(handover.isDiaryVaultOriginContext({ pathname: '/diary/files' }, validCookie), true);

  // Handover bootstrap route itself is excluded
  assert.equal(handover.isDiaryVaultOriginContext({ pathname: '/diary/_handover' }, validCookie), false);

  // Non-Diary paths never enter vault context even with cookie
  assert.equal(handover.isDiaryVaultOriginContext({ pathname: '/' }, validCookie), false);
  assert.equal(handover.isDiaryVaultOriginContext({ pathname: '/chat' }, validCookie), false);
  assert.equal(handover.isDiaryVaultOriginContext({ pathname: '/diaryx' }, validCookie), false);

  // Missing, malformed, or duplicated cookie never enters vault context
  assert.equal(handover.isDiaryVaultOriginContext({ pathname: '/diary' }, ''), false);
  assert.equal(handover.isDiaryVaultOriginContext({ pathname: '/diary' }, `__Host-noevia_csrf=${PUBLIC_CSRF}`), false);
  assert.equal(handover.isDiaryVaultOriginContext({ pathname: '/diary' }, '__Host-noevia_diary_csrf=short'), false);
  assert.equal(handover.isDiaryVaultOriginContext({ pathname: '/diary' }, `${validCookie}; ${validCookie}`), false);
}));

test('DiaryOriginHost, DiaryVaultShell, AppShell, and main.tsx preserve isolation invariants', () => {
  const hostSrc = fs.readFileSync(path.join(SRC, 'v2/next/diary/DiaryOriginHost.tsx'), 'utf8');
  const vaultSrc = fs.readFileSync(path.join(SRC, 'v2/shell/DiaryVaultShell.tsx'), 'utf8');
  const shellSrc = fs.readFileSync(path.join(SRC, 'v2/shell/AppShell.tsx'), 'utf8');
  const mainSrc = fs.readFileSync(path.join(SRC, 'v2/main.tsx'), 'utf8');
  const handoverSrc = fs.readFileSync(path.join(SRC, 'v2/data/diary-handover.ts'), 'utf8');
  const cssSrc = fs.readFileSync(path.join(SRC, 'v2/next/diary/diary-next.css'), 'utf8');

  // DiaryOriginHost: imperative iframe.src assignment, immediate ref drop, localized title, referrerPolicy="no-referrer", about:blank cleanup, passkey + password fallback
  assert.match(hostSrc, /referrerPolicy="no-referrer"/);
  assert.match(hostSrc, /frame\.src\s*=\s*url;\s*pendingUrlRef\.current\s*=\s*null;/);
  assert.match(hostSrc, /title=\{t\('shell\.nav\.diary'\)\}/);
  assert.doesNotMatch(hostSrc, /title="Diary"/);
  assert.match(hostSrc, /iframeRef\.current\.src\s*=\s*'about:blank'/);
  assert.match(hostSrc, /signInWithPasskey\(/);
  assert.match(hostSrc, /passwordLogin\(/);
  assert.match(hostSrc, /mfaLogin\(/);
  assert.doesNotMatch(hostSrc, /localStorage|sessionStorage|console\./);
  assert.doesNotMatch(hostSrc, /data-handover|data-ticket|src=\{/);

  // DiaryOriginHost/Vault CSS: every var(--nx-*) on base (non-data-front="next") rules has an explicit fallback; radii use --radius-* base tokens + html[data-front="next"] --nx-radius-* overrides
  const originCssStart = cssSrc.indexOf('.nd-origin-host');
  assert.ok(originCssStart > 0, 'missing .nd-origin-host CSS section');
  const originCssBlock = cssSrc.slice(originCssStart);
  const originBaseRules = originCssBlock.replace(/html\[data-front="next"\][^{]*\{[^}]*\}/g, '');
  const nxUsages = [...originBaseRules.matchAll(/var\(--nx-[a-z0-9-]+([^)]*)\)/g)];
  assert.ok(nxUsages.length > 0, 'expected var(--nx-*) usages in origin/vault base CSS');
  for (const m of nxUsages) {
    assert.ok(m[1].startsWith(', '), `var(--nx-*) without fallback in origin/vault base CSS: ${m[0]}`);
  }
  assert.match(originCssBlock, /\.nd-origin-card\s*\{[^}]*border-radius:\s*var\(--radius-lg\)/);
  assert.match(originCssBlock, /html\[data-front="next"\]\s+\.nd-origin-card\s*\{[^}]*border-radius:\s*var\(--nx-radius-card\)/);
  assert.match(originCssBlock, /\.nd-origin-input\s*\{[^}]*border-radius:\s*var\(--radius-md\)/);
  assert.match(originCssBlock, /\.nd-origin-btn\s*\{[^}]*border-radius:\s*var\(--radius-md\)/);
  assert.match(originCssBlock, /html\[data-front="next"\]\s+:is\(\.nd-origin-input,\s*\.nd-origin-btn\)\s*\{[^}]*border-radius:\s*var\(--nx-radius-chip\)/);
  assert.match(originCssBlock, /\.nd-origin-btn-main\s*\{[^}]*color:\s*var\(--accent-fg\)/);
  assert.match(originCssBlock, /html\[data-front="next"\]\s+\.nd-origin-btn-main\s*\{[^}]*color:\s*var\(--text\)/);
  assert.match(originCssBlock, /html\[data-front="next"\]\[data-theme="light"\]\s+\.nd-origin-heading\s*\{[^}]*text-shadow:\s*none/);
  assert.match(originCssBlock, /html\[data-front="next"\]\[data-theme="light"\]\s+\.nd-origin-btn-main\s*\{[^}]*box-shadow:\s*var\(--nx-edge/);

  // main.tsx: clean single ownPage binding without shadowing (keeps v2-first-load contract verbatim)
  assert.equal((mainSrc.match(/\bownPage\b/g) || []).length, 2, 'ownPage should only appear in its declaration and if (!ownPage) guard');
  assert.match(mainSrc, /const ownPage = devicePage \|\| continuePage;\nif \(!ownPage\) requestAnimationFrame\(\(\) => window\.setTimeout\(fetchAppAhead\)\);/);
  assert.doesNotMatch(mainSrc, /let ownPage\b/);

  // AppShell: data-noevia-release sits inside <div ref={phoneMenu.shell} ...>
  const shellOpenIdx = shellSrc.indexOf('<div ref={phoneMenu.shell}');
  const keepsLightsIdx = shellSrc.indexOf('<KeepsLights');
  const releaseSpanIdx = shellSrc.indexOf('data-noevia-release=""');
  assert.ok(shellOpenIdx > 0 && releaseSpanIdx > shellOpenIdx && releaseSpanIdx < keepsLightsIdx, 'data-noevia-release must be inside phoneMenu.shell');
  const betweenOpenAndRelease = shellSrc.slice(shellOpenIdx, releaseSpanIdx);
  const openDivs = (betweenOpenAndRelease.match(/<div\b/g) || []).length;
  const closeDivs = (betweenOpenAndRelease.match(/<\/div>/g) || []).length;
  assert.ok(openDivs > closeDivs, `data-noevia-release must sit inside phoneMenu.shell (open=${openDivs}, close=${closeDivs})`);

  // DiaryVaultShell: probes /api/diary/source, locks via lockDiaryVault, zero /api/auth or /api/profile calls
  const vaultCode = vaultSrc.replace(/\/\*[\s\S]*?\*\//g, '').replace(/(^|[^:])\/\/.*$/gm, '$1');
  const nextDiaryEn = fs.readFileSync(path.join(SRC, 'v2/i18n/nextDiary/en-GB.ts'), 'utf8');
  assert.match(vaultCode, /\/api\/diary\/source/);
  assert.match(vaultCode, /lockDiaryVault\(/);
  assert.match(vaultCode, /nextDiary\.vault\.lockedBody/);
  assert.match(nextDiaryEn, /"nextDiary\.vault\.lockedBody":\s*"Diary is locked\. Return to Noevia to unlock\."/);
  assert.doesNotMatch(vaultCode, /\/api\/auth\/|\/api\/profile/);

  // AppShell & main wiring
  assert.match(shellSrc, /case 'diary':\s*return <DiaryOriginHost>\{isNext\(\) \? <CoveredDiary \/> : <DiarySurface \/>\}<\/DiaryOriginHost>;/);
  assert.match(mainSrc, /isDiaryVaultOriginContext\(window\.location,\s*document\.cookie\)/);
  assert.match(mainSrc, /<DiaryVaultShell \/>/);

  // Zero hardcoded origins, LAN IPs, or private doc references across all new/edited code
  for (const [name, content] of [
    ['diary-handover.ts', handoverSrc],
    ['DiaryOriginHost.tsx', hostSrc],
    ['DiaryVaultShell.tsx', vaultSrc],
    ['diary-next.css', cssSrc],
  ]) {
    assert.doesNotMatch(content, /https?:\/\//i, `${name} must not hardcode URL origins`);
    assert.doesNotMatch(content, /\b\d{1,3}(?:\.\d{1,3}){3}\b/, `${name} must not hardcode IPv4 addresses`);
    assert.doesNotMatch(content, /internal-arch|private-doc/i, `${name} must not reference private docs`);
  }
});

test('visible release contract is wired cleanly with zero /version.json fetch on DiaryVaultShell', () => {
  const expectedRelease = fs.readFileSync(path.resolve(WEB_ROOT, '..', 'VERSION'), 'utf8').trim();
  const pkg = JSON.parse(fs.readFileSync(path.join(WEB_ROOT, 'package.json'), 'utf8'));
  const viteCfg = fs.readFileSync(path.join(WEB_ROOT, 'vite.v2.config.ts'), 'utf8');
  const globalDts = fs.readFileSync(path.join(SRC, 'global.d.ts'), 'utf8');
  const morePanes = fs.readFileSync(path.join(SRC, 'v2/shell/MorePanes.tsx'), 'utf8');
  const appShell = fs.readFileSync(path.join(SRC, 'v2/shell/AppShell.tsx'), 'utf8');
  const vaultShell = fs.readFileSync(path.join(SRC, 'v2/shell/DiaryVaultShell.tsx'), 'utf8');

  assert.equal(pkg.noeviaRelease, expectedRelease);
  assert.match(viteCfg, /__NOEVIA_BUILD__:\s*JSON\.stringify\(process\.env\.STAMP_VERSION \|\| pkg\.version\)/);
  assert.match(viteCfg, /__NOEVIA_RELEASE__:\s*JSON\.stringify\(process\.env\.NOEVIA_RELEASE_VERSION \|\| pkg\.noeviaRelease \|\| ''\)/);
  assert.match(globalDts, /declare const __NOEVIA_RELEASE__: string;/);
  assert.match(morePanes, /data-about-release=""/);
  assert.match(morePanes, /typeof __NOEVIA_RELEASE__ !== 'undefined' && __NOEVIA_RELEASE__/);
  assert.match(appShell, /data-noevia-release=""/);
  assert.match(appShell, /typeof __NOEVIA_RELEASE__ !== 'undefined' && __NOEVIA_RELEASE__/);
  assert.match(vaultShell, /data-noevia-release=""/);
  assert.match(vaultShell, /typeof __NOEVIA_RELEASE__ !== 'undefined' && __NOEVIA_RELEASE__/);
  assert.doesNotMatch(vaultShell, /version\.json/);
});
