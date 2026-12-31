'use strict';
// Her notes (list and one note) — section 12 of the door contract.
// Made-up notes only; no network, no real accounts.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const ok = (body) => new Response(JSON.stringify(body), { status: 200, headers: { 'content-type': 'application/json' } });
const refuse = (code, status = 400) => new Response(JSON.stringify({ event: 'error', code, retry_after: null }), { status, headers: { 'content-type': 'application/json' } });
const soon = () => new Date(Date.now() + 300_000).toISOString();
const tick = (ms = 20) => new Promise((r) => setTimeout(r, ms));

const SAMPLE_NOTES = [
  { id: 'n_lemon', title: 'Lemon tree', kind: 'thing', line: 'Moved into the blue pot.', changed: '2026-12-20T17:03:00Z', links: ['n_balcony', 'n_water'], replaced_by: null },
  { id: 'n_balcony', title: 'Balcony', kind: null, line: null, changed: '2026-08-01T08:00:00Z', links: ['n_lemon'], replaced_by: null },
  { id: 'n_water', title: 'Watering routine', kind: 'decision', line: 'Twice a week in summer.', changed: '2026-12-18T10:00:00Z', links: ['n_lemon', 'n_old'], replaced_by: null },
  { id: 'n_old', title: 'Old watering plan', kind: 'decision', line: 'Water every day.', changed: '2026-06-14T07:20:00Z', links: ['n_lemon'], replaced_by: 'n_water' },
  { id: 'n_dup1', title: 'Duplicate', kind: 'idea', line: 'First note called Duplicate.', changed: '2026-07-01T09:00:00Z', links: [], replaced_by: null },
  { id: 'n_dup2', title: 'Duplicate', kind: 'idea', line: 'Second note called Duplicate.', changed: '2026-07-02T09:00:00Z', links: [], replaced_by: null },
  { id: 'n_many', title: 'Busy index', kind: 'system', line: 'Many outgoing links.', changed: '2026-12-01T09:00:00Z', links: Array.from({ length: 100 }, (_, i) => `k_${i}`), replaced_by: null },
  { id: 'n_unknown', title: 'Mystery', kind: 'diary', line: 'Unknown kind becomes other.', changed: '2026-12-02T09:00:00Z', links: [], replaced_by: 'n_missing_replacer' },
];

const SAMPLE_TEXTS = {
  n_lemon: {
    note: 'n_lemon',
    title: 'Lemon tree',
    text: '- Moved into the blue pot. See [[Balcony|the ledge]] and [[Duplicate]] and [[Missing]] and [[Watering routine]].\n  noted:: [[Dec 20th, 2026]]\n  about:: [[Balcony]]\n  custom:: kept verbatim\n- Prefers rainwater (bodyonlysecretword).\n  because:: Tap water leaves salt marks.\n  source:: [[Feb 30th, 2026]]\n- ~~Stands in the red pot.~~\n  replaced:: [[Dec 3rd, 2026]]\n',
    cut: false,
    // Intentionally omits `Watering routine` even though it exists in SAMPLE_NOTES, to prove no title guessing.
    names: { Balcony: 'n_balcony' },
  },
  n_no_names: {
    note: 'n_no_names',
    title: 'Older door note',
    text: '- Mentions [[Balcony]] without a names map.\n',
    cut: false,
  },
  n_hostile: {
    note: 'n_hostile',
    title: 'Hostile',
    text: '<img src=x onerror="window.__bad=1"><script>window.__bad=1</script>\n\n![away](https://elsewhere.invalid/p.png?q=secret)\n\n![inline](data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+X2ZkAAAAASUVORK5CYII=)\n\n[click](javascript:window.__bad=1)\n\n~~Old line~~',
    cut: true,
    names: {},
  },
  n_old: {
    note: 'n_old',
    title: 'Old watering plan',
    text: '- ~~Water the [[Lemon tree]] every day.~~\n  replaced:: [[Watering routine]]\n',
    cut: false,
    names: { 'Lemon tree': 'n_lemon', 'Watering routine': 'n_water' },
  },
};

function makeDeps(handler) {
  return {
    fetch: async (url, init) => handler(url.replace('/api/novie-tab', ''), init),
    touch: async () => ({}),
    make: async () => ({}),
    uuid: () => 'u-1',
    tab: () => 'tab-1',
    now: () => Date.now(),
    later: () => () => {},
    visible: () => true,
    opening: { take: () => false, still: () => false },
  };
}

