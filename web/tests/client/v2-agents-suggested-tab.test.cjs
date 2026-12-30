'use strict';
// Suggested tab in TasksPanel: real waiting-room reads (/api/agents/waiting-room) and actions
// (promote, defer, dismiss), honest loading / empty / feature-off / error states, no polling,
// and failed actions leaving the row with its reason, always in our own words. Every test fails against a static stub.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const SAMPLE_ITEMS = [
  {
    id: 'wr-alpha',
    kind: 'want',
    family: 'notes',
    title: 'Tidy synthetic draft notes',
    summary: 'Two draft notes share the same heading and could be merged.',
    priority: 6,
    load_weight: 0.25,
    deferred_reason: 'quiet_hours',
    has_action_proposal: true,
    age_hours: 3,
    fades_in_hours: 12,
    created_at: 1735500000000,
    expires_at: 1735543200000,
  },
  {
    id: 'wr-beta',
    kind: 'want',
    family: 'check',
    title: 'Review weekly sample checklist',
    summary: 'Three items have been waiting since Monday.',
    priority: 4,
    load_weight: 0.15,
    deferred_reason: 'interruption_budget',
    has_action_proposal: false,
    age_hours: 5,
    fades_in_hours: 48,
    created_at: 1735490000000,
    expires_at: 1735662800000,
  },
];

async function mountPanel(d, { onRefresh = async () => {} } = {}) {
  if (!globalThis.DOMRect) {
    globalThis.DOMRect = class {
      constructor(x = 0, y = 0, w = 0, h = 0) {
        this.x = x; this.y = y; this.width = w; this.height = h;
        this.top = y; this.left = x; this.right = x + w; this.bottom = y + h;
      }
    };
  }
  if (!globalThis.window.DOMRect) globalThis.window.DOMRect = globalThis.DOMRect;
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { TasksPanel } = await d.ssr('/src/v2/surfaces/TasksPanel.tsx');
  const { ActiveTasksProvider } = await d.ssr('/src/v2/data/active-tasks.tsx');
  const { TooltipProvider } = await d.ssr('/src/v2/components/ui/tooltip.tsx');
  const E = d.React.createElement;
  await d.mount(
    E(TooltipProvider, null,
      E(ActiveTasksProvider, null,
        E(TasksPanel, {
          runs: [],
          feedItems: [],
          onOpenRun: () => {},
          onCancelRun: async () => {},
          onArchiveRun: async () => {},
          onRefresh,
        }))),
  );
  await d.settle(60);
}

function baseHandler(extra) {
  return async (rel, method, body, requests) => {
    if (rel === '/api/features') return { flags: { agents: true } };
    if (rel.startsWith('/api/code/active')) return { tasks: [], total: 0 };
    return extra(rel, method, body, requests);
  };
}

test('waiting-room parser accepts real items, drops rows without id, and rejects missing items array', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents' }, async (d) => {
    const { parseWaitingRoomResponse } = await d.ssr('/src/v2/data/agents-waiting-room.ts');
    const parsed = parseWaitingRoomResponse({
      items: [SAMPLE_ITEMS[0], { title: 'no id' }, null],
    });
    assert.ok(Array.isArray(parsed));
    assert.equal(parsed.length, 1);
    assert.equal(parsed[0].id, 'wr-alpha');
    assert.equal(parsed[0].deferredReason, 'quiet_hours');
    assert.equal(parsed[0].hasActionProposal, true);
    assert.equal(parsed[0].fadesInHours, 12);
    assert.equal(parseWaitingRoomResponse({ broken: true }), null);
    assert.equal(parseWaitingRoomResponse(null), null);
    assert.equal(parseWaitingRoomResponse({ items: [{ title: 'no id' }] }), null, 'rows that cannot be read are not "none"');
    assert.deepEqual(parseWaitingRoomResponse({ items: [] }), []);
  });
});

