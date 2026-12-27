'use strict';
// Settings > Devices: "Novie can work in Noevia" (/api/novie-door, /api/novie-door/last). jsdom through Vite SSR with a made-up server that
// answers in exactly the agreed shapes (docs/novie-door-into-noevia.md, "The switch") and records every request. Synthetic data only.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const PAGE = '/api/novie-door', LAST = `${PAGE}/last`;
const NOW = Math.floor(Date.now() / 1000);
const TOKEN = { id: 'd'.repeat(32), label: 'novie-door', lastUsedAt: NOW };
const LAMP = { id: 'proj-lamp', name: 'Lighthouse' };
const row = (over = {}) => ({ at: NOW, kind: 'projects', project: null, diary: false, result: 'ok', times: 1, ...over });

function world(over = {}) {
  const st = { on: false, saved: true, changedAt: null, token: TOKEN, diary: false, ...over };
  const ctl = { get: 200, last: 200, entries: [], post: null };
  const down = (status) => (status === 'lost' ? Promise.reject(new TypeError('fetch failed')) : json({ error: status === 404 ? 'Not found' : 'unavailable' }, status));
  const handler = (rel, method, body) => {
    if (rel === LAST) return ctl.last === 200 ? { entries: ctl.entries } : down(ctl.last);
    if (rel !== PAGE) return undefined;
    if (method === 'GET') return ctl.get === 200 ? { ...st } : down(ctl.get);
    if (ctl.post) return ctl.post(body);
    st.on = body.on; st.saved = true; st.changedAt = NOW;
    return { ...st, ...(body.on ? {} : { connections: 'closed' }) };
  };
  return { st, ctl, handler, down };
}
const run = (w, fn, opts = {}) => withDom(server, { role: 'admin', handler: w.handler, ...opts }, fn);
const mount = async (d) => { const m = await d.ssr('/src/v2/surfaces/NovieInNoevia.tsx'); await d.mount(d.React.createElement(m.NovieInNoevia)); await d.settle(); await d.settle(); };
const root = (d) => d.q('#root');
const sw = (d) => d.q('[role="switch"]');
const checked = (d) => sw(d).getAttribute('aria-checked');
const note = (d) => d.q('[role="status"]').textContent;
const asked = (d) => d.requests.filter((r) => r.url.startsWith(PAGE));
const posts = (d) => asked(d).filter((r) => r.method === 'POST').map((r) => [r.url, r.body]);
const click = async (d, el) => { await d.click(el); await d.settle(); await d.settle(); };
/** Lets the page look again, as it does when he comes back to it. */
const lookAgain = async (d) => { await d.act(async () => { d.w.document.dispatchEvent(new d.w.Event('visibilitychange')); }); await d.settle(); await d.settle(); };

// ── who sees it ──

test('without the server\'s yes there is nothing: not for a member (who does not even ask), another account, a server without it or one that is down', async () => {
  await run(world(), async (d) => { await mount(d); assert.equal(root(d).innerHTML, ''); assert.deepEqual(asked(d), []); }, { role: 'member' });
  for (const status of [404, 403, 405, 500, 502, 'lost']) {
    const w = world(); w.ctl.get = status;
    await run(w, async (d) => {
      await mount(d);
      assert.equal(root(d).innerHTML, '', String(status));
      assert.deepEqual(asked(d).map((r) => r.url), [PAGE], 'and her list is not asked for');
    });
  }
  // A 503 that is not the door's own word says nothing about the door.
  await run({ handler: (rel) => (rel === PAGE ? json({ error: 'starting' }, 503) : undefined) }, async (d) => { await mount(d); assert.equal(root(d).innerHTML, ''); });
});

test('after a 404 it does not go on asking', async () => {
  const w = world(); w.ctl.get = 404;
  await run(w, async (d) => { await mount(d); await lookAgain(d); assert.equal(asked(d).length, 1); });
});

