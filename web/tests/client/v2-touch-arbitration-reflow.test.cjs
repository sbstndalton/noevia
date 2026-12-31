'use strict';
// Regression & reflow benchmark suite for mobile touch gesture arbitration and zero-reflow drags
// (use-phone-menu, StepSlider, ThemePicker, use-her-fingers, scroll-area).
if (!globalThis.DOMRect) {
  globalThis.DOMRect = class {
    constructor(x = 0, y = 0, w = 0, h = 0) {
      this.x = x; this.y = y; this.width = w; this.height = h;
      this.top = y; this.left = x; this.right = x + w; this.bottom = y + h;
    }
  };
}
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const touchEvent = (w, el, type, points, t = 0) => {
  const e = new w.Event(type, { bubbles: true, cancelable: type !== 'touchcancel' });
  Object.defineProperty(e, 'touches', { value: points.map((p) => ({ identifier: p.id ?? 1, clientX: p.x, clientY: p.y, target: p.target ?? el })) });
  Object.defineProperty(e, 'timeStamp', { value: t });
  return e;
};

const pointerEvent = (w, type, { pointerId = 1, button = 0, clientX = 0, clientY = 0, bubbles = type !== 'pointerleave' } = {}) => {
  const e = new w.MouseEvent(type, { bubbles, cancelable: true, button, clientX, clientY });
  Object.defineProperty(e, 'pointerId', { value: pointerId, configurable: true });
  return e;
};

const mountPhoneMenu = async (d, { calm = false, width = 375 } = {}) => {
  Object.defineProperty(d.w, 'innerWidth', { configurable: true, value: width });
  d.w.matchMedia = (q) => ({ matches: calm && q === '(prefers-reduced-motion: reduce)', addEventListener() {}, removeEventListener() {} });
  Object.defineProperty(d.w.HTMLElement.prototype, 'offsetWidth', {
    configurable: true,
    get() { return this.hasAttribute('data-phone-menu') ? 288 : 0; },
  });
  const { usePhoneMenu } = await d.ssr('/src/v2/shell/use-phone-menu.ts');
  let api;
  const Host = () => {
    const state = usePhoneMenu(true, false);
    api = state;
    const E = d.React.createElement;
    return E('div', { ref: state.shell, className: 'phone-shell', 'data-shell': '' },
      state.mounted ? E('div', { ref: state.panel, className: 'phone-menu', 'data-phone-menu': '', tabIndex: -1 }) : null,
      E('div', { ref: state.shade, className: 'phone-shade', 'data-shade': '' }),
      E('div', { ref: state.page, className: 'phone-page', 'data-page': '' },
        E('p', { 'data-body': '' }, 'hello'),
      ),
    );
  };
  await d.mount(d.React.createElement(Host));
  await d.settle(20);
  return { getApi: () => api, shell: d.q('[data-shell]'), page: d.q('[data-page]'), body: d.q('[data-body]'), shade: d.q('[data-shade]') };
};