async function mountNotes(d, { notes = SAMPLE_NOTES, texts = SAMPLE_TEXTS, leftOut = 0, reason = null, older = false, status = {}, history = [], hash = '#/agents/notes', phone = false } = {}) {
  const calls = [];
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
  const { NovieNotes } = await d.ssr('/src/v2/surfaces/NovieNotes.tsx');
  const mark = 'n_mark_1';
  let currentNotes = notes;
  let currentLeftOut = leftOut;
  let currentReason = reason;
  let currentOlder = older;

  d.w.location.hash = hash;
  d.w.matchMedia = (q) => ({ matches: (phone && q === '(max-width: 767px)') || q === '(prefers-reduced-motion: reduce)', addEventListener() {}, removeEventListener() {} });

  const tab = new NovieTab('u1', makeDeps((p) => {
    calls.push(p);
    if (p === '/status') {
      const base = { unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: [], approval: null, ...status };
      if (!currentOlder && !('laid' in base)) base.laid = null;
      return ok(base);
    }
    if (p.startsWith('/history')) return ok({ messages: history, older: null });
    if (p.startsWith('/notes')) {
      if (currentOlder) return refuse('bad_request', 400);
      if (currentReason) return ok({ mark: null, notes: [], left_out: 0, reason: currentReason });
      const m = new URL(`http://h${p}`).searchParams.get('mark');
      if (m && m === mark) return ok({ mark, same: true });
      return ok({ mark, notes: currentNotes, left_out: currentLeftOut, reason: null });
    }
    if (p.startsWith('/note?')) {
      if (currentOlder) return refuse('bad_request', 400);
      const id = new URL(`http://h${p}`).searchParams.get('note');
      if (texts[id]) return ok(texts[id]);
      return refuse('not_found', 409);
    }
    return refuse('not_found', 404);
  }), null, 'press');

  await d.mount(d.React.createElement(NovieNotes, { tab }));
  await d.settle(80);
  return {
    tab,
    calls,
    setState(next) {
      if ('notes' in next) currentNotes = next.notes;
      if ('leftOut' in next) currentLeftOut = next.leftOut;
      if ('reason' in next) currentReason = next.reason;
      if ('older' in next) currentOlder = next.older;
    },
  };
}

test('list groups by kind, unknown kind becomes other, 100 links shows "100 or more links", and left_out never says "all notes"', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
    await mountNotes(d, { leftOut: 4 });
    assert.ok(d.q('[data-note-group="thing"]'));
    assert.ok(d.q('[data-note-group="decision"]'));
    assert.ok(d.q('[data-note-group="none"]'));
    // Unknown kind `diary` falls into `none`.
    assert.ok(d.q('[data-note-group="none"] [data-note-row="n_unknown"]'));
    // 100 links says "100 or more links".
    assert.match(d.q('[data-note-row="n_many"]').textContent, /100 or more links/);
    // Replaced row is marked.
    assert.ok(d.q('[data-note-row="n_old"][data-replaced]'));
    // left_out > 0 says so and never "all notes".
    const countText = d.q('[data-notes-count]').textContent;
    assert.match(countText, /4 were left out/);
    assert.doesNotMatch(countText, /all notes/i);
  });
});

test('search filters names and lines only and explicitly says it does not search note text', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
    await mountNotes(d);
    assert.match(d.text(), /Searches names and lines, not the text inside notes\./);
    const input = d.q('[data-notes-search]');
    await d.setValue(input, 'blue pot');
    assert.ok(d.q('[data-note-row="n_lemon"]'));
    assert.equal(d.qa('[data-note-row]').length, 1);

    // Word that exists ONLY inside Lemon tree's body text must NOT match.
    await d.setValue(input, 'bodyonlysecretword');
    assert.equal(d.qa('[data-note-row]').length, 0);
    assert.ok(d.q('[data-novie-notes-state="no-matches"]'));
  });
});

test('no_notebook and unreadable show plain message and no empty list', async () => {
  for (const [reason, pattern] of [['no_notebook', /No shared notebook/], ['unreadable', /can’t be read/]]) {
    await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
      await mountNotes(d, { reason });
      assert.ok(d.q(`[data-novie-notes-state="${reason}"]`));
      assert.match(d.text(), pattern);
      assert.equal(d.q('.nn-rows'), null);
      assert.equal(d.q('[data-novie-notes-state="empty"]'), null);
    });
  }
});

