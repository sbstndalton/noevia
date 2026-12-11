'use strict';
// The server is renaming its CSRF cookie from the old brand's `cowork_csrf` to `noevia_csrf`. The client reads the new
// name first and falls back to the old one, so writes keep working before, during and after that change. What the
// server receives does not change: the token always goes in the X-CSRF-Token header. Synthetic tokens only.
const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');

async function withApi(fn) {
  const { createServer } = require('./vite-ssr-server.cjs');
  const server = await createServer({ configFile: false, root: path.resolve(__dirname, '../..'), server: { middlewareMode: true }, appType: 'custom' });
  const originalFetch = globalThis.fetch;
  const hadDocument = 'document' in globalThis;
  const originalDocument = globalThis.document;
  globalThis.document = { cookie: '' };
  const calls = [];
  globalThis.fetch = async (input, init = {}) => {
    calls.push({ url: typeof input === 'string' ? input : input.url, method: (init.method || 'GET').toUpperCase(), headers: new Headers(init.headers) });
    return new Response('{}', { status: 200, headers: { 'Content-Type': 'application/json' } });
  };
  try {
    const api = await server.ssrLoadModule('/src/shared/api.ts');
    return await fn({ api, calls, setCookie: (value) => { globalThis.document.cookie = value; } });
  } finally {
    globalThis.fetch = originalFetch;
    if (hadDocument) globalThis.document = originalDocument; else delete globalThis.document;
    await server.close();
  }
}

test('the CSRF token is read from noevia_csrf first, then from the old cowork_csrf, and always sent as X-CSRF-Token', () => withApi(async ({ api, calls, setCookie }) => {
  const post = async () => { calls.length = 0; await api.apiFetch('/api/synthetic', { method: 'POST', body: '{}' }); return calls[0].headers.get('X-CSRF-Token'); };

  setCookie('cowork_csrf=old-only-token');
  assert.equal(api.csrfToken(), 'old-only-token', 'a server that still sets the old cookie works');
  assert.equal(await post(), 'old-only-token');

  setCookie('noevia_csrf=new-only-token');
  assert.equal(await post(), 'new-only-token', 'a server that sets only the new cookie works');

  setCookie('cowork_csrf=old-token; noevia_csrf=new-token');
  assert.equal(await post(), 'new-token', 'during the transition the new cookie wins');

  setCookie('other=1');
  assert.equal(await post(), null, 'no CSRF cookie: no header');

  setCookie('noevia_csrf=new-token');
  calls.length = 0;
  await api.apiFetch('/api/synthetic');
  assert.equal(calls[0].headers.get('X-CSRF-Token'), null, 'a read sends no token');
}));