test('use-phone-menu: plain tap defers mount, non-passive touchmove only while dragging, touchcancel rolls back, right peeking edge closes, zero per-frame layout reads', async () => {
  await withDom(server, { handler: () => json({}, 404) }, async (d) => {
    // Instrument listener registration on Element.prototype before mounting.
    const activeTouchMove = new Set();
    const origAdd = d.w.EventTarget.prototype.addEventListener;
    const origRemove = d.w.EventTarget.prototype.removeEventListener;
    d.w.EventTarget.prototype.addEventListener = function (type, fn, opts) {
      if (type === 'touchmove' && this.hasAttribute?.('data-shell')) {
        activeTouchMove.add({ fn, passive: !!(typeof opts === 'object' ? opts?.passive : false) });
      }
      return origAdd.call(this, type, fn, opts);
    };
    d.w.EventTarget.prototype.removeEventListener = function (type, fn, opts) {
      if (type === 'touchmove' && this.hasAttribute?.('data-shell')) {
        for (const entry of activeTouchMove) { if (entry.fn === fn) activeTouchMove.delete(entry); }
      }
      return origRemove.call(this, type, fn, opts);
    };

    // Intercept rAF so we can step 20 spring frames deterministically.
    const rafQueue = [];
    let rafSeq = 1;
    global.requestAnimationFrame = (cb) => { const id = rafSeq++; rafQueue.push({ id, cb }); return id; };
    global.cancelAnimationFrame = (id) => {
      const idx = rafQueue.findIndex((r) => r.id === id);
      if (idx >= 0) rafQueue.splice(idx, 1);
    };

    const { getApi, body, page, shade } = await mountPhoneMenu(d, { calm: false, width: 375 });

    // 1. Idle: zero non-passive touchmove listeners on shell.
    assert.equal([...activeTouchMove].filter((e) => !e.passive).length, 0, 'no non-passive touchmove while idle');

    // 2. Plain tap (< 8 px): leaves mounted === false and releases listener on touchend.
    await d.act(async () => { body.dispatchEvent(touchEvent(d.w, body, 'touchstart', [{ x: 100, y: 200 }], 0)); });
    assert.equal([...activeTouchMove].filter((e) => !e.passive).length, 1, 'non-passive touchmove attached during candidate drag');
    await d.act(async () => { body.dispatchEvent(touchEvent(d.w, body, 'touchmove', [{ x: 103, y: 201 }], 16)); });
    await d.act(async () => { body.dispatchEvent(touchEvent(d.w, body, 'touchend', [], 32)); });
    assert.equal(getApi().mounted, false, 'plain tap does not mount PhoneMenu');
    assert.equal([...activeTouchMove].filter((e) => !e.passive).length, 0, 'non-passive touchmove removed on release');

    // 3. Measure layout reads during 20-move drag + 20-frame spring.
    let styleReads = 0;
    let widthReads = 0;
    const origGetComputedStyle = d.w.getComputedStyle.bind(d.w);
    const wrappedGCS = (el, pseudo) => { styleReads++; return origGetComputedStyle(el, pseudo); };
    d.w.getComputedStyle = wrappedGCS;
    global.getComputedStyle = wrappedGCS;
    Object.defineProperty(d.w.HTMLElement.prototype, 'offsetWidth', {
      configurable: true,
      get() { widthReads++; return this.hasAttribute('data-phone-menu') ? 288 : 0; },
    });

    await d.act(async () => { body.dispatchEvent(touchEvent(d.w, body, 'touchstart', [{ x: 60, y: 200 }], 100)); });
    // Activate drag (> 8 px horizontal).
    await d.act(async () => { body.dispatchEvent(touchEvent(d.w, body, 'touchmove', [{ x: 75, y: 200 }], 116)); });
    assert.equal(getApi().mounted, true, 'crossing SLOP mounts PhoneMenu');

    // Zero counters right before the 20 measured moves + 20 spring frames.
    styleReads = 0;
    widthReads = 0;
    for (let i = 1; i <= 20; i++) {
      await d.act(async () => { body.dispatchEvent(touchEvent(d.w, body, 'touchmove', [{ x: 75 + i * 8, y: 200 }], 116 + i * 16)); });
    }
    const moveReads = styleReads + widthReads;

    // End drag past half with touchcancel: MUST roll back to open === false (to === 0).
    await d.act(async () => { body.dispatchEvent(touchEvent(d.w, body, 'touchcancel', [], 500)); });
    assert.equal(getApi().open, false, 'touchcancel past half rolls back to closed');
    assert.equal([...activeTouchMove].filter((e) => !e.passive).length, 0, 'touchmove detached after touchcancel');

    // Step up to 20 spring frames and measure reads inside frames.
    styleReads = 0;
    widthReads = 0;
    let frames = 0;
    while (rafQueue.length > 0 && frames < 20) {
      const next = rafQueue.shift();
      frames++;
      await d.act(async () => { next.cb(500 + frames * 16); });
    }
    const springReads = styleReads + widthReads;
    const totalReads = moveReads + springReads;
    console.log(`PHONE_MENU_LAYOUT_READS_20MOVES=${totalReads} (moves=${moveReads}, spring=${springReads}, frames=${frames})`);
    assert.equal(moveReads, 0, '0 layout reads during 20 touchmove events');
    assert.equal(springReads, 0, '0 layout reads during spring frames');
    assert.ok(totalReads <= 2, `expected <= 2 total layout reads, got ${totalReads}`);

    // Flush remaining spring frames to settle at p === 0.
    while (rafQueue.length > 0 && frames < 120) {
      const next = rafQueue.shift();
      frames++;
      await d.act(async () => { next.cb(500 + frames * 16); });
    }

    // 4. Open menu (p === 1) accepts close-drag starting at clientX = innerWidth - 10 (right 24 px peeking strip).
    await d.act(async () => { getApi().show(true); });
    while (rafQueue.length > 0 && frames < 300) {
      const next = rafQueue.shift();
      frames++;
      await d.act(async () => { next.cb(2000 + frames * 16); });
    }
    assert.equal(getApi().open, true, 'menu is open');
    assert.match(page.style.transform, /translateX\(288px\)/, 'page shifted by full panel width');

    const startX = 375 - 10;
    await d.act(async () => { shade.dispatchEvent(touchEvent(d.w, shade, 'touchstart', [{ x: startX, y: 200 }], 6000)); });
    const mv = touchEvent(d.w, shade, 'touchmove', [{ x: startX - 20, y: 200 }], 6016);
    await d.act(async () => { shade.dispatchEvent(mv); });
    assert.equal(mv.defaultPrevented, true, 'close drag inside right 24 px peeking strip engages');
    await d.act(async () => { shade.dispatchEvent(touchEvent(d.w, shade, 'touchmove', [{ x: startX - 180, y: 200 }], 6040)); });
    await d.act(async () => { shade.dispatchEvent(touchEvent(d.w, shade, 'touchend', [], 6050)); });
    assert.equal(getApi().open, false, 'close flick from right edge closes menu');

    // Restore wrapped prototypes cleanly.
    d.w.EventTarget.prototype.addEventListener = origAdd;
    d.w.EventTarget.prototype.removeEventListener = origRemove;
    d.w.getComputedStyle = origGetComputedStyle;
    global.getComputedStyle = origGetComputedStyle;
  });
});