test('one note links only via names map, formats known indented props under bullets, leaves unknown keys and bad dates verbatim', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes/n_lemon' }, async (d) => {
    await mountNotes(d, { hash: '#/agents/notes/n_lemon' });
    await d.waitFor(() => d.q('[data-note-text]'), { what: 'note body' });
    const body = d.q('[data-note-text]');
    // Crossed-out text stays crossed out.
    const del = body.querySelector('del');
    assert.ok(del);
    assert.match(del.textContent, /Stands in the red pot\./);
    // Only `Balcony` (present in `names`) renders as a real <a> link; `Watering routine` is NOT guessed from title.
    const ledgeLink = [...body.querySelectorAll('a.diary-markdown-link')].find((b) => b.textContent === 'the ledge');
    assert.ok(ledgeLink, '[[Balcony|the ledge]] in names is a real <a> link');
    assert.equal(ledgeLink.getAttribute('href'), '#/agents/notes/n_balcony');
    const propAboutLink = body.querySelector('[data-note-prop="about"] a.diary-markdown-link');
    assert.ok(propAboutLink && propAboutLink.textContent === 'Balcony');
    assert.equal(propAboutLink.getAttribute('href'), '#/agents/notes/n_balcony');
    const waterLink = [...body.querySelectorAll('a.diary-markdown-link, button.diary-markdown-link')].find((b) => b.textContent === 'Watering routine');
    assert.equal(waterLink, undefined, 'must not guess link by title when omitted from names');
    assert.equal(body.querySelector('button.diary-markdown-link'), null, 'prose wiki-links use <a>, not <button>');
    // Unmapped wikilinks stay plain text without lying tooltip.
    assert.ok(!body.querySelector('[title*="No file"]'));
    const plain = [...body.querySelectorAll('.md-wikilink-plain')].map((el) => el.textContent);
    assert.deepEqual(plain, ['Duplicate', 'Missing', 'Watering routine', 'Feb 30th, 2026']);
    // Indented metadata lines sit inside their <li>, without raw `noted::` / `because::` / `replaced::`.
    assert.ok(body.querySelector('li [data-note-prop="noted"]'));
    assert.match(body.querySelector('[data-note-prop="noted"]').textContent, /^Noted 20 December 2026$/);
    assert.match(body.querySelector('[data-note-prop="because"]').textContent, /^Because: Tap water leaves salt marks\.$/);
    assert.match(body.querySelector('[data-note-prop="replaced"]').textContent, /^Replaced: 3 December 2026$/);
    assert.match(body.querySelector('[data-note-prop="source"]').textContent, /^Source: Feb 30th, 2026$/);
    assert.doesNotMatch(body.textContent, /\b(?:noted|because|about|source|replaced)::/i);
    // Unknown key stays verbatim.
    assert.match(body.querySelector('[data-note-prop-raw="custom"]').textContent, /^custom:: kept verbatim$/);
    // Outgoing & incoming link chips.
    assert.ok(d.q('[data-note-link-out="n_balcony"]'));
    assert.ok(d.q('[data-note-link-in="n_old"]'));
  });
  // Older door without `names` renders links as plain text.
  await withDom(server, { role: 'admin', hash: '#/agents/notes/n_no_names' }, async (d) => {
    await mountNotes(d, {
      notes: [...SAMPLE_NOTES, { id: 'n_no_names', title: 'Older door note', kind: 'thing', line: null, changed: '2026-12-20T00:00:00Z', links: [], replaced_by: null }],
      hash: '#/agents/notes/n_no_names',
    });
    await d.waitFor(() => d.q('[data-note-text]'), { what: 'older door note body' });
    const body = d.q('[data-note-text]');
    assert.equal(body.querySelector('a.diary-markdown-link, button.diary-markdown-link'), null);
    assert.ok(body.querySelector('.md-wikilink-plain'));
  });
});

test('novie-notes.css uses no amber (--warning) for note kinds or chips', () => {
  const css = fs.readFileSync(path.join(__dirname, '..', '..', 'src', 'v2', 'surfaces', 'novie-notes.css'), 'utf8');
  assert.doesNotMatch(css, /--warning/);
});

test('replaced_by names replacing note as button or falls back plainly when absent', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes/n_old' }, async (d) => {
    await mountNotes(d, { hash: '#/agents/notes/n_old' });
    await d.waitFor(() => d.q('[data-note-replaced-by="n_water"]'), { what: 'replaced banner' });
    assert.match(d.q('[data-note-replaced-by="n_water"]').textContent, /Replaced by Watering routine/);
    assert.ok(d.q('[data-note-replaced-by="n_water"] button'));
    // Wikilink inside crossed-out text still renders inside <del> as a real <a> link.
    const delLink = d.q('[data-note-text] del a.diary-markdown-link');
    assert.ok(delLink);
    assert.match(delLink.getAttribute('href') || '', /^#\/agents\/notes\//);
  });
  await withDom(server, { role: 'admin', hash: '#/agents/notes/n_unknown' }, async (d) => {
    await mountNotes(d, { hash: '#/agents/notes/n_unknown' });
    await d.waitFor(() => d.q('[data-note-replaced-by="n_missing_replacer"]'), { what: 'fallback banner' });
    assert.match(d.q('[data-note-replaced-by="n_missing_replacer"]').textContent, /Replaced by another note/);
    assert.equal(d.q('[data-note-replaced-by="n_missing_replacer"] button'), null);
  });
});

test('hostile foreign note text renders no HTML, no script, no image, no javascript link, and shows cut notice', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes/n_hostile' }, async (d) => {
    const hostileList = [{ id: 'n_hostile', title: 'Hostile', kind: 'thing', line: 'Test', changed: '2026-12-20T00:00:00Z', links: [], replaced_by: null }];
    await mountNotes(d, { notes: hostileList, hash: '#/agents/notes/n_hostile' });
    await d.waitFor(() => d.q('[data-note-text]'), { what: 'hostile note body' });
    const body = d.q('[data-note-text]');
    assert.equal(body.querySelector('img'), null, 'no auto-loaded img (not even data URI)');
    assert.equal(body.querySelector('script'), null, 'no script tag');
    assert.equal(body.querySelector('[onerror]'), null, 'no onerror attribute');
    assert.equal(body.querySelector('a[href^="javascript:"]'), null, 'no javascript href');
    assert.equal(d.w.__bad, undefined, 'no script ran');
    // Remote image renders as a link chip (not an img).
    assert.ok(body.querySelector('a.md-image-chip[rel~="noopener"]'));
    // Crossed out text stays crossed out.
    assert.equal(body.querySelector('del').textContent, 'Old line');
    // Cut notice is shown.
    assert.ok(d.q('[data-note-cut]'));
  });
});

