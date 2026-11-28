'use strict';
// #2768: "Find my address" in Settings → Diary & storage (WebDAV kind). The button asks
// POST /api/integrations/storage/space with the typed fields; the server reads its LibreGraph drive
// list and answers the personal space's WebDAV address, which only fills the base URL field (Save
// keeps it). A server without one answers 404 storageSpaceNotOffered and the field stays as typed.
// Synthetic QA addresses and logins only.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

async function withModules(names, fn) {
  const { createServer } = require('./vite-ssr-server.cjs');
  const server = await createServer({ configFile: false, root: path.resolve(__dirname, '../..'), server: { middlewareMode: true }, appType: 'custom', plugins: [(await import('@vitejs/plugin-react')).default()] });
  const saved = { window: global.window, document: global.document, fetch: global.fetch };
  global.window = { dispatchEvent() {}, addEventListener() {}, removeEventListener() {}, matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }) };
  global.document = { cookie: '', documentElement: { dataset: {}, lang: '' } };
  try {
    const mods = [];
    for (const name of names) mods.push(await server.ssrLoadModule(name));
    return await fn(...mods);
  } finally {
    global.window = saved.window; global.document = saved.document; global.fetch = saved.fetch;
    await server.close();
  }
}

const SPACE = 'https://qa.storage.test/dav/spaces/1284d238-aa92-42ce-bdc4-0b0000009157$4c510ada-c86b-4815-8820-42cdf82c3d51';
const NOT_OFFERED = 'This server does not offer a space address; keep the address as typed.';
const json = (body, status) => new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });

test('findStorageSpace posts the typed fields to the space route and keeps the error code', () => withModules(['/src/api.ts'], async ({ findStorageSpace }) => {
  const calls = [];
  let reply;
  global.fetch = async (url, init) => { calls.push([String(url), init]); return reply(); };
  reply = () => json({ webDavUrl: SPACE }, 200);
  const body = { kind: 'webdav', baseUrl: 'https://qa.storage.test/remote.php/dav/files/qa-user/', username: 'qa-user', secret: 'qa-token', useSavedSecret: false };
  assert.deepEqual(await findStorageSpace(body), { webDavUrl: SPACE });
  assert.equal(calls.length, 1);
  assert.equal(calls[0][0], '/api/integrations/storage/space');
  assert.equal(calls[0][1].method, 'POST');
  assert.deepEqual(JSON.parse(calls[0][1].body), body);
  reply = () => json({ error: NOT_OFFERED, code: 'storageSpaceNotOffered' }, 404);
  await assert.rejects(findStorageSpace(body), (e) => e.code === 'storageSpaceNotOffered' && e.message === NOT_OFFERED);
  reply = () => json({ error: 'The server rejected this username or app password.', code: 'storageLoginRejected', status: 401 }, 400);
  await assert.rejects(findStorageSpace(body), (e) => e.code === 'storageLoginRejected');
}));

test('findSpaceAddress gives the address to fill in, or the text to show', () => withModules(['/src/components/StoragePicker.tsx'], async ({ findSpaceAddress }) => {
  const value = { kind: 'webdav', baseUrl: '  https://qa.storage.test/  ', username: 'qa-user', corpusRoot: 'Notes', secretConfigured: true };
  const sent = [];
  const answering = (answer) => async (body) => { sent.push(body); return answer(); };

  // Found: the address only, nothing else (the picker fills the field; Save keeps it).
  assert.deepEqual(await findSpaceAddress(answering(() => ({ webDavUrl: SPACE })), value, 'qa-token', 'webdav', 'refused'), { baseUrl: SPACE });
  assert.deepEqual(sent[0], { kind: 'webdav', baseUrl: 'https://qa.storage.test/', username: 'qa-user', secret: 'qa-token', useSavedSecret: false });
  // No secret typed: the saved one, under Test's rule (same kind as saved, a secret saved).
  await findSpaceAddress(answering(() => ({ webDavUrl: SPACE })), value, '', 'webdav', 'refused');
  assert.equal(sent[1].useSavedSecret, true);
  await findSpaceAddress(answering(() => ({ webDavUrl: SPACE })), value, '', 's3', 'refused');
  assert.equal(sent[2].useSavedSecret, false, 'another saved kind never lends its secret');

  // Not offered: the server's own text, shown under the field.
  const notOffered = Object.assign(new Error(NOT_OFFERED), { code: 'storageSpaceNotOffered' });
  assert.deepEqual(await findSpaceAddress(answering(() => { throw notOffered; }), value, 'qa-token', 'webdav', 'refused'), { problem: NOT_OFFERED });
  // A refused login: the screen's own wording for it.
  const rejected = Object.assign(new Error('The server rejected this username or app password.'), { code: 'storageLoginRejected' });
  assert.deepEqual(await findSpaceAddress(answering(() => { throw rejected; }), value, 'qa-token', 'webdav', 'refused'), { problem: 'refused' });
  // An answer without an address is not filled in.
  const empty = await findSpaceAddress(answering(() => ({})), value, 'qa-token', 'webdav', 'refused');
  assert.ok('problem' in empty && empty.problem, JSON.stringify(empty));
}));

test('the button is WebDAV-only, fills only the base URL field and shows its answer inline', () => {
  const src = fs.readFileSync(path.join(__dirname, '../../src/components/StoragePicker.tsx'), 'utf8');
  const button = src.match(/\{value\.kind === 'webdav' && \(\s*<div>\s*<button[\s\S]*?t\('storage\.findSpace'\)[\s\S]*?<\/div>\s*\)\}/);
  assert.ok(button, 'a Find my address button shown for the WebDAV kind');
  assert.match(button[0], /onClick=\{\(\) => void findSpace\(\)\}/);
  assert.match(button[0], /className="route-note" role=\{spaceNote\.error \? 'alert' : 'status'\}/);
  const finder = src.match(/const findSpace = async \(\) => \{[\s\S]*?\n {2}\};/);
  assert.ok(finder, 'findSpace handler');
  assert.match(finder[0], /patch\(\{ baseUrl: found\.baseUrl \}\)/);
  assert.doesNotMatch(finder[0], /saveStorage|onSaved/, 'finding an address saves nothing');
  // A field edited (or a kind switched) while the request was out is not overwritten.
  assert.match(finder[0], /valueRef\.current\.baseUrl !== asked \|\| valueRef\.current\.kind !== 'webdav'/);
  const enGB = fs.readFileSync(path.join(__dirname, '../../src/i18n/en-GB.ts'), 'utf8');
  for (const key of ['storage.findSpace', 'storage.findingSpace', 'storage.spaceFound', 'storage.loginRejected']) {
    assert.match(enGB, new RegExp(`'${key.replace(/[.]/g, '\\.')}':`), `${key} defined in en-GB.ts`);
  }
});