test('StepSlider: ignores second finger, clears data-dragging on lostpointercapture, zero per-move layout reads', async () => {
  await withDom(server, { handler: () => json({}, 404) }, async (d) => {
    const { StepSlider } = await d.ssr('/src/v2/components/StepSlider.tsx');
    const chosen = [];
    const hovered = [];
    const steps = [{ id: 'low', name: 'Low' }, { id: 'mid', name: 'Mid' }, { id: 'high', name: 'High' }];
    await d.mount(d.React.createElement(StepSlider, {
      title: 'Thinking', steps, now: 'low',
      onStep: (id) => { chosen.push(id); },
      onOver: (id) => { hovered.push(id); },
    }));
    await d.settle(20);
    const el = d.q('[data-step-slider]');
    el.setPointerCapture = () => {};

    let rectReads = 0;
    let styleReads = 0;
    el.getBoundingClientRect = () => { rectReads++; return new DOMRect(0, 0, 240, 48); };
    const origGCS = d.w.getComputedStyle.bind(d.w);
    const wrappedGCS = (target, pseudo) => { if (target === el) styleReads++; return origGCS(target, pseudo); };
    d.w.getComputedStyle = wrappedGCS;
    global.getComputedStyle = wrappedGCS;

    await d.act(async () => { el.dispatchEvent(pointerEvent(d.w, 'pointerdown', { pointerId: 1, clientX: 24, clientY: 24 })); });
    assert.equal(el.hasAttribute('data-dragging'), true);
    assert.equal(rectReads, 1, 'reads rect once on pointerdown');
    assert.equal(styleReads, 1, 'reads style once on pointerdown');

    // Second finger (pointerId = 2) move/up MUST be ignored.
    await d.act(async () => { el.dispatchEvent(pointerEvent(d.w, 'pointermove', { pointerId: 2, clientX: 230, clientY: 24 })); });
    await d.act(async () => { el.dispatchEvent(pointerEvent(d.w, 'pointerup', { pointerId: 2, clientX: 230, clientY: 24 })); });
    assert.equal(el.hasAttribute('data-dragging'), true, 'second finger up does not end drag');
    assert.deepEqual(chosen, [], 'second finger up does not commit');

    // 20 consecutive pointermove events on pointerId = 1: ZERO layout reads.
    rectReads = 0;
    styleReads = 0;
    for (let i = 1; i <= 20; i++) {
      await d.act(async () => { el.dispatchEvent(pointerEvent(d.w, 'pointermove', { pointerId: 1, clientX: 24 + i * 9, clientY: 24 })); });
    }
    const moveReads = rectReads + styleReads;
    console.log(`STEP_SLIDER_LAYOUT_READS_20MOVES=${moveReads} (rect=${rectReads}, style=${styleReads})`);
    assert.equal(moveReads, 0, '0 per-move layout reads in StepSlider');

    // lostpointercapture on pointerId = 2 is ignored; on pointerId = 1 clears data-dragging.
    const lpc2 = new d.w.Event('lostpointercapture', { bubbles: true });
    Object.defineProperty(lpc2, 'pointerId', { value: 2 });
    await d.act(async () => { el.dispatchEvent(lpc2); });
    assert.equal(el.hasAttribute('data-dragging'), true);

    const lpc1 = new d.w.Event('lostpointercapture', { bubbles: true });
    Object.defineProperty(lpc1, 'pointerId', { value: 1 });
    await d.act(async () => { el.dispatchEvent(lpc1); });
    assert.equal(el.hasAttribute('data-dragging'), false, 'lostpointercapture clears data-dragging');
    assert.equal(hovered.at(-1), null, 'clears hover state');

    d.w.getComputedStyle = origGCS;
    global.getComputedStyle = origGCS;
  });
});