test('hostile names inside [[ ]] render as plain text with no href or <a>', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes/n_bad_wiki' }, async (d) => {
    const list = [{ id: 'n_bad_wiki', title: 'Bad wiki', kind: 'thing', line: null, changed: '2026-12-20T00:00:00Z', links: [], replaced_by: null }];
    const detailText = [
      '[[javascript:alert(1)]]',
      '[[https://evil.example/x]]',
      '[[__proto__]]',
      '[[constructor]]',
      '[[a" onclick="alert(1)]]',
      '[[../../etc/passwd]]',
    ].join(' ');
    await mountNotes(d, {
      notes: list,
      texts: { n_bad_wiki: { note: 'n_bad_wiki', title: 'Bad wiki', text: detailText, names: { Safe: 'n_safe' }, cut: false } },
      hash: '#/agents/notes/n_bad_wiki',
    });
    await d.waitFor(() => d.q('[data-note-text]'), { what: 'bad wiki note body' });
    const body = d.q('[data-note-text]');
    assert.equal(body.querySelectorAll('a').length, 0, 'no <a> for any hostile [[name]]');
    assert.equal(body.querySelectorAll('[href]').length, 0, 'no href for any hostile [[name]]');
    assert.equal(body.querySelectorAll('button.diary-markdown-link').length, 0, 'no button link either');
    const plain = [...body.querySelectorAll('.md-wikilink-plain')].map((el) => el.textContent);
    assert.deepEqual(plain, ['javascript:alert(1)', 'https://evil.example/x', '__proto__', 'constructor', 'a" onclick="alert(1)', '../../etc/passwd']);
  });
});

test('MarkdownPreview leaves strikethrough and wikilinks untouched by default (Chat unchanged)', async () => {
  await withDom(server, { role: 'admin', hash: '#/chat' }, async (d) => {
    const { MarkdownPreview } = await d.ssr('/src/shared/markdown-preview.tsx');
    await d.mount(d.React.createElement(MarkdownPreview, { text: '~~kept~~ and [[page]]', autolink: true }));
    assert.equal(d.q('del'), null);
    assert.equal(d.q('button'), null);
    assert.equal(d.text(), '~~kept~~ and [[page]]');
  });
});

test('mark is sent again on reopen, not_found refreshes without mark, and Back restores focus to row', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
    const { tab, calls } = await mountNotes(d);
    const firstAsk = calls.filter((c) => c.startsWith('/notes'));
    assert.equal(firstAsk[0], '/notes');
    // Re-asking sends the mark.
    await d.act(async () => { await tab.loadNotes(); });
    assert.ok(calls.some((c) => c === '/notes?mark=n_mark_1'), `expected mark re-ask in ${JSON.stringify(calls)}`);

    // Open a missing note -> shows not_found ("can't be read right now", not "gone") and re-fetches /notes without mark.
    const beforeNotes = calls.filter((c) => c === '/notes').length;
    await d.act(async () => { await tab.openNote('does_not_exist'); await tick(); });
    assert.equal(tab.snapshot().notes.openError, 'not_found');
    assert.ok(calls.filter((c) => c === '/notes').length > beforeNotes);
    const enNovie = fs.readFileSync(path.join(__dirname, '..', '..', 'src', 'v2', 'i18n', 'novie', 'en-GB.ts'), 'utf8');
    assert.match(enNovie, /"novie\.notes\.notFound":\s*"This note can’t be read right now/);

    // Open Lemon tree via row click, then go Back -> focus returns to row.
    await d.click(d.q('[data-note-row="n_lemon"]'));
    await d.settle(40);
    await d.act(async () => { d.w.location.hash = '#/agents/notes'; d.w.dispatchEvent(new d.w.HashChangeEvent('hashchange')); });
    await d.settle(60);
    await new Promise((r) => d.w.requestAnimationFrame(r));
    assert.equal(d.w.document.activeElement?.dataset?.noteRow, 'n_lemon');
  });
});

