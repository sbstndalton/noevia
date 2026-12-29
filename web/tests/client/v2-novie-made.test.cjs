'use strict';
// Files Novie made (src/v2/data/novie-made.ts, surfaces/NovieMade.tsx): a card for each under her message, nothing fetched before he presses, words as words, a page or a drawing only
// behind the wall, and nothing believed by its name. A made-up server; no network.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const soon = () => new Date(Date.now() + 300000).toISOString();
const tick = async (n = 10) => { for (let i = 0; i < n; i += 1) await new Promise((r) => { setImmediate(r); }); };
const LEMON = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64');
const file = (n, name, type, data, more = {}) => ({ made: `a_${String(n).padStart(10, '0')}`, name, type, size: Buffer.byteLength(data), data: Buffer.from(data), ...more });
const refuse = (code, status = 409) => new Response(JSON.stringify({ event: 'error', code, retry_after: null }), { status });

/** The server as the page sees it. `as` is the type it found in the bytes. */
function madeUp(files = [], more = {}) {
  const she = { unlocked: true, answer: null }, asked = [], saved = [];
  let line = null;
  she.messages = [{ message: 'm_1', at: '2026-12-28T10:00:00Z', who: 'him', text: 'Make me a plan', cut: false, pictures: 0, made: [file(9, 'his.md', 'text/markdown', 'x')] }, { message: 'm_2', at: '2026-12-28T10:01:00Z', who: 'novie', text: 'Here it is.', cut: false, pictures: 0, ...(files.length ? { made: files.map(({ data, as, ...f }) => f) } : {}), ...more }];
  const deps = {
    fetch: async (url, init = {}) => {
      const p = url.replace('/api/novie-tab', '');
      asked.push({ p, headers: init.headers, signal: init.signal });
      const ok = (v) => new Response(JSON.stringify(v), { status: 200 });
      if (p === '/status') return ok(she.unlocked ? { unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: she.approval ? ['r_9'] : [], waiting: [], approval: she.approval ?? null } : { unlocked: false });
      if (p.startsWith('/history')) return ok({ messages: she.messages, older: null });
      if (p === '/send') return new Response(new ReadableStream({ start(c) { line = c; } }), { status: 200 });
      if (p.startsWith('/made?made=')) {
        if (she.answer) return she.answer(init);
        const f = files.find((x) => x.made === p.split('=')[1]);
        return f ? new Response(f.data, { status: 200, headers: { 'content-type': f.as ?? (/^image\/(?!svg)/.test(f.type) ? f.type : f.type === 'application/octet-stream' ? f.type : 'text/plain; charset=utf-8') } }) : refuse('not_found');
      }
      return refuse('not_found');
    },
    touch: async () => ({ id: 'k' }), uuid: () => 'id-1', tab: () => 't1', now: () => Date.now(), later: () => () => {}, visible: () => true, opening: { take: () => false, still: () => false },
  };
  const say = (...events) => line.enqueue(new TextEncoder().encode(events.map((e) => `data: ${JSON.stringify(e)}\n\n`).join('')));
  return { she, asked, saved, deps, say, cut: () => line.close(), fetched: () => asked.filter((a) => a.p.startsWith('/made')) };
}
async function page(d, m) {
  globalThis.DOMParser = d.w.DOMParser; globalThis.XMLSerializer = d.w.XMLSerializer;
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'), { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx'), tab = new NovieTab('u1', m.deps);
  tab.made.deps.save = (bytes, name) => m.saved.push([name, Buffer.from(bytes).toString()]);
  await d.mount(d.React.createElement(NovieChat, { tab }));
  await d.waitFor(() => d.q('[data-novie-tab="open"] [data-line="m_2"]'), { what: 'her page' });
  return tab;
}
const press = async (d, el) => { await d.click(el); await d.act(async () => { await tick(20); }); };
const card = (d, n) => d.qa('[data-novie-made-file]')[n];
const look = async (d, n) => { await press(d, card(d, n).querySelector('.nt-made-look')); return d.waitFor(() => d.q('[data-novie-made-open]:not([data-novie-made-open=fetching])'), { what: 'the file' }); };
const shut = async (d) => { await d.act(async () => { d.w.document.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); }); await d.waitFor(() => !d.q('[data-novie-made-open]')); };