test('Suggested tab loads lazily on open, shows loading while waiting, renders real items, and does not poll', async () => {
  let gets = 0;
  let releaseGet;
  const gate = new Promise((resolve) => { releaseGet = resolve; });
  const handler = baseHandler(async (rel, method) => {
    if (rel === '/api/agents/waiting-room' && method === 'GET') {
      gets += 1;
      await gate;
      return { items: SAMPLE_ITEMS };
    }
    return undefined;
  });

  await withDom(server, { role: 'admin', hash: '#/agents', handler }, async (d) => {
    await mountPanel(d);
    assert.equal(gets, 0, 'no waiting-room read while on All tab');

    await d.click(d.q('[data-tasks-tab="suggested"]'));
    await d.waitFor(() => d.q('[data-suggested-loading]'), { what: 'loading indicator' });
    assert.equal(gets, 1, 'exactly one read on opening Suggested');
    assert.match(d.q('[data-suggested-loading]').textContent, /Loading suggestions/);

    releaseGet();
    const rowA = await d.waitFor(() => d.q('[data-suggested-row="wr-alpha"]'), { what: 'first suggestion row' });
    const rowB = d.q('[data-suggested-row="wr-beta"]');
    assert.ok(rowB, 'second suggestion row renders');
    assert.match(rowA.textContent, /Tidy synthetic draft notes/);
    assert.match(rowA.textContent, /Two draft notes share the same heading/);
    assert.match(rowA.textContent, /Held for quiet hours/);
    assert.match(rowA.textContent, /Will ask before acting/);
    assert.match(rowA.textContent, /Fades in 12h/);
    assert.match(rowB.textContent, /Review weekly sample checklist/);
    assert.match(rowB.textContent, /Held to limit interruptions/);

    await d.settle(200);
    assert.equal(gets, 1, 'no polling after initial load');
  });
});

test('defer, promote, and dismiss call the server routes and each triggers one refresh read', async () => {
  let items = SAMPLE_ITEMS.map((x) => ({ ...x }));
  let gets = 0;
  let refreshes = 0;
  const posts = [];

  const handler = baseHandler(async (rel, method, body) => {
    if (rel === '/api/agents/waiting-room' && method === 'GET') {
      gets += 1;
      return { items };
    }
    const m = /^\/api\/agents\/waiting-room\/([^/]+)\/(promote|defer|dismiss)$/.exec(rel);
    if (m && method === 'POST') {
      const [, id, action] = m;
      posts.push({ id, action, body });
      if (action === 'defer') {
        items = items.map((x) => (x.id === id ? { ...x, fades_in_hours: 72, expires_at: 1735759200000 } : x));
        return { ok: true, id, status: 'waiting', expiresAt: 1735759200000 };
      }
      if (action === 'promote') {
        items = items.filter((x) => x.id !== id);
        return { ok: true, id, status: 'promoted', runId: 'r-1', approvalId: 'a-1', feedItemId: null };
      }
      if (action === 'dismiss') {
        items = items.filter((x) => x.id !== id);
        return { ok: true, id, status: 'dismissed' };
      }
    }
    return undefined;
  });

  await withDom(server, { role: 'admin', hash: '#/agents', handler }, async (d) => {
    await mountPanel(d, { onRefresh: async () => { refreshes += 1; } });
    await d.click(d.q('[data-tasks-tab="suggested"]'));
    await d.waitFor(() => d.q('[data-suggested-row="wr-alpha"]'), { what: 'suggestions loaded' });
    assert.equal(gets, 1);

    await d.click(d.q('[data-suggested-defer="wr-alpha"]'));
    await d.waitFor(
      () => /Fades in 72h/.test(d.q('[data-suggested-row="wr-alpha"]')?.textContent || ''),
      { what: 'deferred fade time updated from server' },
    );
    assert.equal(gets, 2, 'one re-read after defer');
    assert.equal(posts[0].id, 'wr-alpha');
    assert.equal(posts[0].action, 'defer');

    await d.click(d.q('[data-suggested-promote="wr-alpha"]'));
    await d.waitFor(() => !d.q('[data-suggested-row="wr-alpha"]'), { what: 'promoted item removed after re-read' });
    assert.equal(gets, 3, 'one re-read after promote');
    assert.equal(refreshes, 1, 'parent refresh triggered after promote');
    assert.equal(d.q('[data-suggested-note]').textContent, 'It now waits for your approval.');
    assert.equal(posts[1].id, 'wr-alpha');
    assert.equal(posts[1].action, 'promote');
    assert.ok(d.q('[data-suggested-row="wr-beta"]'), 'other item stays');

    await d.click(d.q('[data-suggested-dismiss="wr-beta"]'));
    await d.waitFor(() => d.q('[data-suggested-empty]'), { what: 'empty state after last item dismissed' });
    assert.equal(gets, 4, 'one re-read after dismiss');
    assert.equal(posts[2].id, 'wr-beta');
    assert.equal(posts[2].action, 'dismiss');
    assert.match(d.q('[data-suggested-empty]').textContent, /No suggestions yet/);
  });
});

