'use strict';
// The workspace switcher (owner order 2026-12-09, spec §8): the Noevia | Hermes | n8n strip at the top of the shell, and the apps it opens on
// same-origin subpaths. A tab shows only while its subpath answers a health check through the person's own session; with no app up there is no strip.
// Pure rules are checked on src/v2/data/workspaces.ts, the strip itself in jsdom (v2-dom-harness.cjs). Synthetic only; no network.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const load = () => server.ssrLoadModule('/src/v2/data/workspaces.ts');
const res = (status, extra = {}) => ({ ok: status >= 200 && status < 300, status, redirected: false, url: '', ...extra });
const ALL_UP = { noevia: true, hermes: true, n8n: true };

test('the three workspaces are same-origin subpaths: no scheme, no host, no port', async () => {
  const W = await load();
  assert.deepEqual(W.WORKSPACES.map((w) => [w.id, w.path]), [['noevia', '/'], ['hermes', '/app/hermes/'], ['n8n', '/app/n8n/']]);
  for (const w of W.WORKSPACES) assert.match(w.path, /^\/[a-z0-9/]*$/, `${w.id} must be a plain absolute path`);
  assert.deepEqual(W.WORKSPACES.map((w) => w.key), ['1', '2', '3']);
});

test('a health check is up only on a 2xx answer that stays on the app\'s own subpath', async () => {
  const W = await load();
  const hermes = W.WORKSPACES.find((w) => w.id === 'hermes');
  const seen = [];
  const answer = (r) => async (url, init) => { seen.push({ url, init }); return typeof r === 'function' ? r() : r; };
  assert.equal(await W.probeWorkspace(hermes, answer(res(200)), 500), true);
  assert.equal(seen[0].url, '/app/hermes/');
  assert.equal(seen[0].init.credentials, 'same-origin', 'the person\'s own Noevia session goes with it');
  assert.equal(await W.probeWorkspace(hermes, answer(res(404)), 500), false, 'not mounted');
  assert.equal(await W.probeWorkspace(hermes, answer(res(502)), 500), false, 'the app behind it is down');
  assert.equal(await W.probeWorkspace(hermes, answer(res(401)), 500), false, 'not signed in to it');
  assert.equal(await W.probeWorkspace(hermes, answer(res(200, { redirected: true, url: 'http://localhost/' })), 500), false, 'redirected out to Noevia\'s own page');
  assert.equal(await W.probeWorkspace(hermes, answer(res(200, { redirected: true, url: 'http://localhost/app/hermes/login' })), 500), true, 'a redirect inside the subpath is still the app');
  assert.equal(await W.probeWorkspace(hermes, async () => { throw new TypeError('network'); }, 500), false, 'a dropped connection is down, never thrown');
});

test('a gateway that answers an app\'s subpath with Noevia\'s own page is not serving the app', async () => {
  const W = await load();
  const hermes = W.WORKSPACES.find((w) => w.id === 'hermes');
  const page = (html, headers = {}) => ({ ...res(200), headers: { get: (k) => headers[k.toLowerCase()] ?? null }, text: async () => html });
  const spa = `<!doctype html><meta name="noevia-shell" content="v2"><div id="root"></div>`;
  assert.equal(await W.probeWorkspace(hermes, async () => page(spa), 500), false, 'a 200 rewrite to the Noevia page, no redirect');
  assert.equal(await W.probeWorkspace(hermes, async () => page('<!doctype html><title>Hermes</title>'), 500), true, 'an app page');
  assert.equal(await W.probeWorkspace(hermes, async () => page(spa, { 'x-noevia-workspace': 'hermes' }), 500), true, 'the gateway names the app');
  assert.equal(await W.probeWorkspace(hermes, async () => page('<title>x</title>', { 'x-noevia-workspace': 'n8n' }), 500), false, 'the gateway names another app');
  assert.equal(await W.probeWorkspace(hermes, async () => page('<title>x</title>', {}), 500, 'http://localhost') , true);
  assert.equal(await W.probeWorkspace(hermes, async () => ({ ...res(200, { redirected: true, url: 'https://elsewhere.example/app/hermes/' }), text: async () => '' }), 500, 'http://localhost'), false, 'same path on another origin');
});