test('a card for each file: name, what it is and how large; nothing is fetched before he presses, none under his own words, and an older door changes nothing', async () => {
  const all = [file(1, 'plan.md', 'text/markdown', '# Plan'), file(2, 'counter.html', 'text/html', '<h1>7</h1>'), file(3, 'lemon.svg', 'image/svg+xml', '<svg/>'), file(4, 'lemon.png', 'image/png', LEMON), file(5, 'plan.pdf', 'application/pdf', '%PDF-1.7'), file(6, 'seeds.bin', 'application/x-new', 'abc'), file(7, 'run.py', 'text/plain', 'print(1)')];
  await withDom(server, {}, async (d) => {
    const m = madeUp(all); await page(d, m); await d.settle(40);
    assert.equal(d.qa('[data-novie-made]').length, 1); assert.equal(d.q('[data-line="m_1"]').parentElement.textContent.includes('his.md'), false);
    assert.deepEqual(d.qa('.nt-made-what small').map((x) => x.textContent.replace(/ · .*/, '')), ['Markdown', 'Web page', 'Drawing', 'Picture', 'PDF', 'File', 'Text']);
    assert.match(d.qa('.nt-made-what small')[0].textContent, /·\s6\s(B|bytes)/i);
    assert.deepEqual(d.qa('button.nt-made-look').map((b) => b.getAttribute('aria-label').replace(/, .*/, '')), ['Open plan.md', 'Open counter.html', 'Open lemon.svg', 'Open lemon.png', 'Open run.py'], 'a PDF and an unknown file have only Save');
    assert.deepEqual(d.qa('[data-novie-made-save]').map((b) => b.getAttribute('aria-label')), all.map((f) => `Save ${f.name}`));
    assert.match(card(d, 4).textContent, /Can’t be shown here yet, only saved\./);
    assert.equal(m.fetched().length, 0, 'nothing is fetched before a press');
    await press(d, card(d, 4).querySelector('[data-novie-made-save]'));
    assert.deepEqual(m.saved, [['plan.pdf', '%PDF-1.7']]);
    assert.deepEqual(m.fetched().map((a) => [a.p, a.headers['x-novie-file']]), [['/made?made=a_0000000005', 'name=plan.pdf']], 'the name is in a header, not in the address');
  });
  await withDom(server, {}, async (d) => { const m = madeUp(); await page(d, m); assert.equal(d.q('[data-novie-made]'), null); });
});

test('words are shown as words, all of them can be copied, and nothing in them becomes part of the page', async () => {
  const evil = '# Hi <img src=x onerror="window.__bad=1"><script>window.__bad=1</script>\n[a](javascript:1) \u202egnp.exe';
  await withDom(server, {}, async (d) => {
    const long = `${'a'.repeat(512 * 1024)}THE END`, m = madeUp([file(1, 'plan.md', 'text/markdown', evil), file(2, 'long.txt', 'text/plain', long), file(3, 'empty.txt', 'text/plain', '')]); await page(d, m);
    const copied = []; Object.defineProperty(d.w.navigator, 'clipboard', { configurable: true, value: { writeText: async (t) => { copied.push(t); } } });
    if (globalThis.navigator !== d.w.navigator) Object.defineProperty(globalThis.navigator, 'clipboard', { configurable: true, value: d.w.navigator.clipboard });
    let open = await look(d, 0);
    const words = open.querySelector('.nt-made-words');
    assert.equal(words.textContent, evil.replace('\u202e', '<U+202E>')); assert.equal(words.children.length, 0); assert.equal(words.tabIndex, 0); assert.equal(d.w.__bad, undefined);
    assert.match(open.textContent, /What Novie made · Markdown/);
    await press(d, open.querySelector('[data-novie-made-copy]')); assert.deepEqual(copied, [evil]); assert.match(open.textContent, /Copied/);
    await press(d, open.querySelector('[data-novie-made-save]')); assert.deepEqual(m.saved, [['plan.md', evil]]); assert.equal(m.fetched().length, 1, 'what is here is not fetched again');
    await shut(d); assert.equal(d.w.document.body.textContent.includes('onerror'), false, 'closed, nothing of it stays');
    open = await look(d, 1); assert.match(open.textContent, /Only the beginning is shown/); assert.equal(open.querySelector('.nt-made-words').textContent.length, 512 * 1024);
    await press(d, open.querySelector('[data-novie-made-copy]')); assert.equal(copied[1], long); await shut(d);
    open = await look(d, 2); assert.match(open.textContent, /This file is empty/); await shut(d);
    Object.defineProperty(globalThis.navigator, 'clipboard', { configurable: true, value: { writeText: async () => { throw new Error('no'); } } });
    open = await look(d, 0); await press(d, open.querySelector('[data-novie-made-copy]')); assert.match(open.textContent, /Couldn’t copy it/); assert.equal(/Copied/.test(open.textContent), false);
  });
});

