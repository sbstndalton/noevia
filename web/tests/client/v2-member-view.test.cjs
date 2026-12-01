'use strict';
// What a MEMBER (not an administrator) sees: a read-only Models page, no server addresses in Settings > Integrations.
// Rendered in jsdom through Vite's SSR pipeline with a small fetch stub (same approach as v2-projects.test.cjs).
const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const ROOT = path.join(__dirname, '..', '..');

let server;
test.before(async () => {
  const { createServer } = require('./vite-ssr-server.cjs');
  server = await createServer({ configFile: false, root: ROOT, server: { middlewareMode: true }, appType: 'custom', plugins: [(await import('@vitejs/plugin-react')).default()] });
});
test.after(async () => { await server.close(); });
const ssr = (p) => server.ssrLoadModule(p);
const json = (body, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

async function withDom(role, routes, fn) {
  const { JSDOM } = require('jsdom');
  const dom = new JSDOM('<!doctype html><html><body><div id="root"></div></body></html>', { url: 'http://localhost/ui-v2.html#/engine', pretendToBeVisual: true });
  const w = dom.window;
  w.matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
  const saved = {};
  const domNames = Object.getOwnPropertyNames(w).filter((k) => /^(HTML|SVG)\w*Element$|^(Element|Node|Event|MouseEvent|KeyboardEvent|MutationObserver|DocumentFragment|CustomEvent|FocusEvent|StorageEvent|HashChangeEvent)$/.test(k));
  const names = ['window', 'document', 'localStorage', 'fetch', 'Headers', 'ResizeObserver', 'IS_REACT_ACT_ENVIRONMENT', 'getComputedStyle', 'requestAnimationFrame', 'cancelAnimationFrame', ...domNames];
  for (const k of names) saved[k] = Object.getOwnPropertyDescriptor(global, k);
  Object.assign(global, { window: w, document: w.document, localStorage: w.localStorage, Headers: w.Headers, ResizeObserver: class { observe() {} unobserve() {} disconnect() {} }, IS_REACT_ACT_ENVIRONMENT: true, getComputedStyle: w.getComputedStyle.bind(w), requestAnimationFrame: (f) => setTimeout(f, 0), cancelAnimationFrame: clearTimeout });
  for (const k of domNames) Object.defineProperty(global, k, { value: w[k], configurable: true, writable: true });
  const requests = [];
  global.fetch = async (input) => {
    const rel = String(input).replace(/^https?:\/\/[^/]+/, '');
    requests.push(rel);
    for (const [prefix, body] of Object.entries(routes).sort((a, b) => b[0].length - a[0].length)) if (rel.startsWith(prefix)) return json(body);
    return json({}, 404);
  };
  const React = require('react');
  const { createRoot } = require('react-dom/client');
  const { act } = React;
  const root = createRoot(w.document.getElementById('root'));
  const { SessionContext } = await ssr('/src/v2/data/session.tsx');
  const { ShellContext } = await ssr('/src/v2/shell/shell-context.tsx');
  const shell = { isMobile: false, isTablet: false, inspectorOpen: false, setInspectorOpen() {}, openHistory() {}, openSettings() {}, layout: {}, setLayout() {} };
  const session = { user: { id: 'u1', username: 'someone', role }, signOut: async () => {} };
  const mount = (el) => act(async () => { root.render(React.createElement(SessionContext.Provider, { value: session }, React.createElement(ShellContext.Provider, { value: shell }, el))); });
  const settle = (ms = 60) => act(async () => { await new Promise((r) => setTimeout(r, ms)); });
  try { return await fn({ React, mount, settle, text: () => w.document.body.textContent, requests, w }); }
  finally {
    await act(async () => { root.unmount(); });
    for (const [k, d] of Object.entries(saved)) { if (d) Object.defineProperty(global, k, d); else delete global[k]; }
    dom.window.close();
  }
}

const MODELS = [{ name: 'qwen-test', sizeGB: 4.1, maxContext: 32768, loaded: true, failed: false, labels: ['chatFast'] }];
const routes = { '/api/models': MODELS, '/api/stats': { up: true } };

test('a member sees a read-only Models page: Models and Usage tabs only, a plain note, no change links', async () => {
  await withDom('member', routes, async ({ React, mount, settle, text, w }) => {
    const { EngineSurface } = await ssr('/src/v2/surfaces/Engine.tsx');
    await mount(React.createElement(EngineSurface));
    await settle();
    const tabs = [...w.document.querySelectorAll('[role="tab"]')].map((t) => t.textContent.trim());
    assert.deepEqual(tabs, ['Models', 'Usage']);
    assert.match(text(), /Only an administrator can add or change them\./);
    assert.doesNotMatch(text(), /classic Models page/);
    assert.doesNotMatch(text(), /Local engine/);
  });
});

test('an administrator keeps all five tabs and the heading Local engine', async () => {
  await withDom('admin', routes, async ({ React, mount, settle, text, w }) => {
    const { EngineSurface } = await ssr('/src/v2/surfaces/Engine.tsx');
    await mount(React.createElement(EngineSurface));
    await settle();
    const tabs = [...w.document.querySelectorAll('[role="tab"]')].map((t) => t.textContent.trim());
    assert.deepEqual(tabs, ['Models', 'Downloads', 'Auto-tune', 'Machines', 'Usage']);
    assert.match(text(), /Local engine/);
  });
});

test('a member does not send the admin-only Engine requests on the Models page', async () => {
  await withDom('member', routes, async ({ React, mount, settle, requests }) => {
    const { EngineSurface } = await ssr('/src/v2/surfaces/Engine.tsx');
    await mount(React.createElement(EngineSurface));
    await settle();
    assert.equal(requests.some((r) => r.startsWith('/api/model-manager/downloads') || r.startsWith('/api/models/machines') || r.startsWith('/api/models/autotune')), false, requests.join(' '));
  });
});

const integrations = {
  '/api/integrations/storage': { kind: 'nextcloud', baseUrl: 'http://internal-nextcloud:8080', corpusRoot: '/Diary' },
  '/api/providers/chatgpt': { state: 'not-connected' },
  '/api/providers': { providers: [{ id: 'p1', label: 'Cloud model', baseUrl: 'http://llama:8080/v1', defaultModel: 'm1' }] },
  '/api/connectors': [],
};

for (const [role, shows] of [['member', false], ['admin', true]]) {
  test(`Settings > Integrations: server addresses are ${shows ? 'shown to' : 'hidden from'} a ${role} (#3480)`, async () => {
    await withDom(role, integrations, async ({ React, mount, settle, text }) => {
      const { IntegrationsPane } = await ssr('/src/v2/shell/SettingsPanes.tsx');
      await mount(React.createElement(IntegrationsPane));
      await settle(120);
      assert.match(text(), /Cloud model/, 'the provider row itself still shows');
      assert.equal(/llama:8080/.test(text()), shows);
      assert.equal(/internal-nextcloud/.test(text()), shows);
    });
  });
}