test('it is on the Devices page, and that page has no trace of it without the server\'s yes', async () => {
  for (const there of [true, false]) {
    const w = world(); if (!there) w.ctl.get = 404;
    await run(w, async (d) => {
      const { DevicesPane } = await d.ssr('/src/v2/shell/DevicesPane.tsx');
      await d.mount(d.React.createElement(DevicesPane)); await d.settle(); await d.settle();
      assert.equal(d.qa('[data-novie-door]').length, there ? 1 : 0);
      assert.equal(/Novie/.test(d.text()), there);
    });
  }
});

// ── the switch ──

test('it says what she can do, and only that; on is one tap with exactly the agreed body', async () => {
  const w = world();
  await run(w, async (d) => {
    await mount(d);
    assert.equal(checked(d), 'false');
    assert.equal(sw(d).getAttribute('aria-label'), 'Novie can work in Noevia');
    assert.equal(d.q(`[id="${sw(d).getAttribute('aria-describedby')}"]`).textContent, 'For now this only lets her read: your projects with their chats and documents, your code tasks, and what waits for your answer.');
    assert.equal(d.q('[data-novie-door-since]'), null, 'never moved: no date');
    await click(d, sw(d));
    assert.deepEqual(posts(d), [[PAGE, { on: true }]]);
    assert.equal(checked(d), 'true');
    assert.match(d.q('[data-novie-door-since]').textContent, /^On since /);
  });
});

test('off is shown only when the server has cut: until its answer the switch stays on and says that it is being turned off', async () => {
  const w = world({ on: true, changedAt: NOW - 60 });
  let answer;
  w.ctl.post = () => new Promise((resolve) => { answer = () => { w.st.on = false; w.st.changedAt = NOW; resolve({ ...w.st, connections: 'closed' }); }; });
  await run(w, async (d) => {
    await mount(d);
    await click(d, sw(d));
    assert.deepEqual(posts(d), [[PAGE, { on: false }]]);
    assert.equal(checked(d), 'true'); assert.equal(sw(d).disabled, true);
    assert.equal(note(d), 'Closing…');
    await lookAgain(d);
    assert.equal(note(d), 'Closing…', 'a look meanwhile changes nothing');
    await d.act(async () => { answer(); }); await d.settle(); await d.settle();
    assert.equal(checked(d), 'false');
    assert.equal(note(d), 'It’s off. Everything she had open through this is closed.');
    assert.equal(d.w.document.activeElement, sw(d), 'the keyboard is back on the switch');
  });
});

test('a look that started before the tap and answers after it does not turn the picture back', async () => {
  const w = world({ on: true });
  await run(w, async (d) => {
    await mount(d);
    let late; const get = w.handler; let first = true;
    w.slow = new Promise((resolve) => { late = () => resolve(json({ ...w.st, on: true })); });
    w.handler = (rel, method, body) => (rel === PAGE && method === 'GET' && first ? (first = false, w.slow) : get(rel, method, body));
    await lookAgain(d);
    await click(d, sw(d));
    assert.equal(checked(d), 'false');
    await d.act(async () => { late(); }); await d.settle();
    assert.equal(checked(d), 'false');
  }, { handler: (...a) => w.handler(...a) });
});

test('"closed" is said only when the server says it: still closing, and no word about it, are shown as just that', async () => {
  for (const [connections, said] of [['closing', /^It’s off, and she gets nothing more\. Something she had open is still closing\.$/], [undefined, /^It’s off\.$/], ['gone?', /^It’s off\.$/]]) {
    const w = world({ on: true });
    w.ctl.post = () => { w.st.on = false; return { ...w.st, connections }; };
    await run(w, async (d) => {
      await mount(d); await click(d, sw(d));
      assert.equal(checked(d), 'false'); assert.match(note(d), said);
      assert.equal(d.byText('button', 'Save'), undefined);
      await lookAgain(d);
      assert.doesNotMatch(note(d), /closing/, 'true for a moment only');
    });
  }
});

/** An "off" that holds but isn't stored: 503 with the word about the connections, then GET says off and not saved, without a date. */
const unsaved = (w, connections = 'closed') => () => { Object.assign(w.st, { on: false, saved: false, changedAt: null }); return json({ error: 'unavailable', connections }, 503); };