test('a web page and a drawing stand only behind the wall, without scripts; a picture is large; the name decides nothing', async () => {
  const evil = '<h1 style="color:red">Lemons</h1><script>window.__bad=1</script><a href="//x.y">out</a>', svg = '<svg viewBox="0 0 9 9" onload="window.__bad=1"><a href="//x.y"><circle r="4"/></a></svg>';
  await withDom(server, {}, async (d) => {
    const { walled, easel, MOST } = await d.ssr('/src/v2/lib/wall.ts'), drawn = []; easel.load = async (from) => from; easel.paint = async (from, w, h, good) => { drawn.push([from, w, h]); if (/refuse/.test(from)) throw new Error('no'); return !good({ clear: false, one: false }) ? null : /half/.test(from) ? `data:image/svg+xml,${from}` : 'data:image/png;base64,AAAA'; };
    const m = madeUp([file(1, 'holiday.png', 'text/html', evil), file(2, 'lemon.svg', 'image/svg+xml', svg), file(3, 'page.html', 'text/plain', evil), file(4, 'lemon.txt', 'image/png', LEMON),
      file(5, 'lies.png', 'image/png', evil, { as: 'text/plain; charset=utf-8' }), file(6, 'lies.html', 'text/html', LEMON, { as: 'image/png' }), file(7, 'big.html', 'text/html', `<p>${'a'.repeat(MOST)}`), file(8, 'no.svg', 'image/svg+xml', '<svg viewBox="0 0 9 9"><!-- refuse --></svg>'), file(9, 'half.svg', 'image/svg+xml', '<svg viewBox="0 0 9 9"><!-- half --></svg>'), file(10, 'broken.svg', 'image/svg+xml', '<svg><g></svg>')]);
    await page(d, m);
    const nothing = () => assert.equal(d.qa('h1[style], svg[viewBox="0 0 9 9"], a[href="//x.y"]').length, 0, 'nothing of hers in our own page');
    let open = await look(d, 0); const frame = open.querySelector('iframe');
    assert.deepEqual([frame.getAttribute('sandbox'), frame.getAttribute('srcdoc') === walled(evil), frame.getAttribute('src'), frame.getAttribute('referrerpolicy')], ['', true, null, 'no-referrer']);
    assert.match(open.textContent, /Closed off/); assert.match(open.querySelector('[data-novie-still]').textContent, /scripts don’t run here/); nothing(); await shut(d);
    open = await look(d, 1); await d.waitFor(() => d.q('.nt-drawing img')); assert.equal(open.querySelector('img').getAttribute('src'), 'data:image/png;base64,AAAA', 'points only'); assert.equal(drawn.length, 1); assert.ok(!d.w.document.body.innerHTML.includes('data:image/svg'));
    const drawing = open.querySelector('.nt-drawing'), menu = new d.w.MouseEvent('contextmenu', { bubbles: true, cancelable: true }); await d.act(async () => { drawing.dispatchEvent(menu); }); assert.deepEqual([menu.defaultPrevented, drawing.querySelector('img').getAttribute('draggable')], [true, 'false'], 'only to be looked at'); nothing(); await shut(d);
    open = await look(d, 2); assert.equal(open.querySelector('.nt-made-words').textContent, evil, 'text called page.html is text'); assert.equal(open.querySelector('iframe'), null); nothing(); await shut(d);
    open = await look(d, 3); assert.equal(open.querySelector('img.nt-large').getAttribute('src'), `data:image/png;base64,${LEMON.toString('base64')}`); await shut(d);
    for (const n of [4, 5]) { open = await look(d, n); assert.match(open.textContent, /can’t be shown here\. You can save it/); assert.equal(open.querySelector('img, iframe, pre'), null); assert.ok(open.querySelector('[data-novie-made-save]')); nothing(); await shut(d); }
    for (const n of [7, 8, 9]) { open = await look(d, n); await d.waitFor(() => d.q('[data-novie-undrawn]')); assert.match(open.textContent, /This drawing can’t be shown/); assert.equal(open.querySelector('img'), null, 'never the drawing itself'); await press(d, open.querySelector('[data-novie-made-save]')); await shut(d); }
    assert.deepEqual(m.saved.map(([n]) => n), ['no.svg', 'half.svg', 'broken.svg'], 'but it can be saved');
    open = await look(d, 6); assert.match(open.textContent, /Too large to show here/); assert.equal(open.querySelector('iframe'), null); assert.equal(d.w.__bad, undefined);
  });
});