test('notes stay in memory only and are wiped on lock (with loaded notes), account switch, close, and in-flight replies', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes/n_lemon' }, async (d) => {
    const { NovieTab, novieTabOf } = await d.ssr('/src/v2/data/novie-tab.ts');
    const { NovieNotes } = await d.ssr('/src/v2/surfaces/NovieNotes.tsx');
    let locked = false;
    let releaseNote;
    const inflightNote = new Promise((r) => { releaseNote = r; });
    const tab = new NovieTab('u1', makeDeps(async (p) => {
      if (p === '/status') return locked ? ok({ unlocked: false }) : ok({ unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: [], approval: null, laid: null });
      if (p.startsWith('/history')) return ok({ messages: [], older: null });
      if (p.startsWith('/notes')) return ok({ mark: 'n_m1', notes: SAMPLE_NOTES, left_out: 0, reason: null });
      if (p.startsWith('/note?note=n_slow')) { await inflightNote; return ok(SAMPLE_TEXTS.n_lemon); }
      if (p.startsWith('/note?note=n_lemon')) return ok(SAMPLE_TEXTS.n_lemon);
      return refuse('not_found', 404);
    }), null, 'press');

    await d.mount(d.React.createElement(NovieNotes, { tab }));
    await d.waitFor(() => d.q('[data-note-text]'), { what: 'note body' });
    assert.ok(tab.snapshot().notes.notes.length > 0);
    assert.ok(tab.snapshot().notes.openNote !== null);
    const dump = () => [d.w.localStorage, d.w.sessionStorage]
      .flatMap((s) => Array.from({ length: s.length }, (_, i) => `${s.key(i)}=${s.getItem(s.key(i))}`)).join('\n');
    assert.doesNotMatch(dump(), /Lemon tree|blue pot|bodyonlysecretword|n_lemon/);

    // Start an in-flight `/note` request, then lock -> notes wiped immediately AND late answer dropped.
    let pending;
    await d.act(async () => { pending = tab.openNote('n_slow'); });
    locked = true;
    await d.act(async () => { await tab.look(); });
    assert.equal(tab.snapshot().at, 'locked');
    assert.equal(tab.snapshot().notes.notes.length, 0);
    assert.equal(tab.snapshot().notes.openNote, null);
    assert.equal(tab.snapshot().notes.mark, null);
    await d.act(async () => { releaseNote(); await pending; await tick(20); });
    assert.equal(tab.snapshot().notes.openNote, null);
    assert.equal(tab.snapshot().notes.notes.length, 0);

    // Account switch via novieTabOf with notes + open note + in-flight `/note` REALLY loaded on acct-a.
    const prevGlobalFetch = globalThis.fetch;
    const prevWinFetch = d.w.fetch;
    let releaseSwitch;
    const switchGate = new Promise((r) => { releaseSwitch = r; });
    let acctNotePhase = 'fast';
    const mockFetch = async (url) => {
      const p = String(url).replace(/^https?:\/\/[^/]+/, '').replace('/api/novie-tab', '');
      if (p === '/status') return ok({ unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: [], approval: null, laid: null });
      if (p.startsWith('/history')) return ok({ messages: [], older: null });
      if (p.startsWith('/notes')) return ok({ mark: 'n_sw1', notes: SAMPLE_NOTES, left_out: 0, reason: null });
      if (p.startsWith('/note?')) {
        if (acctNotePhase === 'slow') await switchGate;
        return ok(SAMPLE_TEXTS.n_lemon);
      }
      return refuse('not_found', 404);
    };
    globalThis.fetch = mockFetch;
    d.w.fetch = mockFetch;
    let a, b;
    try {
      a = novieTabOf('acct-a');
      await d.act(async () => { await a.open(); await a.loadNotes(); await a.openNote('n_lemon'); });
      assert.ok(a.snapshot().notes.notes.length > 0, 'acct-a really loaded notes');
      assert.ok(a.snapshot().notes.openNote !== null, 'acct-a really loaded open note');
      acctNotePhase = 'slow';
      let inflightA;
      await d.act(async () => { inflightA = a.openNote('n_lemon'); });
      b = novieTabOf('acct-b');
      assert.notEqual(a, b);
      assert.equal(a.snapshot().notes.notes.length, 0, 'switching accounts clears acct-a notes');
      assert.equal(a.snapshot().notes.openNote, null, 'switching accounts clears acct-a open note');
      assert.equal(b.snapshot().notes.notes.length, 0, 'acct-b starts empty');
      releaseSwitch();
      await d.act(async () => { await inflightA; await tick(20); });
      assert.equal(a.snapshot().notes.openNote, null, 'late in-flight reply after switch is dropped');
      assert.equal(b.snapshot().notes.openNote, null, 'acct-b stays untouched');
    } finally {
      releaseSwitch?.();
      globalThis.fetch = prevGlobalFetch;
      d.w.fetch = prevWinFetch;
      a?.close();
      b?.close();
    }

    // Close wipes notes cleanly.
    tab.close();
    assert.equal(tab.snapshot().notes.notes.length, 0);
    assert.equal(tab.snapshot().notes.mark, null);
  });
});

test('transient failure on first /notes probe retries on the next refresh instead of hiding Her notes', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents' }, async (d) => {
    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    const { useHer } = await d.ssr('/src/v2/data/novie-mood.ts');
    let nowMs = 1_000_000;
    let notesCalls = 0;
    let her;
    const tab = new NovieTab('u1', {
      ...makeDeps((p) => {
        if (p === '/status') return ok({ unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: [], approval: null, laid: null });
        if (p.startsWith('/history')) return ok({ messages: [], older: null });
        if (p.startsWith('/notes')) {
          notesCalls += 1;
          if (notesCalls === 1) return refuse('door_failed', 503);
          return ok({ mark: 'n_m1', notes: SAMPLE_NOTES, left_out: 0, reason: null });
        }
        return refuse('not_found', 404);
      }),
      now: () => nowMs,
    }, null, 'press');
    await d.mount(d.React.createElement(() => { her = useHer(); return null; }));
    await d.act(async () => { await tab.open(); await tick(30); });
    assert.equal(notesCalls, 1);
    assert.equal(her.notes, false);
    assert.equal(tab.snapshot().notes.available, null);

    // Advance past backoff and refresh -> probes again and succeeds.
    nowMs += 5_000;
    await d.act(async () => { await tab.look(); await tick(30); });
    assert.equal(notesCalls, 2);
    assert.equal(tab.snapshot().notes.available, true);
    assert.equal(her.notes, true);
    tab.close();
  });
});