test('off that could not be saved: it is off, what she had open is closed, and the page warns until saving worked', async () => {
  const w = world({ on: true, changedAt: NOW - 60 }); w.ctl.post = unsaved(w);
  await run(w, async (d) => {
    await mount(d); await click(d, sw(d));
    assert.equal(checked(d), 'false');
    assert.equal(note(d), 'It’s off. Everything she had open through this is closed.This isn’t saved as off on the server. Save it, so that it stays off after a restart too.');
    assert.equal(d.q('[data-novie-door-since]'), null, 'since when isn’t known');
    await lookAgain(d);
    assert.match(note(d), /isn’t saved as off/, 'the next look does not hide it');
    w.ctl.post = null;
    await click(d, d.byText('button', 'Save'));
    assert.deepEqual(posts(d), [[PAGE, { on: false }], [PAGE, { on: false }]]);
    assert.equal(note(d), 'It’s off. Everything she had open through this is closed.'); assert.equal(d.byText('button', 'Save'), undefined);
    assert.equal(d.w.document.activeElement, sw(d));
  });
});

test('the warning is still there after a reload, and only for an "off" that isn\'t saved', async () => {
  await run(world({ saved: false }), async (d) => {
    await mount(d);
    assert.equal(checked(d), 'false'); assert.match(note(d), /^This isn’t saved as off on the server\. Save it, so that it stays off after a restart too\.$/);
    assert.ok(d.byText('button', 'Save'));
  });
  for (const over of [{ saved: true }, { on: true, saved: true }]) await run(world(over), async (d) => { await mount(d); assert.equal(d.q('[data-novie-door-unsaved]'), null); assert.equal(d.byText('button', 'Save'), undefined); });
});

test('not saved and still closing: both are said', async () => {
  const w = world({ on: true }); w.ctl.post = unsaved(w, 'closing');
  await run(w, async (d) => { await mount(d); await click(d, sw(d)); assert.match(note(d), /still closing\.This isn’t saved as off/); });
});

test('off that did not work is never shown as off; neither is an answer that never came', async () => {
  const still = world({ on: true }); still.ctl.post = () => still.down(500);
  await run(still, async (d) => { await mount(d); await click(d, sw(d)); assert.equal(checked(d), 'true'); assert.match(note(d), /still on\. Try again/); });
  const lost = world({ on: true });
  lost.ctl.post = () => { lost.ctl.get = 'lost'; return lost.down('lost'); };
  await run(lost, async (d) => {
    await mount(d); await click(d, sw(d));
    assert.equal(checked(d), 'true'); assert.match(note(d), /isn’t clear whether this is on or off/);
    lost.ctl.get = 200; await lookAgain(d);
    assert.equal(note(d), '', 'known again');
  });
});

test('on that did not work stays off and says so', async () => {
  const w = world(); w.ctl.post = () => w.down(503);
  await run(w, async (d) => { await mount(d); await click(d, sw(d)); assert.equal(checked(d), 'false'); assert.match(note(d), /still off\. Try again/); });
});

test('the server can\'t tell: no switch position is guessed, and it can still be turned off', async () => {
  const w = world({ on: true }); w.ctl.get = 503;
  await run(w, async (d) => {
    await mount(d);
    assert.equal(sw(d), null); assert.match(d.text(), /can’t say right now whether this is on/);
    w.ctl.get = 200;
    await click(d, d.byText('button', 'Turn it off'));
    assert.deepEqual(posts(d), [[PAGE, { on: false }]]);
    assert.equal(checked(d), 'false'); assert.match(note(d), /^It’s off\./);
  });
});