test('one that is gone says so, one that didn\'t arrive can be asked for again, and a closed door locks the page', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp([file(1, 'plan.md', 'text/markdown', '# Plan'), file(2, 'seeds.bin', 'application/octet-stream', 'abc')]), tab = await page(d, m);
    m.she.answer = () => refuse('lost', 503);
    let open = await look(d, 0); assert.match(open.querySelector('p[role=alert]').textContent, /couldn’t be fetched/);
    // Not all of it is not her file either.
    m.she.answer = () => new Response('# Pl', { status: 200, headers: { 'content-type': 'text/plain; charset=utf-8' } });
    await press(d, open.querySelector('[data-novie-made-again]')); assert.match(d.q('[data-novie-made-open=lost]').textContent, /couldn’t be fetched/); assert.equal(d.q('.nt-made-words'), null);
    m.she.answer = null; await press(d, d.q('[data-novie-made-again]')); await d.waitFor(() => d.q('.nt-made-words')); await shut(d);
    m.she.answer = () => refuse('not_found');
    open = await look(d, 0); assert.match(open.textContent, /This file is gone/); assert.equal(open.querySelector('[data-novie-made-again]'), null); await shut(d);
    assert.match(card(d, 0).querySelector('[role=status]').textContent, /This file is gone/); const n = m.fetched().length;
    await press(d, card(d, 0).querySelector('.nt-made-look')); await press(d, card(d, 0).querySelector('.nt-made-save')); assert.equal(m.fetched().length, n, 'nothing asks for it again');
    await press(d, card(d, 1).querySelector('.nt-made-save')); assert.match(card(d, 1).textContent, /This file is gone/); assert.deepEqual(m.saved, []);
    // Closed while it is on its way: it is dropped.
    await tab.made.clear();
    m.she.answer = (init) => new Promise((_, no) => { init.signal.addEventListener('abort', () => no(new Error('aborted'))); });
    await press(d, card(d, 0).querySelector('.nt-made-look')); assert.match(d.q('[data-novie-made-open=fetching]').textContent, /Fetching it/); await shut(d); assert.equal(m.fetched().at(-1).signal.aborted, true);
    m.she.answer = () => refuse('locked', 423);
    await press(d, card(d, 0).querySelector('.nt-made-look')); await d.waitFor(() => d.q('[data-novie-tab="locked"]')); assert.equal(d.q('[data-novie-made-open]'), null); assert.deepEqual(tab.made.snapshot(), { open: null, cards: {} });
  });
});