test('a check that never answers is down after the timeout', async () => {
  const W = await load();
  const n8n = W.WORKSPACES.find((w) => w.id === 'n8n');
  const hang = (url, init) => new Promise((_, reject) => init.signal.addEventListener('abort', () => reject(new Error('aborted'))));
  const t0 = Date.now();
  assert.equal(await W.probeWorkspace(n8n, hang, 80), false);
  assert.ok(Date.now() - t0 < 2000);
});

test('probeAll asks each app once and never asks about Noevia', async () => {
  const W = await load();
  const asked = [];
  const health = await W.probeAll(async (url) => { asked.push(url); return url === '/app/n8n/' ? res(200) : res(404); }, 500);
  assert.deepEqual(asked.sort(), ['/app/hermes/', '/app/n8n/']);
  assert.deepEqual(health, { noevia: true, hermes: false, n8n: true });
});

test('#3777 probeAll asks only the apps it is told are offered; none offered means no request at all', async () => {
  const W = await load();
  const asked = [];
  const fetcher = async (url) => { asked.push(url); return res(200); };
  const onlyN8n = await W.probeAll(fetcher, 500, ['n8n']);
  assert.deepEqual(asked, ['/app/n8n/']);
  assert.deepEqual(onlyN8n, { noevia: true, hermes: false, n8n: true });
  asked.length = 0;
  const none = await W.probeAll(fetcher, 500, []);
  assert.deepEqual(asked, [], 'nothing offered, nothing asked');
  assert.deepEqual(none, W.NO_APPS_UP);
});

test('#3777 an app is offered only when the server flag for it is on', async () => {
  const W = await load();
  assert.deepEqual(W.offeredWorkspaces({}), []);
  assert.deepEqual(W.offeredWorkspaces({ workspaceN8n: true }), ['n8n']);
  assert.deepEqual(W.offeredWorkspaces({ workspaceHermes: true, workspaceN8n: false }), ['hermes']);
  assert.deepEqual(W.offeredWorkspaces({ workspaceHermes: 'yes' }), [], 'only a real true counts');
});

test('#3777 the health hook asks nothing until the server has said, and nothing for an empty offer', async () => {
  await withDom(server, {}, async (d) => {
    const { useWorkspaceHealth } = await d.ssr('/src/v2/shell/WorkspaceBar.tsx');
    const seen = [];
    const probe = async (offered) => { seen.push(offered); return { noevia: true, hermes: false, n8n: true }; };
    function Probe({ offered }) { const { health, settled } = useWorkspaceHealth(probe, offered); return d.React.createElement('p', { id: 'h' }, `${settled}:${health.n8n}`); }
    await d.mount(d.React.createElement(Probe, { offered: null }));
    assert.equal(seen.length, 0, 'unknown offer: no request');
    assert.equal(d.q('#h').textContent, 'false:false');
    await d.mount(d.React.createElement(Probe, { offered: [] }));
    await d.waitFor(() => d.q('#h').textContent === 'true:false', { what: 'settled with no apps' });
    assert.equal(seen.length, 0, 'empty offer: no request');
    await d.mount(d.React.createElement(Probe, { offered: ['n8n'] }));
    await d.waitFor(() => d.q('#h').textContent === 'true:true', { what: 'the offered app answered' });
    assert.deepEqual(seen, [['n8n']]);
  });
});

test('tabs: none with no app up; Noevia plus only the apps that answered otherwise', async () => {
  const W = await load();
  assert.deepEqual(W.visibleWorkspaces(W.NO_APPS_UP), []);
  assert.deepEqual(W.visibleWorkspaces({ noevia: true, hermes: true, n8n: false }).map((w) => w.id), ['noevia', 'hermes']);
  assert.deepEqual(W.visibleWorkspaces({ noevia: true, hermes: false, n8n: true }).map((w) => w.id), ['noevia', 'n8n']);
  assert.deepEqual(W.visibleWorkspaces(ALL_UP).map((w) => w.id), ['noevia', 'hermes', 'n8n']);
});

test('addresses: #/workspace/<app> names an app; anything else, and an unknown name, names none', async () => {
  const W = await load();
  assert.equal(W.workspaceFromHash('#/workspace/hermes'), 'hermes');
  assert.equal(W.workspaceFromHash('#/workspace/n8n'), 'n8n');
  assert.equal(W.workspaceFromHash('#/workspace/noevia'), null);
  assert.equal(W.workspaceFromHash('#/workspace/vault'), null);
  assert.equal(W.workspaceFromHash('#/chat/abc'), null);
  assert.equal(W.workspaceFromHash(''), null);
  assert.equal(W.workspaceHash('hermes'), '#/workspace/hermes');
  assert.equal(W.isWorkspaceHash('#/workspace/anything'), true);
  assert.equal(W.isWorkspaceHash('#/workspaces'), false);
});