test('moved on another device: the next look shows it, and an old sentence goes; a failed look says that this is the last known state', async () => {
  const w = world({ on: true });
  await run(w, async (d) => {
    await mount(d); await click(d, sw(d)); assert.match(note(d), /^It’s off/);
    w.st.on = true; await lookAgain(d);
    assert.equal(checked(d), 'true'); assert.equal(note(d), '');
    w.ctl.get = 502; await lookAgain(d);
    assert.equal(checked(d), 'true'); assert.match(note(d), /^Can’t check right now\. At the last look \(.+\) it was on\.$/); assert.equal(d.q('[data-novie-door-since]'), null);
    w.ctl.get = 404; await lookAgain(d);
    assert.equal(root(d).innerHTML, '', 'taken away on the server: gone here');
  });
});

test('after a tap, a check that fails or comes damaged takes the sentence away: it says that it can\'t be checked, what was known last and when', async () => {
  const clock = new Intl.DateTimeFormat('en-GB', { timeStyle: 'short' });
  for (const [connections, was] of [['closed', /^It’s off\. Everything/], ['closing', /still closing/], [undefined, /^It’s off\.$/]]) for (const broken of [500, 502, 503, 'lost', 'damaged']) {
    const w = world({ on: true }); w.ctl.post = () => { w.st.on = false; return { ...w.st, connections }; };
    const real = w.handler; let cut = false;
    await run({ handler: (rel, method, body) => (cut && rel === PAGE && method === 'GET' ? (broken === 'damaged' ? { on: 'yes' } : w.down(broken)) : real(rel, method, body)) }, async (d) => {
      await mount(d); const before = clock.format(new Date()); await click(d, sw(d)); const after = clock.format(new Date());
      assert.match(note(d), was);
      cut = true; await lookAgain(d);
      const said = /^Can’t check right now\. At the last look \((.+)\) it was off\.$/.exec(note(d));
      assert.ok(said, `${connections} ${broken}: ${note(d)}`); assert.ok([before, after].includes(said[1]), said[1]);
      cut = false; await lookAgain(d);
      assert.equal(note(d), ''); assert.match(d.q('[data-novie-door-since]')?.textContent ?? 'none', /^(Off since|none)/);
    });
  }
  const w = world({ on: true }); w.ctl.post = () => w.down(500);
  await run(w, async (d) => { await mount(d); await click(d, sw(d)); assert.match(note(d), /still on/); w.ctl.get = 502; await lookAgain(d); assert.match(note(d), /^Can’t check right now.*it was on\.$/); });
});

test('"on" with every answer lost: it may be on, so no position is shown and "Turn it off" is there', async () => {
  const w = world(); w.ctl.post = () => { w.st.on = true; w.ctl.get = 'lost'; return w.down('lost'); };
  await run(w, async (d) => {
    await mount(d); await click(d, sw(d));
    assert.equal(sw(d), null, 'neither on nor off is claimed'); assert.equal(d.q('[data-novie-door]').getAttribute('data-novie-door'), 'unknown');
    assert.match(note(d), /isn’t clear whether this is on or off\.$/);
    const off = d.byText('button', 'Turn it off'); assert.equal(d.w.document.activeElement, off, 'the keyboard is on it');
    await lookAgain(d); assert.ok(d.byText('button', 'Turn it off'), 'still there while nothing answers');
    // Turned off by hand: nothing is confirmed while that is on its way, nor when its answer gets lost too.
    const unsure = (when) => { assert.equal(sw(d), null, when); assert.equal(d.q('[data-novie-door]').getAttribute('data-novie-door'), 'unknown', when); assert.ok(d.byText('button', 'Turn it off'), when); };
    let answer;
    w.ctl.post = () => new Promise((resolve, reject) => { answer = () => reject(new TypeError('fetch failed')); });
    await click(d, off);
    unsure('while "off" is on its way'); assert.equal(note(d), 'Closing…'); assert.equal(d.byText('button', 'Turn it off').disabled, true);
    await d.act(async () => { answer(); }); await d.settle(); await d.settle();
    unsure('"off" got lost'); assert.match(note(d), /isn’t clear whether this is on or off\.$/); assert.equal(d.byText('button', 'Turn it off').disabled, false);
    w.ctl.post = () => new Promise((resolve) => { answer = () => { w.ctl.get = 200; w.st.on = false; resolve({ ...w.st, connections: 'closed' }); }; });
    await click(d, d.byText('button', 'Turn it off'));
    unsure('while the second "off" is on its way');
    await d.act(async () => { answer(); }); await d.settle(); await d.settle();
    assert.equal(checked(d), 'false', 'off once the server says so');
    // "On" with every answer lost once more, and this time "off" is answered at once.
    w.ctl.post = () => { w.st.on = true; w.ctl.get = 'lost'; return w.down('lost'); }; await click(d, sw(d)); unsure('again');
    d.requests.length = 0; w.ctl.post = null; w.ctl.get = 200; await click(d, d.byText('button', 'Turn it off'));
    assert.deepEqual(posts(d), [[PAGE, { on: false }]]);
    assert.equal(checked(d), 'false'); assert.match(note(d), /^It’s off\. Everything/); assert.equal(d.byText('button', 'Turn it off'), undefined);
  });
  // Not turned off by hand: the next answer shows what is.
  const later = world(); later.ctl.post = () => { later.st.on = true; later.ctl.get = 'lost'; return later.down('lost'); };
  await run(later, async (d) => { await mount(d); await click(d, sw(d)); later.ctl.get = 200; await lookAgain(d); assert.equal(checked(d), 'true'); assert.equal(note(d), ''); });
});

