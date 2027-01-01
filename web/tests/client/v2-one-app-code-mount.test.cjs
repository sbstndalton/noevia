'use strict';
// Unit & rendered DOM checks for Step 1B: H40 same-origin /t3/* bridge & real T3 Code host mount.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

const root = path.resolve(__dirname, '../..');
const read = (rel) => fs.readFileSync(path.join(root, rel), 'utf8');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const jsonRes = (body, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

async function mountCode(d, props = {}) {
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { NextCodePage } = await d.ssr('/src/v2/next/menu/code/index.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  const { ActiveTasksProvider } = await d.ssr('/src/v2/data/active-tasks.tsx');
  const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
  const E = d.React.createElement;
  await d.mount(E(UnfinishedProvider, null, E(WorkspaceProvider, null, E(ActiveTasksProvider, null, E(NextCodePage, props)))));
}

test('t3-bridge: safeT3BasePath accepts canonical same-origin paths and rejects unsafe ones', async () => {
  const { safeT3BasePath } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');
  assert.equal(safeT3BasePath('/t3'), '/t3');
  assert.equal(safeT3BasePath('/t3/'), '/t3');
  assert.equal(safeT3BasePath('/apps/t3'), '/apps/t3');

  for (const bad of [
    '',
    '/',
    '//evil.example/t3',
    '///evil.example/t3',
    'https://evil.example/t3',
    'http://localhost:9999/t3',
    'javascript:alert(1)',
    'JAVASCRIPT:alert(1)',
    'data:text/html,<script>alert(1)</script>',
    '/t3/../diary',
    '/t3/./foo',
    '/t3\\evil',
    '/t3/%2f/evil',
    '/t3/%5cevil',
    '/t3/diary',
    '/diary',
    '/t3/var/lib/noevia-diary',
    '/noevia-diary',
    '/t3/diaryro',
    '/t3/Notes-to-check',
    '/t3/100%',
    '/%64iary/100%',
    '/t3/Notes%20to%20check',
    '/t3//',
    '/t3///',
    '/t3//sub',
    '/t3?embed=noevia',
    '/t3#hash',
    '/t3\nfoo',
    't3',
    null,
    undefined,
    42,
  ]) {
    assert.equal(safeT3BasePath(bad), null, `expected reject for ${JSON.stringify(bad)}`);
  }
});

test('t3-bridge: buildT3EmbedUrl formats exact same-origin URLs and fails closed on bad basePath or ids', async () => {
  const { buildT3EmbedUrl } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');
  assert.equal(buildT3EmbedUrl('/t3'), '/t3/?embed=noevia');
  assert.equal(buildT3EmbedUrl('/t3/'), '/t3/?embed=noevia');
  assert.equal(buildT3EmbedUrl('/t3', { fromTaskId: 'task-1' }), '/t3/?embed=noevia&fromTask=task-1');
  assert.equal(buildT3EmbedUrl('/t3', { threadId: 'thr:a@b_c.d-e' }), '/t3/threads/thr%3Aa%40b_c.d-e?embed=noevia');
  assert.equal(
    buildT3EmbedUrl('/t3', { threadId: 'thr-1', fromTaskId: 'task_9:ok' }),
    '/t3/threads/thr-1?embed=noevia&fromTask=task_9%3Aok',
  );

  assert.equal(buildT3EmbedUrl('javascript:alert(1)'), null);
  assert.equal(buildT3EmbedUrl('//evil.example/t3'), null);
  assert.equal(buildT3EmbedUrl('https://evil.example/t3'), null);
  assert.equal(buildT3EmbedUrl('data:text/html,hi'), null);
  for (const badId of ['..', '../diary', '../../etc/passwd', 'a/b', 'a\\b', 'a?b=1#c', '<script>alert(1)</script>', 'bad id', 'a\nb', 'a\u0000b', 'x'.repeat(129)]) {
    assert.equal(buildT3EmbedUrl('/t3', { threadId: badId }), null, `expected threadId reject for ${JSON.stringify(badId)}`);
    assert.equal(buildT3EmbedUrl('/t3', { fromTaskId: badId }), null, `expected fromTaskId reject for ${JSON.stringify(badId)}`);
  }
});

test('t3-bridge: parseT3Status handles enabled/ready/not-ready/off/modes/invalid basePath', async () => {
  const { parseT3Status } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');
  assert.deepEqual(
    parseT3Status({ enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code'] }),
    { status: 'ready', basePath: '/t3', authMode: 'noevia-session', modes: ['code'] },
  );
  assert.deepEqual(
    parseT3Status({ enabled: true, ready: true }),
    { status: 'ready', basePath: '/t3', authMode: undefined, modes: ['code'] },
  );
  assert.deepEqual(
    parseT3Status({ enabled: true, ready: false, basePath: '/t3', modes: ['code'] }),
    { status: 'not-ready', basePath: '/t3', authMode: undefined, modes: ['code'] },
  );
  assert.deepEqual(parseT3Status({ enabled: false, ready: true, basePath: '/t3' }), { status: 'off' });
  assert.deepEqual(parseT3Status({ enabled: true, ready: true, basePath: '/t3', modes: ['chat'] }), { status: 'off' });
  assert.deepEqual(parseT3Status({ enabled: true, ready: true, basePath: '/t3', modes: [] }), { status: 'off' });
  assert.deepEqual(parseT3Status({ enabled: true, ready: true, basePath: '//evil.example/t3' }), { status: 'error' });
  assert.deepEqual(parseT3Status({ enabled: true, ready: true, basePath: 'javascript:alert(1)' }), { status: 'error' });
  assert.deepEqual(parseT3Status(null), { status: 'off' });
});

test('t3-bridge: parseBackToTaskMessage enforces strict same-origin and taskId bounds', async () => {
  const { parseBackToTaskMessage, backToTaskHash } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');
  const origin = 'https://next.example';
  assert.equal(
    parseBackToTaskMessage({ origin, data: { type: 'noevia:back-to-task', taskId: 'task-42' } }, origin),
    'task-42',
  );
  assert.equal(
    parseBackToTaskMessage({ origin, data: { type: 'noevia:back-to-task', taskId: 'a'.repeat(128) } }, origin),
    'a'.repeat(128),
  );
  assert.equal(backToTaskHash('task/42'), '#/agents/our-tasks/task%2F42');

  for (const ev of [
    { origin: 'https://evil.example', data: { type: 'noevia:back-to-task', taskId: 'task-42' } },
    { origin: 'null', data: { type: 'noevia:back-to-task', taskId: 'task-42' } },
    { origin, data: { type: 'noevia:other', taskId: 'task-42' } },
    { origin, data: { type: 'noevia:back-to-task', taskId: '' } },
    { origin, data: { type: 'noevia:back-to-task', taskId: '   ' } },
    { origin, data: { type: 'noevia:back-to-task', taskId: 'a'.repeat(129) } },
    { origin, data: { type: 'noevia:back-to-task', taskId: 123 } },
    { origin, data: { type: 'noevia:back-to-task', taskId: '..' } },
    { origin, data: { type: 'noevia:back-to-task', taskId: '../diary' } },
    { origin, data: { type: 'noevia:back-to-task', taskId: '../../etc/passwd' } },
    { origin, data: { type: 'noevia:back-to-task', taskId: 'a/b' } },
    { origin, data: { type: 'noevia:back-to-task', taskId: 'a\\b' } },
    { origin, data: { type: 'noevia:back-to-task', taskId: 'a?b=1#c' } },
    { origin, data: { type: 'noevia:back-to-task', taskId: '<script>alert(1)</script>' } },
    { origin, data: { type: 'noevia:back-to-task', taskId: 'bad id' } },
    { origin, data: { type: 'noevia:back-to-task', taskId: 'a\nb' } },
    { origin, data: { type: 'noevia:back-to-task', taskId: 'bad\nid' } },
    { origin, data: null },
  ]) {
    assert.equal(parseBackToTaskMessage(ev, origin), null, `expected reject for ${JSON.stringify(ev)}`);
  }
  assert.equal(
    parseBackToTaskMessage({ origin: 'null', data: { type: 'noevia:back-to-task', taskId: 't1' } }, 'null'),
    null,
  );
});

test('t3-bridge: readCodeLinkParams parses thread and fromTask deep links safely', async () => {
  const { readCodeLinkParams } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');
  assert.deepEqual(readCodeLinkParams('#/agents/more/code'), {});
  assert.deepEqual(readCodeLinkParams('#/agents/more/code/thr-7'), { threadId: 'thr-7' });
  assert.deepEqual(
    readCodeLinkParams('#/agents/more/code/thr-7?fromTask=task-9'),
    { threadId: 'thr-7', fromTaskId: 'task-9' },
  );
  assert.deepEqual(
    readCodeLinkParams('#/agents/more/code?fromTask=task-9'),
    { fromTaskId: 'task-9' },
  );
  for (const badId of ['../diary', '../../etc/passwd', 'a/b', 'a\\b', 'a?b=1#c', '<script>alert(1)</script>', 'bad id', 'a\nb']) {
    assert.equal(readCodeLinkParams(`#/agents/more/code/${encodeURIComponent(badId)}`).threadId, undefined, `expected threadId reject for ${JSON.stringify(badId)}`);
    assert.equal(readCodeLinkParams(`#/agents/more/code/thr-7?fromTask=${encodeURIComponent(badId)}`).fromTaskId, undefined, `expected fromTaskId reject for ${JSON.stringify(badId)}`);
  }
});

test('NextCodePage: mounts real T3 iframe when H40 ready and handles same-origin vs cross-origin postMessage', async () => {
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { codeHarness: true } };
    if (rel === '/api/code/active') return { tasks: [], total: 0 };
    if (rel === '/api/t3/status') {
      return { enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code'] };
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/code/thr-1?fromTask=task-9', handler }, async (d) => {
    await mountCode(d);
    await d.waitFor(() => d.q('[data-t3-code-frame]'), { what: 't3 iframe' });
    const frame = d.q('[data-t3-code-frame]');
    assert.equal(frame.getAttribute('src'), '/t3/threads/thr-1?embed=noevia&fromTask=task-9');
    assert.equal(frame.getAttribute('allow'), 'clipboard-read; clipboard-write');
    assert.equal(d.q('[data-t3-open-full]').getAttribute('href'), '/t3/threads/thr-1?embed=noevia&fromTask=task-9');
    assert.equal(d.qa('[data-next-code-today]').length, 0, 'no Code as today button in live T3 host bar');
    assert.ok(d.q('[data-t3-back-to-task]'));

    // Cross-origin postMessage MUST be ignored.
    await d.act(async () => {
      window.dispatchEvent(new window.MessageEvent('message', {
        origin: 'https://evil.example',
        source: frame.contentWindow,
        data: { type: 'noevia:back-to-task', taskId: 'task-evil' },
      }));
    });
    assert.equal(window.location.hash, '#/agents/more/code/thr-1?fromTask=task-9');

    // Same-origin postMessage with source: null MUST be ignored (fail-closed).
    await d.act(async () => {
      window.dispatchEvent(new window.MessageEvent('message', {
        origin: window.location.origin,
        source: null,
        data: { type: 'noevia:back-to-task', taskId: 'task-null-src' },
      }));
    });
    assert.equal(window.location.hash, '#/agents/more/code/thr-1?fromTask=task-9');

    // Same-origin postMessage from a foreign window MUST be ignored.
    await d.act(async () => {
      window.dispatchEvent(new window.MessageEvent('message', {
        origin: window.location.origin,
        source: window,
        data: { type: 'noevia:back-to-task', taskId: 'task-foreign-src' },
      }));
    });
    assert.equal(window.location.hash, '#/agents/more/code/thr-1?fromTask=task-9');

    // Same-origin postMessage from the embedded iframe navigates cleanly back to the task.
    await d.act(async () => {
      window.dispatchEvent(new window.MessageEvent('message', {
        origin: window.location.origin,
        source: frame.contentWindow,
        data: { type: 'noevia:back-to-task', taskId: 'task-42' },
      }));
    });
    assert.equal(window.location.hash, '#/agents/our-tasks/task-42');
  });
});

test('NextCodePage: not-ready, 401, and 500 show honest non-blank fallback and Retry recovers to live iframe', async () => {
  let mode = 'not-ready';
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { codeHarness: true } };
    if (rel === '/api/code/active') return { tasks: [], total: 0 };
    if (rel === '/api/t3/status') {
      if (mode === 'not-ready') return { enabled: true, ready: false, basePath: '/t3', modes: ['code'] };
      if (mode === '401') return jsonRes({ error: 'unauthorized' }, 401);
      if (mode === '500') return jsonRes({ error: 'down' }, 500);
      return { enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code'] };
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/code', handler }, async (d) => {
    await mountCode(d);
    await d.waitFor(() => d.q('[data-next-code-t3="not-ready"]'), { what: 'not-ready fallback' });
    assert.equal(d.q('[data-t3-code-frame]'), null);

    mode = '401';
    await d.click(d.q('[data-next-code-t3-retry]'));
    await d.waitFor(() => d.q('[data-next-code-t3="error"]'), { what: '401 fallback' });
    assert.match(d.q('[data-next-code-t3="error"]').textContent, /Sign in again/);

    mode = '500';
    await d.click(d.q('[data-next-code-t3-retry]'));
    await d.waitFor(() => /can’t be reached/.test(d.q('[data-next-code-t3="error"]')?.textContent || ''), { what: '500 fallback' });

    mode = 'ready';
    await d.click(d.q('[data-next-code-t3-retry]'));
    await d.waitFor(() => d.q('[data-t3-code-frame]'), { what: 'recovered iframe' });
    assert.equal(d.q('[data-t3-code-frame]').getAttribute('src'), '/t3/?embed=noevia');
  });
});

test('NextCodePage: enabled false falls back cleanly with zero iframe', async () => {
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { codeHarness: true } };
    if (rel === '/api/code/active') return { tasks: [], total: 0 };
    if (rel === '/api/t3/status') return { enabled: false, ready: false, basePath: '/t3', modes: [] };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/code', handler }, async (d) => {
    await mountCode(d);
    await d.waitFor(() => d.q('[data-next-code-door="off"]'), { what: 'door off fallback' });
    assert.equal(d.q('[data-t3-code-frame]'), null);
    assert.equal(d.q('[data-next-code-t3]'), null);
  });
});

test('all 10 nextMenu locales cover every nextMenu.code.* key (en-US inherits en-GB)', () => {
  const enGb = read('src/v2/i18n/nextMenu/en-GB.ts');
  const enUs = read('src/v2/i18n/nextMenu/en-US.ts');
  assert.match(enUs, /from '\.\/en-GB'/);
  const keys = [...enGb.matchAll(/"(nextMenu\.code\.[^"]+)":/g)].map((m) => m[1]);
  assert.ok(keys.includes('nextMenu.code.frameTitle'));
  assert.ok(keys.includes('nextMenu.code.backToTask'));
  assert.ok(keys.includes('nextMenu.code.openFullScreen'));
  assert.ok(keys.includes('nextMenu.code.t3Starting'));
  assert.ok(keys.includes('nextMenu.code.t3Unavailable'));
  assert.ok(keys.includes('nextMenu.code.t3AuthRequired'));
  for (const loc of ['de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const body = read(`src/v2/i18n/nextMenu/${loc}.ts`);
    for (const k of keys) assert.ok(body.includes(`"${k}":`), `${loc} missing ${k}`);
  }
});
