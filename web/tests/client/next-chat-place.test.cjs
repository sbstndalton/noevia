'use strict';
// Contract checks for /next Chat with a model (next/chat-place):
// Living Saturn & real active tool scene mapping (never leaking Diary), ContextMeter 70% threshold,
// and clean CSS rules under html[data-front="next"].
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

test('chatToolScene maps real active tool calls to dot scenes, returns null on pending approval, and never leaks Diary', async () => {
  const { chatToolScene } = await server.ssrLoadModule('/src/v2/next/rooms/ChatSky.tsx');
  assert.equal(chatToolScene(undefined, false, false), null);
  assert.equal(chatToolScene(undefined, true, false), 'write');
  assert.equal(chatToolScene(undefined, true, true), 'weigh');
  assert.equal(chatToolScene([{ name: 'web_search', status: 'running' }], true, false), 'look');
  assert.equal(chatToolScene([{ name: 'file_read', status: 'running' }], true, false), 'read');
  assert.equal(chatToolScene([{ name: 'bash_exec', status: 'running' }], true, false), 'code');
  assert.equal(chatToolScene([{ name: 'plan_steps', status: 'running' }], true, false), 'weigh');
  assert.equal(chatToolScene([{ name: 'web_search', status: 'done' }], true, false), 'write');
  // Guard #1: any pending approval forces null (still sky, never write).
  assert.equal(chatToolScene([{ name: 'write_file', status: 'pending', approvalId: 'ap-1' }], true, false), null);
  assert.equal(chatToolScene([{ name: 'web_search', status: 'running' }, { name: 'write_file', status: 'pending' }], true, true), null);
  // Never leak Diary activity via the dot scene.
  assert.equal(chatToolScene([{ name: 'diary_read', status: 'running' }], true, false), 'write');
  assert.equal(chatToolScene([{ name: 'diary_search', status: 'running' }], true, false), 'write');
});

test('NovieDots shouldPulseLine pulses only for a new last line while already open and without a card', async () => {
  const { shouldPulseLine } = await server.ssrLoadModule('/src/v2/surfaces/NovieDots.tsx');
  // First snapshot never pulses.
  assert.equal(shouldPulseLine(null, { at: 'open', len: 5, lastKey: 'said:5', card: false }), false);
  // Unlocking (locked -> open) never pulses.
  assert.equal(shouldPulseLine({ at: 'locked', len: 0, lastKey: null, card: false }, { at: 'open', len: 5, lastKey: 'said:5', card: false }), false);
  // Loading older lines (len grows, lastKey unchanged) never pulses.
  assert.equal(shouldPulseLine({ at: 'open', len: 5, lastKey: 'said:5', card: false }, { at: 'open', len: 10, lastKey: 'said:5', card: false }), false);
  // While an approval/question card is open, never pulses.
  assert.equal(shouldPulseLine({ at: 'open', len: 5, lastKey: 'said:5', card: false }, { at: 'open', len: 6, lastKey: 'said:6', card: true }), false);
  assert.equal(shouldPulseLine({ at: 'open', len: 5, lastKey: 'said:5', card: true }, { at: 'open', len: 6, lastKey: 'said:6', card: true }), false);
  // A genuine new last line while open and no card pulses.
  assert.equal(shouldPulseLine({ at: 'open', len: 5, lastKey: 'said:5', card: false }, { at: 'open', len: 6, lastKey: 'said:6', card: false }), true);
});

test('shown.ts gates immediate stepArrived behind isNext()', () => {
  const src = read('src/v2/lib/dots/shown.ts');
  assert.match(src, /const stepArrived = isNext\(\) && QUIET_PICS\.has\(picture\)/);
});

test('ContextMeter hides below 70% in /next chat when not compactable, shows from 70% on, and leaves classic unchanged', async () => {
  const makeState = (percent, compactable = false) => ({
    show: true,
    compactable,
    busy: false,
    status: '',
    failed: false,
    compact: async () => false,
    view: {
      level: percent >= 90 ? 'full' : percent >= 75 ? 'warn' : 'ok',
      percent,
      used: percent * 100,
      meter: { limit: 10000, reserve: 1000, safety: 500, threshold: 7500, parts: [], compactedAt: null, covered: 0 },
    },
  });
  await withDom(server, { role: 'admin', hash: '#/chat/c1' }, async (d) => {
    const { ContextMeter } = await d.ssr('/src/v2/components/ContextMeter.tsx');
    await d.mount(d.React.createElement(ContextMeter, { state: makeState(38), nextChat: true }));
    assert.equal(d.q('[data-context-meter]'), null, 'hidden at 38% in /next');

    await d.mount(d.React.createElement(ContextMeter, { state: makeState(39, true), nextChat: true }));
    assert.equal(d.q('[data-context-meter]'), null, 'hidden at 39% even when compactable in /next');

    await d.mount(d.React.createElement(ContextMeter, { state: makeState(70), nextChat: true }));
    assert.ok(d.q('[data-context-meter][data-next-memory]'), 'shown at 70% in /next');

    await d.mount(d.React.createElement(ContextMeter, { state: makeState(38), nextChat: false }));
    assert.ok(d.q('[data-context-meter]'), 'classic keeps 38% visible');
  });
});