test('search count shows hits of total, and 0 notes with left_out > 0 never says No shared notes yet', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
    await mountNotes(d, { leftOut: 2 });
    const input = d.q('[data-notes-search]');
    await d.setValue(input, 'blue pot');
    await d.settle(30);
    assert.match(d.q('[data-notes-count]').textContent, /^1 of 8; 2 were left out\.$/);
    await d.setValue(input, 'no-such-note-xyz');
    await d.settle(30);
    assert.match(d.q('[data-notes-count]').textContent, /^0 of 8; 2 were left out\.$/);
  });
  await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
    await mountNotes(d, { notes: [], leftOut: 3 });
    assert.match(d.q('[data-notes-count]').textContent, /Showing 0; 3 were left out\./);
    assert.equal(d.q('[data-novie-notes-state="empty"]'), null);
    assert.doesNotMatch(d.text(), /No shared notes yet\./);
  });
});

test('unmounting NovieNotes drops an in-flight /note answer, and recovering from unreadable reloads the open note', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes/n_lemon' }, async (d) => {
    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    const { NovieNotes } = await d.ssr('/src/v2/surfaces/NovieNotes.tsx');
    let release;
    const gate = new Promise((r) => { release = r; });
    const tab = new NovieTab('u1', makeDeps(async (p) => {
      if (p === '/status') return ok({ unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: [], approval: null, laid: null });
      if (p.startsWith('/history')) return ok({ messages: [], older: null });
      if (p.startsWith('/notes')) return ok({ mark: 'n_m1', notes: SAMPLE_NOTES, left_out: 0, reason: null });
      if (p.startsWith('/note?')) { await gate; return ok(SAMPLE_TEXTS.n_lemon); }
      return refuse('not_found', 404);
    }), null, 'press');
    await d.mount(d.React.createElement(NovieNotes, { tab }));
    await d.settle(40);
    // Unmount NovieNotes while `/note` is still in flight (render a sibling placeholder).
    try {
      await d.mount(d.React.createElement('div', { 'data-gone': '' }));
    } finally {
      release();
    }
    await d.act(async () => { await tick(30); });
    assert.equal(tab.snapshot().notes.openNote, null);
    tab.close();
  });

  await withDom(server, { role: 'admin', hash: '#/agents/notes/n_lemon' }, async (d) => {
    const { setState } = await mountNotes(d, { hash: '#/agents/notes/n_lemon', reason: 'unreadable' });
    assert.ok(d.q('[data-novie-notes-state="unreadable"]'));
    setState({ reason: null });
    await d.click(d.q('[data-novie-notes-state="unreadable"] button'));
    await d.waitFor(() => d.q('[data-note-text]'), { what: 'note body reloaded after unreadable recovery' });
    assert.match(d.q('[data-note-text]').textContent, /blue pot/);
  });
});

test('laid hangs on a message only on exact history at; asks history once more without looping and never uses a fuzzy window', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents' }, async (d) => {
    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    const t1 = '2026-12-31T09:12:07Z';
    let historyCalls = 0;
    let doorHasLaidInHistory = false;
    const tab = new NovieTab('u1', makeDeps((p) => {
      if (p === '/status') return ok({ unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: [], approval: null, laid: { ids: ['n_lemon'], at: t1 } });
      if (p.startsWith('/history')) {
        historyCalls += 1;
        return ok({
          messages: doorHasLaidInHistory
            ? [{ message: 'm1', at: t1, who: 'him', text: 'First', cut: false, pictures: 0, laid: ['n_lemon'] }]
            : [{ message: 'm1', at: '2026-12-31T09:12:07.400Z', who: 'him', text: 'First', cut: false, pictures: 0 },
              { message: 'm2', at: '2026-12-31T09:12:07.800Z', who: 'him', text: 'Second 0.4s later', cut: false, pictures: 0 }],
          older: null,
        });
      }
      if (p.startsWith('/notes')) return ok({ mark: 'n_m1', notes: SAMPLE_NOTES, left_out: 0, reason: null });
      return refuse('not_found', 404);
    }), null, 'press');
    await d.act(async () => { await tab.open(); await tick(30); });
    // Neither message matches exact `t1`, so NOTHING gets fuzzy `laid`!
    const himBefore = tab.snapshot().lines.filter((l) => l.kind === 'said' && l.who === 'him');
    assert.equal(himBefore[0].laid, undefined, 'must not fuzzy-match 0.4s earlier message');
    assert.equal(himBefore[1].laid, undefined, 'must not fuzzy-match 0.8s later message');
    const callsAfterFirst = historyCalls;

    // A second refresh does NOT loop `/history` for the same `t1`.
    await d.act(async () => { await tab.look(); await tick(30); });
    assert.equal(historyCalls, callsAfterFirst, 'must ask history only once per status.laid.at, never loop');

    // When a whole refresh brings the exact `t1` message from history, `laid` attaches cleanly.
    doorHasLaidInHistory = true;
    await d.act(async () => { await tab.open(); await tick(30); });
    const himAfter = tab.snapshot().lines.filter((l) => l.kind === 'said' && l.who === 'him');
    assert.equal(himAfter.length, 1);
    assert.deepEqual(himAfter[0].laid, ['n_lemon']);
    tab.close();
  });
});