test('they come with her answer, and the open one stays when the history draws that line anew', async () => {
  await withDom(server, {}, async (d) => {
    const plan = file(1, 'plan.md', 'text/markdown', '# Plan'), { data, ...entry } = plan, m = madeUp([plan]);
    m.she.messages = [{ ...m.she.messages[1], made: undefined }];
    const tab = await page(d, m); assert.equal(d.q('[data-novie-made]'), null);
    await d.act(async () => { tab.type('A plan, please'); void tab.send(); await tick(); m.say({ event: 'accepted', run: 'r_1' }, { event: 'reply', run: 'r_1', result: 'stopped', code: null, text: 'Here.', cut: false, pictures: 0, shown: [], made: [entry] }, { event: 'end' }); m.cut(); await tick(20); });
    await look(d, 0); assert.equal(d.q('.nt-made-words').textContent, '# Plan');
    m.she.messages = [...m.she.messages, { message: 'm_3', at: new Date().toISOString(), who: 'him', text: 'A plan, please', cut: false, pictures: 0 }, { message: 'm_4', at: new Date().toISOString(), who: 'novie', text: 'Here.', cut: false, pictures: 0, made: [entry] }];
    await d.act(async () => { await tab.refresh(true); await tick(20); });
    assert.ok(d.q('[data-line="m_4"] [data-novie-made]')); assert.equal(d.q('.nt-made-words')?.textContent, '# Plan');
  });
});

test('a question of hers is never hidden behind an open file: a line in its window says so and leads there', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp([file(1, 'plan.md', 'text/markdown', '# Plan')]), tab = await page(d, m);
    await look(d, 0); assert.equal(d.q('[data-novie-behind]'), null);
    m.she.approval = { run: 'r_9', request: 'a_9', generation: 1, command: 'ls', reason: 'looks', choices: ['once', 'deny'], expires: soon() };
    await d.act(async () => { await tab.refresh(true); await tick(20); });
    const line = await d.waitFor(() => d.q('[data-novie-made-open] [data-novie-behind="question"]')); assert.equal(d.q('.nt-made-words').textContent, '# Plan', 'he reads on until he presses it');
    await press(d, line); await d.waitFor(() => !d.q('[data-novie-made-open]')); await d.waitFor(() => d.w.document.activeElement?.hasAttribute('data-novie-ask'));
  });
});

test('a drawing keeps its proportions, is sharp, and never has more points than a phone can hold', async () => {
  await withDom(server, {}, async (d) => {
    const { pointsOf } = await d.ssr('/src/v2/lib/wall.ts'), of = (...a) => { const { w, h } = pointsOf(...a); return [w, h]; };
    assert.deepEqual(of('120', '80px', null, 1), [1200, 800]); assert.deepEqual(of(null, null, '0 0 120 80', 2), [2400, 1600]); assert.deepEqual(of('100%', '100%', '0,0,120,80', 1), [1200, 800]); assert.deepEqual(of('60', null, '0 0 120 80', 1), [1200, 800]);
    assert.deepEqual(of(null, null, null, 1), [1146, 860], 'no size at all'); assert.deepEqual(of('0', '-3', '0 0 0 0', 1), [1146, 860]);
    for (const a of [['120', '80', null, 9], ['1e9', '1e9', null, 3], ['1', '1e9', null, 3], ['1e9', '1', null, 3], ['1e300', '1e300', '0 0 1e300 1e300', 3], [null, null, 'x y z', NaN]]) { const [w, h] = of(...a); assert.ok(w >= 1 && h >= 1 && w <= 8192 && h <= 8192 && w * h <= 8_000_000, `${a}: ${w} x ${h}`); }
  });
});