test('ContextMemoryMenuSection exposes Chat memory breakdown and Compact below 70% and when unmeasured', async () => {
  const makeState = (view, compactable = false) => ({
    show: true,
    compactable,
    busy: false,
    status: '',
    failed: false,
    compact: async () => false,
    view,
  });
  const lowView = {
    level: 'ok',
    percent: 38,
    used: 3800,
    meter: { limit: 10000, reserve: 1000, safety: 500, threshold: 7500, parts: [{ name: 'Conversation', tokens: 2300 }], compactedAt: null, covered: 0 },
  };
  await withDom(server, { role: 'admin', hash: '#/chat/c1' }, async (d) => {
    const { ContextMemoryMenuSection } = await d.ssr('/src/v2/components/ContextMeter.tsx');
    await d.mount(d.React.createElement(ContextMemoryMenuSection, { state: makeState(lowView, true) }));
    const rootEl = d.q('[data-context-memory-menu="ok"]');
    assert.ok(rootEl, 'menu section shown at 38%');
    assert.equal(d.q('[data-context-memory-details]'), null, 'details collapsed initially');
    await d.click(rootEl.querySelector('button[aria-expanded]'));
    assert.ok(d.q('[data-context-memory-details]'), 'details expanded after click');
    assert.ok(rootEl.querySelector('button:not([aria-expanded])'), 'Compact button shown when compactable');

    await d.mount(d.React.createElement(ContextMemoryMenuSection, { state: makeState(null, false) }));
    assert.ok(d.q('[data-context-memory-menu="ok"]'), 'menu section shown when unmeasured');
  });
});

test('ModelMenu keeps model name beside statusText on desktop headerLine', async () => {
  await withDom(server, { role: 'admin', hash: '#/chat/c1' }, async (d) => {
    const { ModelMenu } = await d.ssr('/src/v2/components/ModelMenu.tsx');
    await d.mount(d.React.createElement(ModelMenu, {
      label: 'Writing — Auto',
      name: 'Auto',
      level: 'High',
      statusText: 'Writing',
      title: 'Model',
      hint: 'Pick a model',
      headerLine: true,
      children: () => null,
    }));
    const btn = d.q('.nx-chat-model-btn');
    assert.ok(btn, 'header model button rendered');
    assert.match(btn.textContent, /Writing · Auto/, `expected "Writing · Auto", got ${btn.textContent}`);
  });
});