test('ThemePicker: multi-touch cancels prior timer, mismatched pointerId ignored, unmount leaves zero leaked window listeners', async () => {
  await withDom(server, { handler: () => json({}, 404) }, async (d) => {
    const { ThemePicker } = await d.ssr('/src/v2/shell/ThemePicker.tsx');
    const { useTheme } = await d.ssr('/src/v2/shell/theme.ts');
    const { useMods } = await d.ssr('/src/v2/shell/mods.ts');
    const { useColorSource } = await d.ssr('/src/v2/shell/color-source.ts');

    const peeks = [];
    const windowListeners = { pointerup: new Set(), pointercancel: new Set() };
    const origAdd = d.w.addEventListener.bind(d.w);
    const origRemove = d.w.removeEventListener.bind(d.w);
    d.w.addEventListener = (type, fn, opts) => {
      if (type in windowListeners) windowListeners[type].add(fn);
      return origAdd(type, fn, opts);
    };
    d.w.removeEventListener = (type, fn, opts) => {
      if (type in windowListeners) windowListeners[type].delete(fn);
      return origRemove(type, fn, opts);
    };

    let setShown;
    const Host = () => {
      const [shown, _setShown] = d.React.useState(true);
      setShown = _setShown;
      const mods = useMods();
      const baseTheme = useTheme(mods.activeThemeOverrides);
      const colors = useColorSource(baseTheme, mods);
      const peek = d.React.useCallback((l) => { peeks.push(l); baseTheme.peek(l); }, [baseTheme.peek]);
      const themeState = { ...baseTheme, peek };
      return shown ? d.React.createElement(ThemePicker, { themeState, colors }) : null;
    };
    await d.mount(d.React.createElement(Host));
    await d.settle(20);
    const tile = (id) => d.q(`.swatch i[data-preset="${id}"]`).parentElement;
    const wait = (ms) => d.act(async () => { await new Promise((r) => setTimeout(r, ms)); });

    peeks.length = 0;
    // 1. Multi-touch: pointerdown(pine, id=1) -> pointerdown(cobalt, id=2) cancels pine timer.
    await d.act(async () => { tile('pine').dispatchEvent(pointerEvent(d.w, 'pointerdown', { pointerId: 1, clientX: 10, clientY: 10 })); });
    await d.act(async () => { tile('cobalt').dispatchEvent(pointerEvent(d.w, 'pointerdown', { pointerId: 2, clientX: 20, clientY: 20 })); });
    // Mismatched pointerId=1 move/up must NOT cancel cobalt's hold.
    await d.act(async () => { tile('pine').dispatchEvent(pointerEvent(d.w, 'pointermove', { pointerId: 1, clientX: 100, clientY: 100 })); });
    await d.act(async () => { tile('pine').dispatchEvent(pointerEvent(d.w, 'pointerup', { pointerId: 1, clientX: 10, clientY: 10 })); });
    await wait(380);
    const activePeeks = peeks.filter(Boolean).map((p) => p.preset);
    assert.deepEqual(activePeeks, ['cobalt'], 'only cobalt peeked; pine timer cancelled and stray pointerId=1 ignored');
    assert.equal(windowListeners.pointerup.size, 1, 'release listener active mid-hold');
    assert.equal(windowListeners.pointercancel.size, 1, 'cancel listener active mid-hold');

    // 2. Unmount mid-hold leaves 0 leaked window listeners.
    await d.act(async () => { setShown(false); });
    await d.settle(20);
    assert.equal(windowListeners.pointerup.size, 0, '0 leaked pointerup listeners after unmount');
    assert.equal(windowListeners.pointercancel.size, 0, '0 leaked pointercancel listeners after unmount');

    d.w.addEventListener = origAdd;
    d.w.removeEventListener = origRemove;
  });
});