test('"Save" on its way: the warning and the button stay until the server has answered', async () => {
  const w = world({ saved: false }); let answer;
  w.ctl.post = () => new Promise((resolve) => { answer = () => { w.st.saved = true; resolve({ ...w.st, connections: 'closed' }); }; });
  await run(w, async (d) => {
    await mount(d); await click(d, d.byText('button', 'Save'));
    assert.equal(note(d), 'Closing…This isn’t saved as off on the server. Save it, so that it stays off after a restart too.'); assert.equal(d.byText('button', 'Save').disabled, true);
    await d.act(async () => { answer(); }); await d.settle(); await d.settle();
    assert.doesNotMatch(note(d), /isn’t saved/); assert.equal(d.byText('button', 'Save'), undefined);
  });
});

test('a tap after a failed check: that the switch shows an old state is still said, on the way and when the answer gets lost', async () => {
  const w = world({ on: true }); let answer;
  w.ctl.post = () => new Promise((resolve, reject) => { answer = () => reject(new TypeError('fetch failed')); });
  await run(w, async (d) => {
    await mount(d); w.ctl.get = 502; await lookAgain(d); await click(d, sw(d));
    assert.match(note(d), /^Closing…Can’t check right now\. At the last look \(.+\) it was on\.$/);
    await d.act(async () => { answer(); }); await d.settle(); await d.settle();
    assert.equal(checked(d), 'true'); assert.match(note(d), /isn’t clear whether this is on or off\.Can’t check right now.*it was on\.$/);
  });
  // The first lost answer says it too, without a failed check before.
  const lost = world({ on: true }); lost.ctl.post = () => { lost.ctl.get = 'lost'; return lost.down('lost'); };
  await run(lost, async (d) => { await mount(d); await click(d, sw(d)); assert.match(note(d), /At the last look \(.+\) it was on\.$/); });
});

test('somebody else tapped in between: the page says what is, neither "closed" nor "it didn\'t work", and "Closing…" ends', async () => {
  // "Off" was taken, then an "on" came from another tab: the answer says on, and nothing about connections.
  const off = world({ on: true }); off.ctl.post = () => ({ ...off.st });
  await run(off, async (d) => {
    await mount(d); await click(d, sw(d));
    assert.equal(checked(d), 'true'); assert.equal(note(d), 'It’s on. It was turned on in the meantime, on another device or in another tab.');
    off.st.on = false; await lookAgain(d); assert.equal(note(d), '', 'gone when it isn’t true any more');
  });
  // The same when that "off" couldn't be saved; and the word "closed" beside an "on" is never repeated.
  const held = world({ on: true }); held.ctl.post = () => json({ error: 'unavailable', connections: 'closed' }, 503);
  await run(held, async (d) => { await mount(d); await click(d, sw(d)); assert.equal(checked(d), 'true'); assert.match(note(d), /^It’s on\. It was turned on in the meantime/); });
  const on = world(); on.ctl.post = () => ({ ...on.st });
  await run(on, async (d) => {
    await mount(d); await click(d, sw(d));
    assert.equal(checked(d), 'false'); assert.equal(note(d), 'It’s off. It was turned off in the meantime, on another device or in another tab.');
    on.st.on = true; await lookAgain(d); assert.equal(note(d), '');
  });
});

