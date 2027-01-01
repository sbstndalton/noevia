'use strict';
// Unit & rendered DOM checks for ONE-APP Step 2: H40 same-origin /t3/* bridge & real T3 Chat mount in /next #/chat.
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

async function mountChatGround(d) {
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { NextChatGround } = await d.ssr('/src/v2/next/rooms/ChatSky.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
  const E = d.React.createElement;
  await d.mount(
    E(
      UnfinishedProvider,
      null,
      E(
        WorkspaceProvider,
        null,
        E(NextChatGround, null, E('div', { 'data-classic-chat-stub': '' }, 'Classic Chat')),
      ),
    ),
  );
}

async function mountChatHost(d, props) {
  const { T3ChatHost } = await d.ssr('/src/v2/next/rooms/T3ChatHost.tsx');
  const E = d.React.createElement;
  await d.mount(E(T3ChatHost, props));
}

test('t3-bridge: buildT3ChatEmbedUrl & buildT3ChatFullUrl enforce safeT3BasePath and safeLinkId', async () => {
  const { buildT3ChatEmbedUrl, buildT3ChatFullUrl } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');
  assert.equal(buildT3ChatEmbedUrl('/t3'), '/t3/?embed=noevia&room=chat');
  assert.equal(buildT3ChatEmbedUrl('/t3/'), '/t3/?embed=noevia&room=chat');
  assert.equal(buildT3ChatEmbedUrl('/t3', 'thr:a@b_c.d-e'), '/t3/threads/thr%3Aa%40b_c.d-e?embed=noevia&room=chat');
  assert.equal(buildT3ChatFullUrl('/t3'), '/t3/?room=chat');
  assert.equal(buildT3ChatFullUrl('/t3/', 'thr-7'), '/t3/threads/thr-7?room=chat');

  for (const badBase of [
    '',
    '/',
    '//evil.example/t3',
    'https://evil.example/t3',
    'javascript:alert(1)',
    'data:text/html,hi',
    '/t3/diary',
    '/t3/Notes-to-check',
    '/t3/100%',
    '/t3/%2f/evil',
    '/t3//sub',
    '/t3/../diary',
    '/t3\\evil',
    '/t3?room=chat',
    '/t3#hash',
  ]) {
    assert.equal(buildT3ChatEmbedUrl(badBase), null, `expected embed reject for ${JSON.stringify(badBase)}`);
    assert.equal(buildT3ChatFullUrl(badBase), null, `expected full reject for ${JSON.stringify(badBase)}`);
  }

  for (const badId of [
    '.',
    '..',
    '../diary',
    'a..b',
    'a/b',
    'a\\b',
    'a?b=1#c',
    '<script>alert(1)</script>',
    'bad id',
    'a\nb',
    'a\u0000b',
    'x'.repeat(129),
  ]) {
    assert.equal(buildT3ChatEmbedUrl('/t3', badId), null, `expected embed threadId reject for ${JSON.stringify(badId)}`);
    assert.equal(buildT3ChatFullUrl('/t3', badId), null, `expected full threadId reject for ${JSON.stringify(badId)}`);
  }
});

test('t3-bridge: parseT3StatusForMode gates chat strictly on explicit modes.includes("chat")', async () => {
  const { parseT3Status, parseT3StatusForMode } = await server.ssrLoadModule('/src/v2/next/menu/code/t3-bridge.ts');

  // Code mode stays ready when modes omitted or ['code'].
  assert.deepEqual(parseT3Status({ enabled: true, ready: true }), { status: 'ready', basePath: '/t3', authMode: undefined, modes: ['code'] });
  assert.deepEqual(parseT3Status({ enabled: true, ready: true, basePath: '/t3', modes: ['code'] }), { status: 'ready', basePath: '/t3', authMode: undefined, modes: ['code'] });

  // Chat mode MUST stay OFF unless 'chat' is explicitly advertised in modes.
  assert.deepEqual(parseT3StatusForMode({ enabled: true, ready: true }, 'chat'), { status: 'off' });
  assert.deepEqual(parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3', modes: ['code'] }, 'chat'), { status: 'off' });
  assert.deepEqual(parseT3Status({ enabled: true, ready: true, basePath: '/t3', modes: ['code'] }, 'chat'), { status: 'off' });
  assert.deepEqual(parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3', modes: [] }, 'chat'), { status: 'off' });
  assert.deepEqual(parseT3StatusForMode({ enabled: false, ready: true, basePath: '/t3', modes: ['code', 'chat'] }, 'chat'), { status: 'off' });
  assert.deepEqual(parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3/diary', modes: ['code', 'chat'] }, 'chat'), { status: 'error' });
  assert.deepEqual(parseT3StatusForMode({ enabled: true, ready: true, basePath: '//evil.example/t3', modes: ['code', 'chat'] }, 'chat'), { status: 'error' });
  assert.deepEqual(parseT3StatusForMode({ enabled: true, ready: false, basePath: '/t3', modes: ['code', 'chat'] }, 'chat'), { status: 'not-ready', basePath: '/t3', authMode: undefined, modes: ['code', 'chat'] });
  assert.deepEqual(
    parseT3StatusForMode({ enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat'] }, 'chat'),
    { status: 'ready', basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat'] },
  );
  assert.deepEqual(parseT3StatusForMode(null, 'chat'), { status: 'off' });
});

test('NextChatGround: mounts real T3 Chat iframe when modes includes chat and toggles back via Chat as today', async () => {
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/t3/status') {
      return { enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat'] };
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/chat', handler }, async (d) => {
    await mountChatGround(d);
    await d.waitFor(() => d.q('[data-t3-chat-frame]'), { what: 't3 chat iframe' });
    const frame = d.q('[data-t3-chat-frame]');
    assert.equal(frame.getAttribute('src'), '/t3/?embed=noevia&room=chat');
    assert.equal(frame.getAttribute('allow'), 'clipboard-read; clipboard-write');
    assert.equal(d.q('[data-t3-chat-open-full]').getAttribute('href'), '/t3/?room=chat');
    assert.equal(d.q('[data-classic-chat-stub]'), null);

    await d.click(d.q('[data-next-chat-today]'));
    await d.waitFor(() => d.q('[data-classic-chat-stub]'), { what: 'classic chat fallback' });
    assert.equal(d.q('[data-t3-chat-frame]'), null);
  });
});

test('NextChatGround: stays classic when modes lacks chat, enabled is false, or 404', async () => {
  for (const scenario of ['code-only', 'disabled', '404']) {
    const handler = (rel) => {
      if (rel === '/api/workspace') return { projects: [], freeChats: [] };
      if (rel === '/api/t3/status') {
        if (scenario === 'code-only') return { enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code'] };
        if (scenario === 'disabled') return { enabled: false, ready: false, basePath: '/t3', modes: [] };
        return jsonRes({ error: 'not found' }, 404);
      }
      return undefined;
    };
    await withDom(server, { role: 'admin', hash: '#/chat', handler }, async (d) => {
      await mountChatGround(d);
      await d.waitFor(() => d.q('[data-classic-chat-stub]'), { what: `${scenario} classic chat` });
      // Allow any async status response to settle.
      await new Promise((r) => setTimeout(r, 30));
      assert.equal(d.q('[data-t3-chat-frame]'), null, `${scenario}: no iframe`);
      assert.equal(d.q('[data-next-chat-t3]'), null, `${scenario}: no error card`);
    });
  }
});

test('NextChatGround: not-ready, 401, and 500 show honest status card with Retry recovery and Chat as today', async () => {
  let mode = 'not-ready';
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/t3/status') {
      if (mode === 'not-ready') return { enabled: true, ready: false, basePath: '/t3', modes: ['code', 'chat'] };
      if (mode === '401') return jsonRes({ error: 'unauthorized' }, 401);
      if (mode === '500') return jsonRes({ error: 'down' }, 500);
      return { enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat'] };
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/chat', handler }, async (d) => {
    await mountChatGround(d);
    await d.waitFor(() => d.q('[data-next-chat-t3="not-ready"]'), { what: 'not-ready card' });
    assert.equal(d.q('[data-t3-chat-frame]'), null);
    assert.ok(d.q('[data-next-chat-today]'));

    mode = '401';
    await d.click(d.q('[data-next-chat-t3-retry]'));
    await d.waitFor(() => d.q('[data-next-chat-t3="auth-required"]'), { what: 'auth-required card' });
    assert.match(d.q('[data-next-chat-t3="auth-required"]').textContent, /Sign in again/);

    mode = '500';
    await d.click(d.q('[data-next-chat-t3-retry]'));
    await d.waitFor(() => d.q('[data-next-chat-t3="error"]'), { what: '500 error card' });
    assert.match(d.q('[data-next-chat-t3="error"]').textContent, /can’t be reached/);

    mode = 'ready';
    await d.click(d.q('[data-next-chat-t3-retry]'));
    await d.waitFor(() => d.q('[data-t3-chat-frame]'), { what: 'recovered chat iframe' });
    assert.equal(d.q('[data-t3-chat-frame]').getAttribute('src'), '/t3/?embed=noevia&room=chat');
  });
});

test('NextChatGround: #/diary NEVER calls /api/t3/status and NEVER renders [data-t3-chat-frame]', async () => {
  let statusCalls = 0;
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/t3/status') {
      statusCalls += 1;
      return { enabled: true, ready: true, basePath: '/t3', authMode: 'noevia-session', modes: ['code', 'chat'] };
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/diary', handler }, async (d) => {
    await mountChatGround(d);
    await new Promise((r) => setTimeout(r, 40));
    assert.equal(statusCalls, 0);
    assert.equal(d.q('[data-t3-chat-frame]'), null);
  });
});

test('T3ChatHost: enforces strict origin AND contentWindow source on postMessage', async () => {
  await withDom(server, { role: 'admin', hash: '#/chat' }, async (d) => {
    await mountChatHost(d, { basePath: '/t3', threadId: 'thr-9', onUseClassic: () => {} });
    const frame = d.q('[data-t3-chat-frame]');
    assert.equal(frame.getAttribute('src'), '/t3/threads/thr-9?embed=noevia&room=chat');
    assert.equal(d.q('[data-t3-chat-open-full]').getAttribute('href'), '/t3/threads/thr-9?room=chat');

    // Cross-origin MUST be ignored.
    await d.act(async () => {
      window.dispatchEvent(new window.MessageEvent('message', {
        origin: 'https://evil.example',
        source: frame.contentWindow,
        data: { type: 'noevia:back-to-task', taskId: 'evil-task' },
      }));
    });
    assert.equal(window.location.hash, '#/chat');

    // Same-origin with null source MUST be ignored.
    await d.act(async () => {
      window.dispatchEvent(new window.MessageEvent('message', {
        origin: window.location.origin,
        source: null,
        data: { type: 'noevia:back-to-task', taskId: 'null-src' },
      }));
    });
    assert.equal(window.location.hash, '#/chat');

    // Same-origin from foreign window MUST be ignored.
    await d.act(async () => {
      window.dispatchEvent(new window.MessageEvent('message', {
        origin: window.location.origin,
        source: window,
        data: { type: 'noevia:back-to-task', taskId: 'foreign-src' },
      }));
    });
    assert.equal(window.location.hash, '#/chat');

    // Same-origin from iframe contentWindow navigates cleanly.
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

test('all 10 nextChat locales cover every nextChat.t3.* key and CSS uses semantic tokens only', () => {
  const enGb = read('src/v2/i18n/nextChat/en-GB.ts');
  const enUs = read('src/v2/i18n/nextChat/en-US.ts');
  assert.match(enUs, /from '\.\/en-GB'/);
  const keys = [...enGb.matchAll(/"(nextChat\.t3\.[^"]+)":/g)].map((m) => m[1]);
  assert.ok(keys.includes('nextChat.t3.frameTitle'));
  assert.ok(keys.includes('nextChat.t3.openFullScreen'));
  assert.ok(keys.includes('nextChat.t3.todayTitle'));
  assert.ok(keys.includes('nextChat.t3.starting'));
  assert.ok(keys.includes('nextChat.t3.unavailable'));
  assert.ok(keys.includes('nextChat.t3.authRequired'));
  assert.ok(keys.includes('nextChat.t3.retry'));
  for (const loc of ['de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const body = read(`src/v2/i18n/nextChat/${loc}.ts`);
    for (const k of keys) assert.ok(body.includes(`"${k}":`), `${loc} missing ${k}`);
  }

  const css = read('src/v2/next/rooms/t3-chat-host.css');
  assert.doesNotMatch(css, /#[0-9a-fA-F]{3,8}\b|\brgba?\(|\bhsla?\(/, 'no literal hex/rgb/hsl colors');
  assert.match(css, /min-height:\s*var\(--tap\)/);
  assert.match(css, /forced-colors:\s*active/);
  assert.match(css, /outline:\s*2px solid Highlight/);
  assert.match(css, /outline-offset:\s*-2px/);
  assert.match(css, /CanvasText/);
});