test('an empty sheet is no photograph; a picture inside that is covered or can not be loaded spoils nothing', async () => {
  await withDom(server, {}, async (d) => {
    globalThis.DOMParser = d.w.DOMParser; globalThis.XMLSerializer = d.w.XMLSerializer;
    const { asPicture, easel } = await d.ssr('/src/v2/lib/wall.ts'), PNG = 'data:image/png;base64,AAAA', rests = [];
    let looks; easel.load = async (from) => from; easel.rest = async (ms) => { rests.push(ms); };
    const of = async (inner, ...seen) => { looks = 0; rests.length = 0; easel.paint = async (_from, _w, _h, good) => (good({ clear: false, one: false, ...seen[Math.min(looks++, seen.length - 1)] }) ? PNG : null); return asPicture(`<svg viewBox="0 0 9 9">${inner}</svg>`, 1); };
    const two = '<rect width="9" height="9"/><text>Hi</text>';
    assert.equal(await of(two, {}), PNG); assert.equal(await of(two, { clear: true, one: true }), null, 'nothing at all'); assert.equal(await of(two, { one: true }), null, 'one colour, though it has parts');
    assert.equal(await of('<rect width="9" height="9"/>', { one: true }), PNG, 'a sheet of one colour that she drew'); assert.equal(await of('<defs><path id="a"/><path id="b"/></defs><rect width="9" height="9"/>', { one: true }), PNG, 'what is only kept for use is no part'); assert.equal(looks, 1);
    // An engine that says too early that it is ready: once more, and once more, and then it is said.
    const empty = { clear: true, one: true };
    assert.equal(await of(two, empty, {}), PNG); assert.equal(looks, 2); assert.equal(await of(two, { one: true }, {}), PNG); assert.equal(await of(two, empty, empty, {}), PNG); assert.equal(looks, 3);
    assert.equal(await of(two, empty), null); assert.equal(looks, 3); assert.ok(rests.length === 2 && rests.reduce((a, b) => a + b) < 500, String(rests));
    for (const pic of ['<image href="https://x.y/a.png"/>', '<image href="data:image/png;base64,AA=="/><rect width="9" height="9"/>', '<image/>']) { assert.equal(await of(`${pic}${two}`, {}), PNG, pic); assert.equal(looks, 1); }
  });
});

test('leaving her page closes the open file, and a sign-out leaves nothing of any', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp([file(1, 'plan.md', 'text/markdown', '# Plan'), file(2, 'b.bin', 'application/octet-stream', 'abc')]), tab = await page(d, m), { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx');
    await look(d, 0); assert.ok(tab.made.snapshot().open.got);
    await d.mount(d.React.createElement('p', null, 'Elsewhere')); assert.equal(tab.made.snapshot().open, null, 'its bytes are gone');
    await d.mount(d.React.createElement(NovieChat, { tab })); await d.waitFor(() => card(d, 0)); assert.equal(d.q('[data-novie-made-open]'), null, 'it does not stand there again');
    await look(d, 0); let go; m.she.answer = () => new Promise((r) => { go = () => r(new Response('abc', { headers: { 'content-type': 'application/octet-stream' } })); });
    await d.act(async () => { void tab.made.save({ made: 'a_0000000002', name: 'b.bin', type: 'application/octet-stream', size: 3 }); await tick(); });
    await d.act(async () => { tab.close(); go(); await tick(20); });
    assert.deepEqual([tab.made.snapshot(), m.fetched().at(-1).signal.aborted, m.saved], [{ open: null, cards: {} }, true, []]);
  });
});

test('a lock drops what is on its way to be saved, and what a card said', async () => {
  await withDom(server, {}, async (d) => {
    const m = madeUp([file(1, 'plan.md', 'text/markdown', '# Plan'), file(2, 'b.bin', 'application/octet-stream', 'abc')]), tab = await page(d, m);
    m.she.answer = () => refuse('not_found'); await press(d, card(d, 0).querySelector('.nt-made-save')); assert.equal(tab.made.snapshot().cards.a_0000000001, 'gone');
    let go; m.she.answer = () => new Promise((r) => { go = () => r(new Response('abc', { headers: { 'content-type': 'application/octet-stream' } })); });
    await press(d, card(d, 1).querySelector('.nt-made-save')); assert.equal(tab.made.snapshot().cards.a_0000000002, 'fetching');
    m.she.unlocked = false; await d.act(async () => { await tab.refresh(true); await tick(20); }); await d.waitFor(() => d.q('[data-novie-tab="locked"]'));
    assert.equal(m.fetched().at(-1).signal.aborted, true); await d.act(async () => { go(); await tick(20); });
    assert.deepEqual([tab.made.snapshot(), m.saved], [{ open: null, cards: {} }, []], 'nothing is saved behind the lock');
  });
});