test('really empty server list shows today empty wording after reading', async () => {
  let gets = 0;
  const handler = baseHandler(async (rel, method) => {
    if (rel === '/api/agents/waiting-room' && method === 'GET') {
      gets += 1;
      return { items: [] };
    }
    return undefined;
  });

  await withDom(server, { role: 'admin', hash: '#/agents', handler }, async (d) => {
    await mountPanel(d);
    await d.click(d.q('[data-tasks-tab="suggested"]'));
    const empty = await d.waitFor(() => d.q('[data-suggested-empty]'), { what: 'empty state' });
    assert.equal(gets, 1);
    assert.match(empty.textContent, /No suggestions yet/);
    assert.match(empty.textContent, /What an agent holds back for a better moment waits here\./);
    assert.match(empty.textContent, /What agents can use/);
  });
});

test('feature off (404 or 403) says so plainly and never says No suggestions yet', async () => {
  for (const status of [404, 403]) {
    let gets = 0;
    const handler = baseHandler(async (rel, method) => {
      if (rel === '/api/agents/waiting-room' && method === 'GET') {
        gets += 1;
        return json({ error: 'not found' }, status);
      }
      return undefined;
    });

    await withDom(server, { role: 'admin', hash: '#/agents', handler }, async (d) => {
      await mountPanel(d);
      await d.click(d.q('[data-tasks-tab="suggested"]'));
      const off = await d.waitFor(() => d.q('[data-suggested-unavailable]'), { what: `unavailable note (${status})` });
      assert.equal(gets, 1);
      assert.match(off.textContent, /Suggestions aren't turned on/);
      assert.equal(d.q('[data-suggested-empty]'), null);
      assert.equal(/No suggestions yet/.test(d.q('[data-tasks-view="suggested"]').textContent), false);
    });
  }
});

test('read failure (503 or unreadable payload) shows error with Try again, never No suggestions yet', async () => {
  let gets = 0;
  const handler = baseHandler(async (rel, method) => {
    if (rel === '/api/agents/waiting-room' && method === 'GET') {
      gets += 1;
      if (gets === 1) return json({ error: 'Waiting room store unavailable' }, 503);
      return { items: [SAMPLE_ITEMS[0]] };
    }
    return undefined;
  });

  await withDom(server, { role: 'admin', hash: '#/agents', handler }, async (d) => {
    await mountPanel(d);
    await d.click(d.q('[data-tasks-tab="suggested"]'));
    const err = await d.waitFor(() => d.q('[data-suggested-error]'), { what: 'load error alert' });
    assert.equal(gets, 1);
    assert.match(err.textContent, /Couldn't load suggestions/);
    assert.doesNotMatch(err.textContent, /store unavailable/, 'not the server\'s English');
    assert.equal(d.q('[data-suggested-empty]'), null);
    assert.equal(/No suggestions yet/.test(d.q('[data-tasks-view="suggested"]').textContent), false);

    await d.click(d.q('[data-suggested-retry]'));
    await d.waitFor(() => d.q('[data-suggested-row="wr-alpha"]'), { what: 'recovery after retry' });
    assert.equal(gets, 2);
  });

  const malformedHandler = baseHandler(async (rel, method) => {
    if (rel === '/api/agents/waiting-room' && method === 'GET') return { unexpected: true };
    return undefined;
  });
  await withDom(server, { role: 'admin', hash: '#/agents', handler: malformedHandler }, async (d) => {
    await mountPanel(d);
    await d.click(d.q('[data-tasks-tab="suggested"]'));
    const err = await d.waitFor(() => d.q('[data-suggested-error]'), { what: 'malformed payload error' });
    assert.match(err.textContent, /Couldn't load suggestions/);
    assert.equal(d.q('[data-suggested-empty]'), null);
  });
});

test('failed action leaves the row in place and says why in our words', async () => {
  let gets = 0;
  const handler = baseHandler(async (rel, method) => {
    if (rel === '/api/agents/waiting-room' && method === 'GET') {
      gets += 1;
      return { items: [SAMPLE_ITEMS[0]] };
    }
    if (rel === '/api/agents/waiting-room/wr-alpha/promote' && method === 'POST') {
      return json({ error: 'Cannot promote item under current agent policy.', code: 'tools_disabled' }, 409);
    }
    if (rel === '/api/agents/waiting-room/wr-alpha/dismiss' && method === 'POST') {
      return json({ error: 'Temporary store error' }, 503);
    }
    return undefined;
  });

  await withDom(server, { role: 'admin', hash: '#/agents', handler }, async (d) => {
    await mountPanel(d);
    await d.click(d.q('[data-tasks-tab="suggested"]'));
    await d.waitFor(() => d.q('[data-suggested-row="wr-alpha"]'), { what: 'row loaded' });
    assert.equal(gets, 1);

    await d.click(d.q('[data-suggested-promote="wr-alpha"]'));
    const err1 = await d.waitFor(() => d.q('[data-suggested-row-error="wr-alpha"]'), { what: 'promote failure reason' });
    assert.ok(d.q('[data-suggested-row="wr-alpha"]'), 'row remains after failed promote');
    assert.match(err1.textContent, /The agent settings don't allow this right now\./);
    assert.equal(gets, 1, 'failed action does not wipe row with an extra GET');

    await d.click(d.q('[data-suggested-dismiss="wr-alpha"]'));
    const err2 = await d.waitFor(
      () => /Couldn't update that suggestion\./.test(d.q('[data-suggested-row-error="wr-alpha"]')?.textContent || ''),
      { what: 'dismiss failure reason' },
    );
    assert.ok(err2);
    assert.ok(d.q('[data-suggested-row="wr-alpha"]'), 'row remains after failed dismiss');
    assert.equal(gets, 1);
  });
});

test('one that no longer waits: said, and the list is read anew', async () => {
  for (const [status, body] of [[409, { error: 'Waiting room item was already decided.', status: 'dismissed' }], [404, { error: 'not found' }]]) {
    let items = SAMPLE_ITEMS;
    const handler = baseHandler(async (rel, method) => {
      if (rel === '/api/agents/waiting-room' && method === 'GET') return { items };
      if (method === 'POST' && rel.startsWith('/api/agents/waiting-room/')) { items = [SAMPLE_ITEMS[1]]; return json(body, status); }
      return undefined;
    });
    await withDom(server, { role: 'admin', hash: '#/agents', handler }, async (d) => {
      await mountPanel(d);
      await d.click(d.q('[data-tasks-tab="suggested"]'));
      await d.waitFor(() => d.q('[data-suggested-row="wr-alpha"]'), { what: 'row loaded' });
      await d.click(d.q('[data-suggested-defer="wr-alpha"]'));
      await d.waitFor(() => !d.q('[data-suggested-row="wr-alpha"]'), { what: `the old row goes (${status})` });
      assert.equal(d.q('[data-suggested-note]').textContent, 'That one was no longer waiting.');
      assert.ok(d.q('[data-suggested-row="wr-beta"]'));
      assert.equal(d.q('[data-suggested-row-error]') === null, true);
    });
  }
});

test('a plain suggestion goes to the feed; an answer that is not the server\'s "ok" is no success', async () => {
  let answer = { surprise: true };
  let items = [SAMPLE_ITEMS[1]];
  const handler = baseHandler(async (rel, method) => {
    if (rel === '/api/agents/waiting-room' && method === 'GET') return { items };
    if (rel === '/api/agents/waiting-room/wr-beta/promote') { if (answer.ok) items = []; return answer; }
    return undefined;
  });
  await withDom(server, { role: 'admin', hash: '#/agents', handler }, async (d) => {
    await mountPanel(d);
    await d.click(d.q('[data-tasks-tab="suggested"]'));
    await d.waitFor(() => d.q('[data-suggested-row="wr-beta"]'), { what: 'row loaded' });
    await d.click(d.q('[data-suggested-promote="wr-beta"]'));
    const err = await d.waitFor(() => d.q('[data-suggested-row-error="wr-beta"]'), { what: 'no success claimed' });
    assert.match(err.textContent, /Couldn't update that suggestion\./);
    assert.equal(d.q('[data-suggested-note]') === null, true);
    answer = { ok: true, id: 'wr-beta', status: 'promoted', runId: null, approvalId: null, feedItemId: 'f-1' };
    await d.click(d.q('[data-suggested-promote="wr-beta"]'));
    await d.waitFor(() => d.q('[data-suggested-empty]'), { what: 'the row goes' });
    assert.equal(d.q('[data-suggested-note]').textContent, "Shown in the agents' feed.");
  });
});

test('German page: refusals, a server error and a broken network never show English', async () => {
  let next = null;
  let reads = 0;
  const handler = baseHandler(async (rel, method) => {
    if (rel === '/api/agents/waiting-room' && method === 'GET') {
      reads += 1;
      if (reads === 1) throw new TypeError('Failed to fetch');
      return { items: [SAMPLE_ITEMS[0]] };
    }
    if (method === 'POST' && rel.startsWith('/api/agents/waiting-room/')) { if (next === 'network') throw new TypeError('Failed to fetch'); return json(...next); }
    return undefined;
  });
  await withDom(server, { role: 'admin', hash: '#/agents', language: 'de-DE', handler }, async (d) => {
    await mountPanel(d);
    await d.click(d.q('[data-tasks-tab="suggested"]'));
    await d.waitFor(() => /^Vorschläge konnten nicht geladen werden\./.test(d.q('[data-suggested-error]')?.textContent ?? ''), { what: 'the load error in German' });
    await d.click(d.q('[data-suggested-retry]'));
    await d.waitFor(() => d.q('[data-suggested-row="wr-alpha"]'), { what: 'row loaded' });
    for (const [answer, says] of [
      [[{ error: 'Cannot promote item under current agent policy.', code: 'tools_disabled' }, 409], 'Die Agenten-Einstellungen erlauben das gerade nicht.'],
      [[{ error: 'Waiting room item rejected by Diary policy.', code: 'diary_forbidden' }, 400], 'Das kann hier nicht gezeigt werden, weil es das Tagebuch betrifft.'],
      [[{ error: 'Agents are unavailable right now. Try again shortly.' }, 503], 'Dieser Vorschlag konnte nicht aktualisiert werden.'],
      ['network', 'Dieser Vorschlag konnte nicht aktualisiert werden.'],
    ]) {
      next = answer;
      await d.click(d.q('[data-suggested-promote="wr-alpha"]'));
      await d.waitFor(() => d.q('[data-suggested-row-error="wr-alpha"]')?.textContent === says, { what: says });
    }
  });
});

test('German locale renders translated Suggested tab labels', async () => {
  const handler = baseHandler(async (rel, method) => {
    if (rel === '/api/agents/waiting-room' && method === 'GET') {
      return { items: [SAMPLE_ITEMS[0]] };
    }
    return undefined;
  });

  await withDom(server, { role: 'admin', hash: '#/agents', language: 'de-DE', handler }, async (d) => {
    await mountPanel(d);
    await d.click(d.q('[data-tasks-tab="suggested"]'));
    await d.waitFor(
      () => d.q('[data-suggested-promote="wr-alpha"]')?.textContent?.trim() === 'Jetzt zeigen',
      { what: 'German promote label' },
    );
    assert.equal(d.q('[data-suggested-defer="wr-alpha"]').textContent.trim(), 'Länger behalten');
    assert.equal(d.q('[data-suggested-dismiss="wr-alpha"]').textContent.trim(), 'Verwerfen');
  });
});