test('use-her-fingers: caches getBoundingClientRect across 20 consecutive touchmove events', async () => {
  await withDom(server, { handler: () => json({}, 404) }, async (d) => {
    const { useHerFingers } = await d.ssr('/src/v2/surfaces/use-her-fingers.ts');
    let rectReads = 0;
    const Host = () => {
      const room = d.React.useRef(null);
      const size = d.React.useMemo(() => ({ width: 800, height: 600 }), []);
      useHerFingers({ on: true, room, size, typing: false, may: () => true, send: () => {}, tapped: () => {} });
      return d.React.createElement('div', { ref: room, 'data-room': '' });
    };
    await d.mount(d.React.createElement(Host));
    await d.settle(20);
    const el = d.q('[data-room]');
    el.getBoundingClientRect = () => { rectReads++; return new DOMRect(10, 20, 320, 240); };

    // Invalidate via scroll so first touch event performs lazy read, then 20 moves reuse cache.
    await d.act(async () => { d.w.dispatchEvent(new d.w.Event('scroll')); });
    rectReads = 0;
    for (let i = 0; i < 20; i++) {
      await d.act(async () => { el.dispatchEvent(touchEvent(d.w, el, 'touchmove', [{ id: 1, x: 50 + i * 2, y: 60 + i }], i * 8)); });
    }
    console.log(`HER_FINGERS_RECT_READS_20MOVES=${rectReads}`);
    assert.ok(rectReads <= 1, `expected <= 1 getBoundingClientRect call across 20 moves, got ${rectReads}`);
  });
});

test('scroll-area.tsx: ScrollAreaPrimitive.Viewport includes overscroll-contain', () => {
  const src = fs.readFileSync(path.join(__dirname, '../../src/v2/components/ui/scroll-area.tsx'), 'utf8');
  const m = src.match(/<ScrollAreaPrimitive\.Viewport[^>]*className="([^"]+)"/);
  assert.ok(m, 'ScrollAreaPrimitive.Viewport className found');
  assert.match(m[1], /\boverscroll-contain\b/, 'overscroll-contain missing on ScrollAreaPrimitive.Viewport');
});