test('two quick taps are one', async () => {
  const w = world();
  await run(w, async (d) => {
    await mount(d); const it = sw(d);
    await d.act(async () => { for (let i = 0; i < 2; i++) it.dispatchEvent(new d.w.MouseEvent('click', { bubbles: true, cancelable: true })); });
    await d.settle(); await d.settle();
    assert.deepEqual(posts(d), [[PAGE, { on: true }]]); assert.equal(checked(d), 'true');
  });
});

test('leaving the page while an answer is on its way: it is let go, and nothing asks any more', async () => {
  const w = world({ on: true }); let answer;
  w.ctl.post = () => new Promise((resolve) => { answer = () => { w.st.on = false; resolve({ ...w.st, connections: 'closed' }); }; });
  await run(w, async (d) => {
    await mount(d); await click(d, sw(d));
    await d.mount(d.React.createElement('p', null, 'elsewhere')); const asks = asked(d).length;
    await d.act(async () => { answer(); }); await d.settle(); await lookAgain(d);
    assert.equal(asked(d).length, asks); assert.equal(root(d).textContent, 'elsewhere');
  });
});

test('without a key of hers it says that she can\'t come in', async () => {
  await run(world({ on: true, token: null }), async (d) => { await mount(d); assert.equal(checked(d), 'true'); assert.match(d.q('[data-novie-door-key]').textContent, /no key for this yet, so she can’t come in/); });
  await run(world({ on: true }), async (d) => { await mount(d); assert.equal(d.q('[data-novie-door-key]'), null); });
});

// ── what she did last ──

const rows = (d) => d.qa('li').map((li) => [...li.querySelectorAll('[data-novie-door-kind], [data-novie-door-facts]')].map((s) => s.textContent).join(' | '));

test('the list: kind, project, how often, how it went; nothing else', async () => {
  const w = world({ on: true });
  w.ctl.entries = [
    row({ kind: 'chat', project: LAMP, diary: true, times: 3 }),
    row({ kind: 'document', project: { id: 'gone', name: null } }),
    row({ kind: 'project', result: 'missing' }),
    row({ kind: 'chat', project: LAMP, diary: true, result: 'diary_off' }),
    row({ kind: 'document', project: LAMP, result: 'unavailable' }),
    row({ kind: 'document', project: LAMP, result: 'too_long' }),
    row({ kind: 'chat', project: LAMP, diary: true, result: 'no_text' }),
    row({ kind: 'new_kind', result: 'new_word', at: NOW - 40 * 86400 }),
  ];
  await run(w, async (d) => {
    await mount(d); await click(d, d.byText('button', 'Show more'));
    assert.deepEqual(rows(d), [
      'Chat that used your Diary | Lighthouse · 3 times',
      'Document | Deleted project',
      'What’s in a project | not found',
      'Chat that used your Diary | Lighthouse · not read, she may not use your Diary',
      'Document | Lighthouse · something in Noevia didn’t work, so she got nothing',
      'Document | Lighthouse · too long to read',
      'Chat that used your Diary | Lighthouse · no text there',
      'Something else | not known how it went',
    ]);
    assert.equal(d.qa('time')[0].getAttribute('datetime'), new Date(NOW * 1000).toISOString(), 'the server\'s seconds');
    assert.doesNotMatch(d.text(), /proj-lamp|gone|new_kind|new_word|dddd/, 'no ids and no raw words');
  });
});