test('2,000 notes list is virtualized with valid ARIA groups, accurate screen-reader count and keyboard navigation', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
    const many = Array.from({ length: 2000 }, (_, i) => ({
      id: `n_${String(i).padStart(4, '0')}`,
      title: `Note ${String(i).padStart(4, '0')}`,
      kind: i < 50 ? 'decision' : 'thing',
      line: `Summary line for note ${i}.`,
      changed: '2026-12-20T17:03:00Z',
      links: [],
      replaced_by: null,
    }));
    await mountNotes(d, { notes: many });
    const vlist = d.q('[data-virtual-notes-list]');
    assert.ok(vlist);
    // Valid ARIA: outer wrapper is NOT role="list"; every role="list" sits inside role="group" with ONLY role="listitem" children.
    assert.equal(vlist.getAttribute('role'), null);
    const groups = [...vlist.querySelectorAll('[role="group"]')];
    assert.ok(groups.length > 0);
    for (const listEl of vlist.querySelectorAll('[role="list"]')) {
      assert.ok(listEl.closest('[role="group"]'), 'list sits inside role=group');
      for (const child of listEl.children) {
        assert.equal(child.getAttribute('role'), 'listitem', 'role=list owns only listitem children');
      }
    }
    // Per-group aria-setsize / aria-posinset match the group (50 decisions, not global 2000).
    const firstItem = vlist.querySelector('[role="listitem"]');
    assert.equal(firstItem?.getAttribute('aria-setsize'), '50');
    assert.equal(firstItem?.getAttribute('aria-posinset'), '1');
    // Every row announces its kind via sr-only label even if its header scrolls out of view.
    assert.ok(d.q('[data-note-row] .sr-only'));
    const mounted = d.qa('[data-note-row]').length;
    assert.ok(mounted > 0 && mounted < 60, `expected bounded virtual rows, got ${mounted}`);
    assert.match(d.q('[data-notes-count]').textContent, /2,?000 notes/);
    // Keyboard End jumps straight to the last note.
    await d.act(async () => {
      vlist.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'End', bubbles: true }));
      await tick(40);
    });
    await new Promise((r) => d.w.requestAnimationFrame(r));
    assert.ok(d.q('[data-note-row="n_1999"]'));
    // Search updates count accurately (Note 1230..1239 + line "note 123.").
    const input = d.q('[data-notes-search]');
    await d.setValue(input, 'Note 123');
    await d.settle(40);
    assert.match(d.q('[data-notes-count]').textContent, /^11 of 2000$/);
  });
});

test('laid on his message says "Laid beside your message", never "remembered"/"read"/"used", and opens the note', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents' }, async (d) => {
    const { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx');
    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    const at = '2026-12-31T09:12:07Z';
    const tab = new NovieTab('u1', makeDeps((p) => {
      if (p === '/status') return ok({ unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: [], approval: null, laid: { ids: ['n_lemon', 'n_balcony'], at } });
      if (p.startsWith('/history')) return ok({ messages: [{ message: 'm1', at, who: 'him', text: 'How is the lemon tree?', cut: false, pictures: 0, laid: ['n_lemon', 'n_balcony'] }], older: null });
      if (p.startsWith('/notes')) return ok({ mark: 'n_m1', notes: SAMPLE_NOTES, left_out: 0, reason: null });
      return refuse('not_found', 404);
    }), null, 'press');
    await d.mount(d.React.createElement(NovieChat, { tab }));
    await d.waitFor(() => d.q('[data-novie-laid]'), { what: 'laid line' });
    const text = d.q('[data-novie-laid]').textContent;
    assert.match(text, /Laid beside your message:/);
    assert.match(text, /Lemon tree/);
    assert.match(text, /Balcony/);
    assert.doesNotMatch(text, /remembered|read|used/i);
    await d.click(d.q('[data-novie-laid] button'));
    assert.equal(d.w.location.hash, '#/agents/notes/n_lemon');
    tab.close();
  });
});