test('stopped before a word, her file stays where he saw it until the history names it, and then stands there once', async () => {
  await withDom(server, {}, async (d) => {
    const plan = file(1, 'plan.md', 'text/markdown', '# Plan'), { data, ...entry } = plan, m = madeUp([plan]);
    m.she.messages = [{ ...m.she.messages[1], made: undefined }]; const tab = await page(d, m), again = async () => { await d.act(async () => { await tab.refresh(true); await tick(20); }); };
    await d.act(async () => { tab.type('A plan'); void tab.send(); await tick(); m.say({ event: 'accepted', run: 'r_1' }, { event: 'reply', run: 'r_1', result: 'stopped', code: null, text: '', cut: false, pictures: 0, shown: [], made: [entry] }, { event: 'end' }); m.cut(); await tick(20); });
    const at = () => new Date().toISOString(); m.she.messages = [...m.she.messages, { message: 'm_3', at: at(), who: 'him', text: 'A plan', cut: false, pictures: 0 }];
    for (let i = 0; i < 2; i += 1) { await again(); assert.equal(d.qa('[data-novie-made-file]').length, 1); assert.ok(d.q('[data-line="m_3"]').compareDocumentPosition(card(d, 0)) & 4, 'under his message'); }
    m.she.messages = [...m.she.messages, { message: 'm_4', at: at(), who: 'him', text: 'And now?', cut: false, pictures: 0 }, { message: 'm_5', at: at(), who: 'novie', text: 'Here.', cut: false, pictures: 0, made: [entry] }];
    await again(); assert.equal(d.qa('[data-novie-made-file]').length, 1); assert.ok(d.q('[data-line="m_5"] [data-novie-made-file]'));
  });
});

test('only what can be used is taken from the list, and a name hides nothing', async () => {
  await withDom(server, {}, async (d) => {
    const { madeOf } = await d.ssr('/src/v2/data/novie-made.ts');
    for (const none of [undefined, null, [], 'x', {}, [null, 'x', { made: '../x', name: 'a', type: 'text/plain', size: 1 }, { made: 'a_1', name: 7, type: 'text/plain', size: 1 }, { made: 'a_1', name: 'a', type: 'text/plain', size: -1 }]]) assert.deepEqual(madeOf(none), {});
    const e = (made, name, type = 'text/plain') => ({ made, name, type, size: 1 });
    assert.deepEqual(madeOf([e('a_1', '../../etc/lemon\u202egnp.exe'), e('a_1', 'twice'), e('a_2', 'x', 'toString'), e('a_3', '..')]).made.map((m) => [m.made, m.name, m.type]), [['a_1', 'lemongnp.exe', 'text/plain'], ['a_2', 'x', 'application/octet-stream'], ['a_3', 'file', 'text/plain']]);
    const long = `${'lemon-'.repeat(20)}holiday.jpg.exe`, m = madeUp([file(1, long, 'application/octet-stream', 'x')]); await page(d, m);
    assert.match(d.q('.nt-made-what bdi').textContent, /^lemon-.*….*holiday\.jpg\.exe$/, 'how it ends is always there'); assert.equal(d.q('[data-novie-made-save]').getAttribute('aria-label'), `Save ${long}`);
    assert.equal(madeOf(Array.from({ length: 12 }, (_, i) => e(`a_${i}`, 'x'))).made.length, 10);
  });
});