test('every agreed kind and result has its own words, in every language', async () => {
  await withDom(server, { handler: () => undefined }, async (d) => {
    const m = await d.ssr('/src/v2/data/novie-in-noevia.ts');
    assert.deepEqual([...m.DOOR_KINDS], ['projects', 'project', 'goal', 'instructions', 'memory', 'document', 'chat', 'code', 'code_task', 'waiting', 'other']);
    assert.deepEqual([...m.DOOR_RESULTS], ['ok', 'missing', 'diary_off', 'off', 'slow', 'unavailable', 'too_long', 'no_text']);
    for (const loc of ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
      const words = (await d.ssr(`/src/v2/i18n/door/${loc}.ts`))[`${loc.replace('-', '_').toUpperCase()}_DOOR`];
      const kinds = m.DOOR_KINDS.map((k) => words[`door.kind.${k === 'other' ? 'else' : k}`]);
      assert.equal(new Set(kinds).size, kinds.length, loc); assert.ok(kinds.every(Boolean), loc);
      for (const r of [...m.DOOR_RESULTS.filter((x) => x !== 'ok'), 'unclear']) assert.ok(words[`door.result.${r}`], `${loc} ${r}`);
    }
  });
});

test('five at first, the rest on a tap; an empty list says so; a failed one is not an empty one', async () => {
  const w = world({ on: true }); w.ctl.entries = Array.from({ length: 12 }, (_, i) => row({ at: NOW - i * 700 }));
  await run(w, async (d) => {
    await mount(d);
    assert.equal(d.qa('li').length, 5);
    await click(d, d.byText('button', 'Show more')); assert.equal(d.qa('li').length, 12);
    await click(d, d.byText('button', 'Show less')); assert.equal(d.qa('li').length, 5);
    w.ctl.last = 503; await lookAgain(d);
    assert.equal(d.qa('li').length, 5); assert.match(d.q('[data-novie-door-list-failed]').textContent, /Newer things may be missing/);
  });
  await run(world(), async (d) => { await mount(d); assert.match(d.text(), /Nothing yet\./); });
  const bad = world(); bad.ctl.last = 503;
  await run(bad, async (d) => { await mount(d); assert.match(d.text(), /couldn’t be loaded/); assert.doesNotMatch(d.text(), /Nothing yet/); assert.equal(checked(d), 'false', 'the switch works without the list'); });
});

test('a damaged answer is an error, never "off" and never an empty list', async () => {
  await withDom(server, { handler: () => undefined }, async (d) => {
    const m = await d.ssr('/src/v2/data/novie-in-noevia.ts');
    for (const bad of [null, {}, [], { on: 'false' }, { on: 0 }]) assert.throws(() => m.parseDoor(bad), JSON.stringify(bad));
    for (const bad of [null, {}, [], { entries: {} }]) assert.throws(() => m.parseDoorEntries(bad), JSON.stringify(bad));
    assert.deepEqual(m.parseDoor({ on: true, saved: true, changedAt: null, token: null, diary: true }), { on: true, saved: true, changedAt: null, hasKey: false });
    for (const saved of [undefined, null, 'true', false]) assert.equal(m.parseDoor({ on: false, saved }).saved, false, 'saved is only what the server calls saved');
    const project = (p) => m.parseDoorEntries({ entries: [{ at: NOW, kind: 'goal', project: p, result: 'ok' }] })[0].project;
    for (const odd of [[], {}, 'x', 7, { id: 'a' }, { id: 'a', name: 3 }, { id: 'a', name: ' ' }]) assert.equal(project(odd), null, `${JSON.stringify(odd)} is unknown, not deleted`);
    assert.deepEqual(project({ id: 'a', name: null }), { name: null }); assert.deepEqual(project(LAMP), { name: 'Lighthouse' });
    assert.deepEqual(m.parseDoorEntries({ entries: [null, { kind: 'chat' }] }), [], 'a row without a time is left out');
  });
});