test('laid appears after a live send once history returns exact at', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents' }, async (d) => {
    const { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx');
    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    const timers = [];
    let laid = null;
    let sent = false;
    const nowMs = Date.parse('2026-12-31T09:12:07.456Z');
    const doorAt = '2026-12-31T09:12:07Z';
    const tab = new NovieTab('u1', {
      fetch: async (url) => {
        const p = url.replace('/api/novie-tab', '');
        if (p === '/status') return ok({ unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: [], approval: null, laid });
        if (p.startsWith('/history')) {
          return ok({
            messages: sent ? [
              { message: 'm1', at: doorAt, who: 'him', text: 'How is the lemon tree?', cut: false, pictures: 0, laid: ['n_lemon', 'n_balcony'] },
              { message: 'm2', at: '2026-12-31T09:12:08Z', who: 'novie', text: 'Bertha, of course.', cut: false, pictures: 0 },
            ] : [],
            older: null,
          });
        }
        if (p.startsWith('/notes')) return ok({ mark: 'n_m1', notes: SAMPLE_NOTES, left_out: 0, reason: null });
        if (p === '/send') {
          sent = true;
          laid = { ids: ['n_lemon', 'n_balcony'], at: doorAt };
          const stream = new ReadableStream({
            start(c) {
              const enc = new TextEncoder();
              c.enqueue(enc.encode(`data: ${JSON.stringify({ event: 'accepted', run: 'r1' })}\n\n`));
              c.enqueue(enc.encode(`data: ${JSON.stringify({ event: 'reply', run: 'r1', result: 'completed', code: null, text: 'Bertha, of course.', cut: false, pictures: 0, steps: 0, seconds: 1 })}\n\n`));
              c.enqueue(enc.encode(`data: ${JSON.stringify({ event: 'end' })}\n\n`));
              c.close();
            },
          });
          return new Response(stream, { status: 200, headers: { 'content-type': 'text/event-stream' } });
        }
        return refuse('not_found', 404);
      },
      touch: async () => ({}),
      make: async () => ({}),
      uuid: () => 'u-live-1',
      tab: () => 'tab-1',
      now: () => nowMs,
      later: (fn, ms) => { const item = { fn, ms, off: false }; timers.push(item); return () => { item.off = true; }; },
      visible: () => true,
      opening: { take: () => false, still: () => false },
    }, null, 'press');
    await d.mount(d.React.createElement(NovieChat, { tab }));
    await d.waitFor(() => d.q('[data-novie-box]'), { what: 'composer' });
    await d.act(async () => { tab.type('How is the lemon tree?'); await tab.send(); await tick(30); });
    const nextLook = timers.find((x) => !x.off && x.ms <= 2000);
    assert.ok(nextLook, 'expected refresh scheduled after reply for laid');
    await d.act(async () => { await nextLook.fn(); await tick(30); });
    await d.waitFor(() => d.q('[data-novie-laid]'), { what: 'laid line after send' });
    assert.match(d.q('[data-novie-laid]').textContent, /Lemon tree/);
    assert.match(d.q('[data-novie-laid]').textContent, /Balcony/);
    tab.close();
  });
});

test('older door hides Her notes in the side list and does not probe /notes', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents' }, async (d) => {
    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    const { useHer } = await d.ssr('/src/v2/data/novie-mood.ts');
    const calls = [];
    let her;
    const tab = new NovieTab('u1', makeDeps((p) => {
      calls.push(p);
      if (p === '/status') return ok({ unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: [], approval: null });
      if (p.startsWith('/history')) return ok({ messages: [], older: null });
      return refuse('bad_request', 400);
    }), null, 'press');
    await d.mount(d.React.createElement(() => { her = useHer(); return null; }));
    await d.act(async () => { await tab.open(); await tick(40); });
    assert.equal(her.notes, false);
    assert.ok(!calls.some((c) => c.startsWith('/notes')), 'older door without laid must not be probed');
    tab.close();
  });
  await withDom(server, { role: 'admin', hash: '#/agents/notes' }, async (d) => {
    await mountNotes(d, { older: true });
    assert.ok(d.q('[data-novie-notes-state="unsupported"]'));
  });
});

test('all nine languages have every new notes/laid/rail key and laid avoids forbidden words', () => {
  const root = path.join(__dirname, '..', '..', 'src', 'v2', 'i18n');
  const locales = ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE'];
  const keys = (file) => new Set([...fs.readFileSync(file, 'utf8').matchAll(/"((?:novie\.notes\.|novie\.laid|rail\.hers\.notes)[^"]*)":/g)].map((m) => m[1]));
  const baseNovie = keys(path.join(root, 'novie', 'en-GB.ts'));
  assert.ok(baseNovie.size >= 50, `expected >=50 keys, got ${baseNovie.size}`);
  for (const loc of locales) {
    const have = keys(path.join(root, 'novie', `${loc}.ts`));
    const missing = [...baseNovie].filter((k) => !have.has(k));
    assert.deepEqual(missing, [], `${loc} missing novie keys`);
    const shell = fs.readFileSync(path.join(root, 'shell', `${loc}.ts`), 'utf8');
    assert.match(shell, /"rail\.hers\.notes":\s*"[^"]+"/, `${loc} missing rail.hers.notes`);
  }
  const enLaid = /"novie\.laid":\s*"([^"]+)"/.exec(fs.readFileSync(path.join(root, 'novie', 'en-GB.ts'), 'utf8'))[1];
  assert.doesNotMatch(enLaid, /remembered|read|used/i);
});