test('keyboard: Alt + 1/2/3 only; Ctrl, Cmd and Shift combinations are left to the browser', async () => {
  const W = await load();
  const key = (o) => W.workspaceForKey({ altKey: false, ctrlKey: false, metaKey: false, shiftKey: false, ...o });
  assert.equal(key({ altKey: true, code: 'Digit1', key: '¡' }), 'noevia', 'Option+1 on a Mac types another character; the code is what counts');
  assert.equal(key({ altKey: true, code: 'Digit2' }), 'hermes');
  assert.equal(key({ altKey: true, key: '3' }), 'n8n');
  assert.equal(key({ altKey: true, code: 'Digit4' }), null);
  assert.equal(key({ code: 'Digit2' }), null, 'a plain digit is typing');
  assert.equal(key({ ctrlKey: true, code: 'Digit2' }), null);
  assert.equal(key({ metaKey: true, code: 'Digit2' }), null);
  assert.equal(key({ altKey: true, ctrlKey: true, code: 'Digit2' }), null, 'AltGr on Windows is Ctrl+Alt');
  assert.equal(key({ altKey: true, shiftKey: true, code: 'Digit2' }), null);
  assert.equal(key({ altKey: true, code: 'Digit2', getModifierState: (k) => k === 'AltGraph' }), null, 'AltGraph types a character');
});

async function bar(d, { health, active = 'noevia', isMobile = false }) {
  const { WorkspaceBar } = await d.ssr('/src/v2/shell/WorkspaceBar.tsx');
  const picked = [];
  await d.mount(d.React.createElement(WorkspaceBar, { health, active, onPick: (id) => picked.push(id), isMobile }));
  await d.settle(30);
  return picked;
}
const tabs = (d) => d.qa('[data-workspace]').map((b) => b.getAttribute('data-workspace'));

test('the strip is absent while no app answers (the shell looks as it always did)', async () => {
  await withDom(server, {}, async (d) => {
    await bar(d, { health: { noevia: true, hermes: false, n8n: false } });
    assert.equal(d.q('[data-workspace-bar]'), null);
    assert.equal(d.text().trim(), '');
  });
});

test('the strip shows Noevia and each app that answered, marks the open one, and picking one tells the shell', async () => {
  await withDom(server, {}, async (d) => {
    const picked = await bar(d, { health: { noevia: true, hermes: true, n8n: false }, active: 'hermes' });
    assert.deepEqual(tabs(d), ['noevia', 'hermes']);
    assert.equal(d.q('[data-workspace="hermes"]').getAttribute('aria-current'), 'page');
    assert.equal(d.q('[data-workspace="noevia"]').getAttribute('aria-current'), null);
    assert.equal(d.q('nav').getAttribute('aria-label'), 'Workspaces');
    assert.match(d.q('[data-workspace="hermes"]').getAttribute('title'), /Alt\+2/);
    await d.click(d.q('[data-workspace="noevia"]'));
    assert.deepEqual(picked, ['noevia']);
  });
});

test('"Open in a new tab" is only on an open app, points at its own subpath, and never at a raw port', async () => {
  await withDom(server, {}, async (d) => {
    await bar(d, { health: ALL_UP, active: 'noevia' });
    assert.equal(d.q('[data-workspace-new-tab]'), null, 'Noevia itself has no second tab to open');
  });
  await withDom(server, {}, async (d) => {
    await bar(d, { health: ALL_UP, active: 'n8n' });
    const a = d.q('[data-workspace-new-tab]');
    assert.equal(a.getAttribute('href'), '/app/n8n/');
    assert.equal(a.getAttribute('target'), '_blank');
    assert.match(a.getAttribute('rel'), /noopener/);
    assert.doesNotMatch(d.w.document.body.innerHTML, /:(18000|11434|18001|5678)\b/);
  });
});

test('on a phone the tabs are touch-sized and the link keeps its words for screen readers', async () => {
  await withDom(server, {}, async (d) => {
    await bar(d, { health: ALL_UP, active: 'hermes', isMobile: true });
    for (const b of d.qa('[data-workspace]')) assert.match(b.className, /min-h-touch/);
    assert.match(d.q('[data-workspace-new-tab] span').className, /sr-only/);
    assert.equal(d.q('[data-workspace-new-tab] span').textContent, 'Open in a new tab');
  });
});

