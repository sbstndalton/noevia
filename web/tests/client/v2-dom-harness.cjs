'use strict';
// Shared by the v2 admin and approvals tests: jsdom rendered through Vite's SSR pipeline with a fetch stub that
// records every request. jsdom is not a real browser: layout, focus rings and real network timing are not covered.
const path = require('node:path');
const ROOT = path.join(__dirname, '..', '..');

async function startServer() {
  const { createServer } = require('./vite-ssr-server.cjs');
  return createServer({ configFile: false, root: ROOT, server: { middlewareMode: true }, appType: 'custom', plugins: [(await import('@vitejs/plugin-react')).default()] });
}

const json = (body, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

/** `handler(rel, method, body, requests)` returns a Response, a plain object (sent as JSON) or undefined (404). */
async function withDom(server, { role = 'admin', hash = '#/chat', search = '', handler = () => undefined, language = 'en-GB' } = {}, fn) {
  const { JSDOM } = require('jsdom');
  const dom = new JSDOM('<!doctype html><html><body><div id="root"></div></body></html>', { url: `http://localhost/ui-v2.html${search}${hash}`, pretendToBeVisual: true });
  const w = dom.window;
  // The browser language decides the interface language when the account has no saved choice. jsdom says en-US; these tests read British English unless one asks otherwise.
  Object.defineProperty(w.navigator, 'languages', { value: [language], configurable: true });
  Object.defineProperty(w.navigator, 'language', { value: language, configurable: true });
  w.matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
  w.HTMLElement.prototype.scrollIntoView = () => {};
  w.HTMLElement.prototype.hasPointerCapture = () => false;
  w.HTMLElement.prototype.releasePointerCapture = () => {};
  const saved = {};
  const domNames = Object.getOwnPropertyNames(w).filter((k) => /^(HTML|SVG)\w*Element$|^(Element|Node|Event|MouseEvent|KeyboardEvent|MutationObserver|DocumentFragment|CustomEvent|FocusEvent|StorageEvent|HashChangeEvent|PointerEvent|File|FileReader|NodeFilter)$/.test(k));
  const names = ['window', 'document', 'localStorage', 'sessionStorage', 'navigator', 'fetch', 'Headers', 'ResizeObserver', 'IS_REACT_ACT_ENVIRONMENT', 'getComputedStyle', 'CSS', 'requestAnimationFrame', 'cancelAnimationFrame', ...domNames];
  for (const k of names) saved[k] = Object.getOwnPropertyDescriptor(global, k);
  Object.assign(global, { CSS: w.CSS || { escape: (v) => String(v).replace(/["\\]/g, '\\$&'), supports: () => true }, window: w, document: w.document, localStorage: w.localStorage, sessionStorage: w.sessionStorage, Headers: w.Headers, ResizeObserver: class { observe() {} unobserve() {} disconnect() {} }, IS_REACT_ACT_ENVIRONMENT: true, getComputedStyle: w.getComputedStyle.bind(w), requestAnimationFrame: (f) => setTimeout(f, 0), cancelAnimationFrame: clearTimeout });
  Object.defineProperty(global, 'navigator', { value: w.navigator, configurable: true, writable: true });
  for (const k of domNames) Object.defineProperty(global, k, { value: w[k], configurable: true, writable: true });
  const requests = [];
  global.fetch = async (input, init = {}) => {
    const rel = String(input).replace(/^https?:\/\/[^/]+/, '');
    const method = (init.method || 'GET').toUpperCase();
    let body;
    try { body = init.body ? JSON.parse(init.body) : undefined; } catch { body = init.body; }
    requests.push({ url: rel, method, body });
    const out = await handler(rel, method, body, requests);
    if (out instanceof Response) return out;
    return out === undefined ? json({}, 404) : json(out);
  };
  const React = require('react');
  const { createRoot } = require('react-dom/client');
  const { act } = React;
  const root = createRoot(w.document.getElementById('root'));
  const ssr = (p) => server.ssrLoadModule(p);
  // The tab's account binding is module state that outlives one test's window: a test starts as a tab that is bound to nobody (#1643).
  (await ssr('/src/shared/account-session.ts')).releaseTabAccount();
  const { SessionContext } = await ssr('/src/v2/data/session.tsx');
  const { ShellContext } = await ssr('/src/v2/shell/shell-context.tsx');
  const shell = { isMobile: false, isTablet: false, inspectorOpen: false, setInspectorOpen() {}, openHistory() {}, openSettings() {}, layout: {}, setLayout() {} };
  const session = { user: { id: 'u1', username: 'someone', displayName: 'Someone', role }, signOut: async () => {}, setDiaryEnabled() {} };
  // The real SessionProvider tells the Code request helpers who this is; the harness mounts the context directly, so it does the same.
  (await ssr('/src/shared/code/api.ts')).setCodeActor(role === 'admin');
  const settle = async (ms = 60) => {
    await act(async () => { await new Promise((r) => setTimeout(r, ms)); });
    // A screen fetched on first use (React.lazy, src/v2/shell/lazy.tsx) shows its Loading note until its chunk arrives; on a busy machine that takes longer than any fixed pause.
    for (let i = 0; i < 120 && w.document.querySelector('[data-lazy-loading]'); i++) await act(async () => { await new Promise((r) => setTimeout(r, 25)); });
  };
  // Wait for an outcome instead of sleeping a fixed time: a loaded build machine runs lazy chunks and retry timers late (#160).
  // Returns the first truthy value of `check()`; throws after `timeout` ms so a real failure still reads as one.
  const waitFor = async (check, { timeout = 15000, interval = 50, what = 'the expected state' } = {}) => {
    for (const end = Date.now() + timeout; ; ) {
      const v = check();
      if (v) return v;
      if (Date.now() >= end) throw new Error(`timed out after ${timeout} ms waiting for ${what}`);
      await settle(interval);
    }
  };
  const mount = async (el) => { await act(async () => { root.render(React.createElement(SessionContext.Provider, { value: session }, React.createElement(ShellContext.Provider, { value: shell }, el))); }); if (w.document.querySelector('[data-lazy-loading]')) await settle(0); };
  const q = (sel) => w.document.querySelector(sel);
  const qa = (sel) => [...w.document.querySelectorAll(sel)];
  const byText = (sel, text) => qa(sel).find((n) => n.textContent.includes(text));
  const click = async (el) => { await act(async () => { el.dispatchEvent(new w.MouseEvent('click', { bubbles: true, cancelable: true })); }); if (w.document.querySelector('[data-lazy-loading]')) await settle(0); };
  const setValue = (el, value) => act(async () => {
    const proto = el instanceof w.HTMLTextAreaElement ? w.HTMLTextAreaElement.prototype : w.HTMLInputElement.prototype;
    Object.getOwnPropertyDescriptor(proto, 'value').set.call(el, value);
    el.dispatchEvent(new w.Event('input', { bubbles: true }));
  });
  try { return await fn({ React, ssr, mount, settle, waitFor, q, qa, byText, click, setValue, text: () => w.document.body.textContent, requests, w, act }); }
  finally {
    await act(async () => { root.unmount(); });
    for (const [k, d] of Object.entries(saved)) { if (d) Object.defineProperty(global, k, d); else delete global[k]; }
    dom.window.close();
  }
}

module.exports = { startServer, withDom, json };