test('saved it is bytes and nothing more, under its clean name: a page of hers never opens with this app\'s own origin', async () => {
  await withDom(server, {}, async (d) => {
    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'), m = madeUp([file(1, 'x.html', 'text/html', '<script>1</script>')]), tab = new NovieTab('u1', m.deps), made = [], pressed = [];
    const was = [URL.createObjectURL, URL.revokeObjectURL], click = d.w.HTMLAnchorElement.prototype.click;
    URL.createObjectURL = (b) => { made.push(b); return 'blob:made-up'; }; URL.revokeObjectURL = () => {}; d.w.HTMLAnchorElement.prototype.click = function press() { pressed.push([this.getAttribute('href'), this.download, this.target]); };
    try { await tab.made.save({ made: 'a_0000000001', name: 'x.html', type: 'text/html', size: 18 }); } finally { [URL.createObjectURL, URL.revokeObjectURL] = was; d.w.HTMLAnchorElement.prototype.click = click; }
    assert.deepEqual(made.map((b) => [b.type, b.size]), [['application/octet-stream', 18]]); assert.deepEqual(pressed, [['blob:made-up', 'x.html', '']]);
  });
});

test('fetching a file ends when nothing comes, never while bytes keep coming, and can be tried again', { timeout: 25_000 }, async () => {
  await withDom(server, {}, async (d) => {
    const { ASK_MS } = await d.ssr('/src/v2/lib/within.ts'), plan = file(1, 'plan.md', 'text/markdown', '# Plan'), m = madeUp([plan]), tab = await page(d, m), waits = [];
    tab.made.deps.limit = (fn, ms) => { const w = { fn, ms, off: false }; waits.push(w); return () => { w.off = true; }; };
    const due = () => waits.filter((w) => !w.off), over = async () => { assert.deepEqual(due().map((w) => w.ms), [ASK_MS]); const [w] = due(); w.off = true; await d.act(async () => { w.fn(); await tick(20); }); };
    const how = () => tab.made.snapshot().open?.how, begin = (sel) => press(d, sel === 'again' ? d.q('[data-novie-made-again]') : card(d, 0).querySelector(sel));
    let line; const text = { status: 200, headers: { 'content-type': 'text/plain; charset=utf-8' } }, comes = (words) => d.act(async () => { line.enqueue(new TextEncoder().encode(words)); await tick(20); });
    // It never begins.
    m.she.answer = () => new Promise(() => {});
    await begin('.nt-made-look'); assert.equal(how(), 'fetching'); await over();
    assert.deepEqual([how(), m.fetched().at(-1).signal.aborted], ['lost', true]); assert.match(d.q('[data-novie-made-open=lost]').textContent, /couldn’t be fetched/);
    // Tried again it comes slowly: each piece begins the wait anew, and no older one ends it.
    m.she.answer = () => new Response(new ReadableStream({ start(c) { line = c; } }), text);
    await begin('again');
    for (const piece of ['# ', 'Pl']) { const [before] = due(); await comes(piece); assert.deepEqual([before.off, due().length, how()], [true, 1, 'fetching']); }
    await comes('an'); await d.act(async () => { line.close(); await tick(20); });
    assert.deepEqual([how(), d.q('.nt-made-words').textContent, due().length], ['here', '# Plan', 0]); await shut(d);
    // It stops in the middle, here on its way to be saved.
    await begin('.nt-made-save'); await comes('# Pl'); assert.equal(tab.made.snapshot().cards.a_0000000001, 'fetching'); await over();
    assert.deepEqual([tab.made.snapshot().cards.a_0000000001, m.saved, m.fetched().at(-1).signal.aborted], ['lost', [], true]);
    m.she.answer = null; await begin('.nt-made-save'); assert.deepEqual([m.saved, due().length], [[['plan.md', '# Plan']], 0]);
    // A refusal whose reason never comes, and more than a file of hers may have.
    m.she.answer = () => new Response(new ReadableStream({ start() {} }), { status: 409 });
    await begin('.nt-made-look'); await over(); assert.equal(how(), 'lost');
    m.she.answer = () => new Response(new ReadableStream({ start(c) { c.enqueue(new Uint8Array(5 * 1024 * 1024 + 1)); } }), text);
    await begin('again'); assert.deepEqual([how(), due().length, m.fetched().at(-1).signal.aborted], ['lost', 0, true]);
  });
});