test('the app frame is a same-origin iframe titled for the app, no raw port, and says it is deliberately unsandboxed', async () => {
  await withDom(server, {}, async (d) => {
    const { WorkspaceFrame } = await d.ssr('/src/v2/shell/WorkspaceBar.tsx');
    const W = await load();
    await d.mount(d.React.createElement(WorkspaceFrame, { workspace: W.WORKSPACES.find((w) => w.id === 'hermes') }));
    const f = d.q('iframe');
    assert.equal(f.getAttribute('src'), '/app/hermes/');
    assert.equal(f.getAttribute('title'), 'Hermes workspace');
    assert.equal(f.getAttribute('referrerpolicy'), 'same-origin');
    assert.equal(f.getAttribute('sandbox'), null, 'the apps need their own scripts and storage; isolation is the gateway\'s (own cookie path, CSP)');
    assert.doesNotMatch(f.getAttribute('src'), /:\d{4,5}/);
  });
});

test('the health hook starts with no app, asks, and shows what answered; a later answer replaces it', async () => {
  await withDom(server, {}, async (d) => {
    const { useWorkspaceHealth } = await d.ssr('/src/v2/shell/WorkspaceBar.tsx');
    const answers = [{ noevia: true, hermes: true, n8n: false }, { noevia: true, hermes: false, n8n: false }];
    let calls = 0;
    const probe = async () => answers[Math.min(calls++, answers.length - 1)];
    function Probe() { const { health, settled } = useWorkspaceHealth(probe); return d.React.createElement('p', { id: 'h' }, `${settled}:${health.hermes}:${health.n8n}`); }
    await d.mount(d.React.createElement(Probe));
    await d.waitFor(() => d.q('#h').textContent === 'true:true:false', { what: 'the first answer' });
    assert.equal(calls, 1);
    // Coming back to the tab asks again straight away.
    await d.act(async () => { d.w.document.dispatchEvent(new d.w.Event('visibilitychange')); });
    await d.waitFor(() => d.q('#h').textContent === 'true:false:false', { what: 'the second answer' });
    assert.equal(calls, 2);
  });
});

test('two checks never overlap: coming back to the tab during one does not start another, and a slow older answer cannot land last', async () => {
  await withDom(server, {}, async (d) => {
    const { useWorkspaceHealth } = await d.ssr('/src/v2/shell/WorkspaceBar.tsx');
    const pending = [];
    let calls = 0;
    const probe = () => new Promise((resolve) => { calls++; pending.push(resolve); });
    function Probe() { const { health, settled } = useWorkspaceHealth(probe); return d.React.createElement('p', { id: 'h' }, `${settled}:${health.hermes}`); }
    await d.mount(d.React.createElement(Probe));
    await d.act(async () => { d.w.document.dispatchEvent(new d.w.Event('visibilitychange')); d.w.document.dispatchEvent(new d.w.Event('visibilitychange')); });
    assert.equal(calls, 1, 'one check in flight');
    await d.act(async () => { pending[0]({ noevia: true, hermes: true, n8n: false }); });
    await d.waitFor(() => d.q('#h').textContent === 'true:true', { what: 'the answer' });
    await d.act(async () => { d.w.document.dispatchEvent(new d.w.Event('visibilitychange')); });
    assert.equal(calls, 2, 'a finished check allows the next');
  });
});

test('a key pressed inside the app frame reaches the shell\'s handler', async () => {
  await withDom(server, {}, async (d) => {
    const { WorkspaceFrame } = await d.ssr('/src/v2/shell/WorkspaceBar.tsx');
    const W = await load();
    const seen = [];
    await d.mount(d.React.createElement(WorkspaceFrame, { workspace: W.WORKSPACES.find((w) => w.id === 'n8n'), onKey: (e) => seen.push(e.code) }));
    const f = d.q('iframe');
    // jsdom does not load the frame; give it a window of its own and fire the load the browser would.
    const inner = new d.w.EventTarget();
    Object.defineProperty(f, 'contentWindow', { value: inner });
    await d.act(async () => { f.dispatchEvent(new d.w.Event('load')); });
    inner.dispatchEvent(Object.assign(new d.w.Event('keydown'), { code: 'Digit1' }));
    assert.deepEqual(seen, ['Digit1']);
  });
});