test('round1-chat CSS invariants: 1.45 reply paragraph line-height, heavy + matching Novie, and visible Novie attached file info', () => {
  const modelCss = read('src/v2/next/rooms/model-chat.css').replace(/\/\*[\s\S]*?\*\//g, '');
  assert.match(modelCss, /\.msg-a \.markdown-preview p\s*\{[^}]*line-height:\s*1\.45/);
  assert.match(modelCss, /\.nxr-plus\s*\{[^}]*font-size:\s*1\.5rem;[^}]*font-weight:\s*400;[^}]*line-height:\s*1/);
  const novieCss = read('src/v2/next/chat/chat.css').replace(/\/\*[\s\S]*?\*\//g, '');
  assert.doesNotMatch(novieCss, /\[data-novie-file="there"\]\s*:is\(small,\s*svg\.size-5\)\s*\{\s*display:\s*none/);
  const chatSrc = read('src/v2/surfaces/Chat.tsx');
  assert.match(chatSrc, /compose=\{empty \? undefined : \(\) => go\('chat'\)\}/);
});

test('model-chat.css stays scoped to /next and enforces guard and look invariants', () => {
  const css = read('src/v2/next/rooms/model-chat.css');
  const noComments = css.replace(/\/\*[\s\S]*?\*\//g, '');
  assert.doesNotMatch(noComments, /#[0-9a-fA-F]{3,8}\b|\brgba?\(|\bhsla?\(|\boklch\(|!important|backdrop-filter|z-index|position:\s*fixed|transition:\s*all|100vh/);
  assert.match(noComments, /html\[data-front="next"\]/);
  // Guard #3: strip glow from approval cards.
  assert.match(noComments, /\[data-next-chat\] \[data-approval\]\s*\{[^}]*text-shadow:\s*none/);
  // Guard #4: .nxr-end may shrink and wrap, never pushing Stop out of box.
  assert.match(noComments, /\.nxr-end\s*\{[^}]*flex:\s*0 1 auto;[^}]*min-width:\s*0;[^}]*max-width:\s*100%/);
  // Look #1: solid burgundy approval panel using --nx-pane over linear-gradient(--bg, --bg).
  assert.match(noComments, /\[data-next-chat\] \.nv-approval\s*\{[^}]*linear-gradient\(var\(--bg\), var\(--bg\)\)/);
  // Look #6: Send disabled stays opacity: 1 (only glow gone).
  assert.match(noComments, /\.send\[disabled\]\s*\{[^}]*opacity:\s*1/);
  // tokens.css Guard #2: solid foot while approval is open in Chat.
  const tokens = read('src/v2/tokens.css');
  assert.match(tokens, /\[data-next-chat\]:has\(\[data-approval="open"\]\) \.run-foot\s*\{[^}]*background:\s*var\(--bg\)\s*!important/);
});

test('planet mode keeps two waiting yellow lights apart when words push both to the margin', async () => {
  const { arrange, EDGE } = await server.ssrLoadModule('/src/v2/lib/dots/lights.ts');
  const makeLight = (id, place) => ({
    id, place, state: 'needs', crew: [place + 1], merged: true, loud: false, aside: false, behind: false, slot: -1, spot: [0, 0], hidden: false,
  });
  const list = [makeLight('t1', 0), makeLight('t2', 1)];
  const fakeWords = { beside: () => 6 }; // simulates narrow 320-de column pushing both to left edge x=6
  arrange(list, { stage: { x: 0, y: 54, w: 320, h: 200 }, W: 320, H: 700, R: 80, cx: 160, cy: 154, cover: 300, sky: 0, words: fakeWords, planet: true });
  const dist = Math.hypot(list[0].spot[0] - list[1].spot[0], list[0].spot[1] - list[1].spot[1]);
  assert.ok(dist >= EDGE - 1, `expected waiting lights >= ${EDGE}px apart on planet, got ${dist}px (${JSON.stringify(list.map((k) => k.spot))})`);
});

test('planet mode moves a waiting yellow light off a word box when beside() still lands behind text', async () => {
  const { arrange, EDGE } = await server.ssrLoadModule('/src/v2/lib/dots/lights.ts');
  const makeLight = (id, place) => ({
    id, place, state: 'needs', crew: [place + 1], merged: true, loud: false, aside: false, behind: false, slot: -1, spot: [0, 0], hidden: false,
  });
  const list = [makeLight('t1', 0), makeLight('t2', 1)];
  // Simulate a word/bubble pushing lights to x=60, with the first row (y < 100) still occluded by left-edge text.
  const fakeWords = { beside: () => 60, behind: (_x, y) => y < 100 };
  arrange(list, { stage: { x: 0, y: 54, w: 320, h: 250 }, W: 320, H: 640, R: 86, cx: 160, cy: 159, cover: 300, sky: 0, words: fakeWords, planet: true });
  for (const k of list) assert.equal(fakeWords.behind(k.spot[0], k.spot[1]), false, `light ${k.id} landed behind text at ${JSON.stringify(k.spot)}`);
  const dist = Math.hypot(list[0].spot[0] - list[1].spot[0], list[0].spot[1] - list[1].spot[1]);
  assert.ok(dist >= Math.max(EDGE, 44) - 1, `expected waiting lights >= 44px apart, got ${dist}px (${JSON.stringify(list.map((k) => k.spot))})`);
});

test('measure() ignores text and solid nodes inside 1x1 overflow-hidden/clip ancestors while keeping visible ones', async () => {
  await withDom(server, { role: 'admin', hash: '#/agents' }, async (d) => {
    const { measure, Words } = await d.ssr('/src/v2/lib/dots/words.ts');
    const mkRect = (left, top, right, bottom) => ({
      left, top, right, bottom, width: right - left, height: bottom - top, x: left, y: top, toJSON() {},
    });
    const setRect = (el, r) => {
      el.getBoundingClientRect = () => r;
      el.getClientRects = () => [r];
    };
    const textRects = new WeakMap();
    const origCreateRange = document.createRange.bind(document);
    document.createRange = () => {
      let node = null;
      return {
        selectNodeContents(n) { node = n; },
        getClientRects() { const r = textRects.get(node); return r ? [r] : []; },
      };
    };
    try {
      const page = document.createElement('div');
      const scroll = document.createElement('div');
      const col = document.createElement('div');
      const msg = document.createElement('div');
      setRect(page, mkRect(0, 0, 320, 640));
      setRect(scroll, mkRect(0, 54, 320, 640));
      setRect(col, mkRect(0, 54, 320, 640));
      setRect(msg, mkRect(0, 40, 320, 200));

      // Hidden 1x1 overflow:hidden .nxc-row with full-width child button text (Kopieren).
      const hiddenRow = document.createElement('div');
      hiddenRow.className = 'nxc-row';
      hiddenRow.style.overflow = 'hidden';
      setRect(hiddenRow, mkRect(0, 48, 1, 49));
      const hiddenBtn = document.createElement('button');
      setRect(hiddenBtn, mkRect(6, 48, 70, 68));
      const hiddenText = document.createTextNode('Kopieren');
      textRects.set(hiddenText, mkRect(6, 48, 70, 68));
      hiddenBtn.appendChild(hiddenText);
      hiddenRow.appendChild(hiddenBtn);

      // Hidden 1x1 overflow:clip wrapper with full-width text + solid/svg child.
      const clipRow = document.createElement('div');
      clipRow.style.overflow = 'clip';
      setRect(clipRow, mkRect(100, 48, 101, 49));
      const clipBtn = document.createElement('button');
      setRect(clipBtn, mkRect(104, 48, 160, 68));
      const clipText = document.createTextNode('Zitieren');
      textRects.set(clipText, mkRect(104, 48, 160, 68));
      clipBtn.appendChild(clipText);
      const clipSolid = document.createElement('div');
      clipSolid.setAttribute('data-sky-solid', '');
      setRect(clipSolid, mkRect(170, 48, 220, 68));
      clipRow.appendChild(clipBtn);
      clipRow.appendChild(clipSolid);

      // Visible text and visible solid element.
      const visTextEl = document.createElement('p');
      setRect(visTextEl, mkRect(82, 80, 240, 101));
      const visText = document.createTextNode('The seeds are ordered.');
      textRects.set(visText, mkRect(82, 80, 240, 101));
      visTextEl.appendChild(visText);

      const visSolid = document.createElement('div');
      visSolid.setAttribute('data-sky-solid', '');
      setRect(visSolid, mkRect(68, 140, 304, 190));

      msg.appendChild(hiddenRow);
      msg.appendChild(clipRow);
      msg.appendChild(visTextEl);
      msg.appendChild(visSolid);
      col.appendChild(msg);
      scroll.appendChild(col);
      page.appendChild(scroll);
      document.body.appendChild(page);

      const w = new Words(() => 0);
      assert.equal(measure(w, page, scroll, 0, 0), true);
      w.look();
      assert.equal(w.behind(20, 58), false, '1x1 overflow:hidden .nxc-row text must be ignored');
      assert.equal(w.behind(120, 58), false, '1x1 overflow:clip text must be ignored');
      assert.equal(w.behind(185, 58), false, '1x1 overflow:clip solid child must be ignored');
      assert.equal(w.behind(120, 90), true, 'visible text must remain excluded');
      assert.equal(w.behind(150, 160), true, 'visible [data-sky-solid] must remain excluded');
    } finally {
      document.createRange = origCreateRange;
    }
  });
});

test('pb241: v2-dots LOOK() skips 1x1 overflow:hidden/clip nodes and v2-large-text isolates novie with pinned message IDs', async () => {
  // 1) DOM check: classic closed .nt-row (1x1 overflow:hidden clip-path:inset(50%)) timestamp is ignored, while an opened .nt-row timestamp is excluded.
  await withDom(server, { role: 'admin', hash: '#/agents' }, async (d) => {
    const { measure, Words } = await d.ssr('/src/v2/lib/dots/words.ts');
    const mkRect = (left, top, right, bottom) => ({
      left, top, right, bottom, width: right - left, height: bottom - top, x: left, y: top, toJSON() {},
    });
    const setRect = (el, r) => {
      el.getBoundingClientRect = () => r;
      el.getClientRects = () => [r];
    };
    const textRects = new WeakMap();
    const origCreateRange = document.createRange.bind(document);
    document.createRange = () => {
      let node = null;
      return {
        selectNodeContents(n) { node = n; },
        getClientRects() { const r = textRects.get(node); return r ? [r] : []; },
      };
    };
    try {
      const page = document.createElement('div');
      const scroll = document.createElement('div');
      const col = document.createElement('div');
      const msgClosed = document.createElement('div');
      const msgOpen = document.createElement('div');
      setRect(page, mkRect(0, 0, 393, 852));
      setRect(scroll, mkRect(0, 54, 393, 852));
      setRect(col, mkRect(0, 54, 393, 852));
      setRect(msgClosed, mkRect(0, 80, 393, 140));
      setRect(msgOpen, mkRect(0, 180, 393, 280));

      const closedRow = document.createElement('div');
      closedRow.className = 'nt-row';
      closedRow.style.overflow = 'hidden';
      closedRow.style.clipPath = 'inset(50%)';
      setRect(closedRow, mkRect(16, 128, 17, 129));
      const closedTime = document.createElement('time');
      setRect(closedTime, mkRect(16, 128, 64, 148));
      const closedText = document.createTextNode('06:24');
      textRects.set(closedText, mkRect(16, 128, 64, 148));
      closedTime.appendChild(closedText);
      closedRow.appendChild(closedTime);

      const openRow = document.createElement('div');
      openRow.className = 'nt-row';
      setRect(openRow, mkRect(16, 220, 120, 264));
      const openTime = document.createElement('time');
      setRect(openTime, mkRect(16, 232, 64, 252));
      const openText = document.createTextNode('07:53');
      textRects.set(openText, mkRect(16, 232, 64, 252));
      openTime.appendChild(openText);
      openRow.appendChild(openTime);

      msgClosed.appendChild(closedRow);
      msgOpen.appendChild(openRow);
      col.appendChild(msgClosed);
      col.appendChild(msgOpen);
      scroll.appendChild(col);
      page.appendChild(scroll);
      document.body.appendChild(page);

      const w = new Words(() => 0);
      assert.equal(measure(w, page, scroll, 0, 0), true);
      w.look();
      assert.equal(w.behind(30, 138), false, 'closed 1x1 overflow:hidden .nt-row timestamp must be ignored');
      assert.equal(w.behind(30, 242), true, 'opened visible .nt-row timestamp must remain excluded');
    } finally {
      document.createRange = origCreateRange;
    }
  });

  // 2) QA contract check: v2-dots LOOK() aligns with words.ts hidden-ancestor predicate and keeps >32 threshold.
  const dotsQa = read('qa/v2-dots.cjs');
  assert.match(dotsQa, /r\.width <= 1 && r\.height <= 1 && \/\^\(hidden\|clip\)\$\/\.test\(getComputedStyle\(x\)\.overflow\)/);
  assert.match(dotsQa, /e\.closest\('\.sr-only, \.nt-foot-run'\) \|\| hidden\(e\) \|\| !ground\(e\)/);
  assert.match(dotsQa, /if \(most > 32\) out\.strong\.push/);

  // 3) QA contract check: v2-large-text isolates novie in OVER and pins targetId before tap/hover and evaluate.
  const largeQa = read('qa/v2-large-text.cjs');
  const pagesLine = largeQa.match(/^const PAGES = .*$/m)?.[0] ?? '';
  const overLine = largeQa.match(/^const OVER = .*$/m)?.[0] ?? '';
  assert.doesNotMatch(pagesLine, /\['novie', '#\/agents'\]/, 'novie must not share a stub server with files/card/list in PAGES');
  assert.match(overLine, /\['novie', '#\/agents'\]/, 'novie must run in OVER with its own stub server');
  assert.match(largeQa, /const targetId = await .*\.getAttribute\('data-novie-message'\)/);
  assert.match(largeQa, /const target = p\.locator\(`\[data-novie-message="\$\{targetId\}"\]`\)/);

  // 4) Classic NovieDots regression guard: hidden (!nextFace || privacyBlocked) must NOT suppress shown.works on classic when not privacyBlocked.
  const dotsSrc = read('src/v2/surfaces/NovieDots.tsx');
  assert.match(dotsSrc, /works=\{drawn \? !!drawn\.move : privacyBlocked \? false : shown\.works\}/);
  assert.doesNotMatch(dotsSrc, /works=\{drawn \? !!drawn\.move : hidden \? false : shown\.works\}/);
});
