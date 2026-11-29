'use strict';
// #2906: an upward wheel is applied as a scroll animation, so for the first few ms `scrollTop` still
// equals what the hook last wrote. A streamed chunk landing in that window used to pin to the bottom
// again, which cancels the animation: the wheel was lost, `following` stayed true and every later
// chunk pinned again. This drives the real hook (a minimal fake React, a fake scroller) through that
// exact sequence. The browser model is the one the issue describes: the wheel moves nothing yet.
const test = require('node:test'), assert = require('node:assert/strict');
const fs = require('node:fs'), path = require('node:path'), vm = require('node:vm'), ts = require('typescript');

const code = ts.transpileModule(
  fs.readFileSync(path.join(__dirname, '../../src/useChatScroll.ts'), 'utf8'),
  { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, jsx: ts.JsxEmit.None } },
).outputText;

// Just enough of React for this hook: positional refs and state cells, layout effects that run when
// their dependency list changes.
function mount(scope, active = true) {
  const frames = [];
  const cells = [], effects = [];
  let i = 0, e = 0;
  const react = {
    useRef: (init) => { const k = i++; if (!cells[k]) cells[k] = { current: init }; return cells[k]; },
    useState: (init) => { const k = i++; if (!cells[k]) cells[k] = { v: init }; return [cells[k].v, (v) => { cells[k].v = typeof v === 'function' ? v(cells[k].v) : v; }]; },
    useLayoutEffect: (fn, deps) => { const k = e++; const prev = effects[k]; if (!prev || !prev.deps || deps.some((d, n) => !Object.is(d, prev.deps[n]))) { effects[k] = { deps, run: true, fn }; } else { effects[k] = { ...prev, run: false, fn }; } },
  };
  const mod = {};
  vm.runInNewContext(code, { exports: mod, require: (id) => (id === 'react' ? react : require(id)), requestAnimationFrame: (f) => { frames.push(f); return frames.length; } });
  const el = (() => {
    let top = 0;
    const o = { scrollHeight: 2000, clientHeight: 500, parentElement: null,
      get scrollTop() { return top; }, set scrollTop(v) { top = Math.max(0, Math.min(v, o.scrollHeight - o.clientHeight)); } };
    return o;
  })();
  let api;
  const render = (update) => {
    i = 0; e = 0;
    api = mod.useChatScroll(scope, update, active);
    api.scrollRef.current = el;
    for (const x of effects) if (x && x.run) { x.run = false; x.fn(); }
    return api;
  };
  const settle = () => { while (frames.length) frames.shift()(); };
  return { el, render, settle, get api() { return api; } };
}
const wheel = (deltaY, target) => ({ deltaY, target });

test('a streamed chunk right after an upward wheel does not pin the view back to the bottom', () => {
  const m = mount('diary:2026-11-01');
  m.render(1);
  assert.equal(m.el.scrollTop, 1500, 'starts pinned to the bottom');
  m.settle();
  // The reader wheels up. The browser animates it, so nothing has moved when the next chunk lands.
  m.api.onWheel?.(wheel(-120, m.el));
  m.el.scrollHeight = 2020;
  m.render(2);
  assert.equal(m.el.scrollTop, 1500, 'the chunk must not write scrollTop (that would cancel the wheel animation)');
  // The animation then runs; the reader is away from the bottom and stays there as more chunks arrive.
  m.el.scrollTop = 1200;
  m.api.onScroll();
  m.el.scrollHeight = 2040;
  m.render(3);
  assert.equal(m.el.scrollTop, 1200, 'later chunks leave the reader where they scrolled to');
  assert.equal(m.api.atBottom, false);
});

test('the first animation frames, still within the follow threshold, do not re-arm following', () => {
  const m = mount('diary:2026-11-02');
  m.render(1); m.settle();
  m.api.onWheel?.(wheel(-120, m.el));
  m.el.scrollTop = 1480;        // first frame of the animation: only 20 px up, "close enough" to the bottom
  m.api.onScroll();
  m.el.scrollHeight = 2020;
  m.render(2);
  assert.equal(m.el.scrollTop, 1480, 'a chunk between the first and last frame must not pin');
});

test('a wheel inside a nested scroller (a code block) or on a view that does not overflow does not leave the bottom', () => {
  const m = mount('diary:2026-11-03');
  m.render(1); m.settle();
  const code = { scrollHeight: 400, clientHeight: 100, scrollTop: 150, parentElement: m.el };
  m.api.onWheel?.(wheel(-120, code));
  m.el.scrollHeight = 2020;
  m.render(2);
  assert.equal(m.el.scrollTop, 1520, 'a wheel that scrolls a code block is not the reader leaving the stream');
  const short = mount('diary:2026-11-04');
  short.el.scrollHeight = 400;
  short.render(1); short.settle();
  short.api.onWheel?.(wheel(-120, short.el));
  short.el.scrollHeight = 450;
  short.render(2);
  assert.equal(short.api.atBottom, true, 'nothing to scroll: still following');
});

test('scrolling back down to the bottom, or sending (follow), resumes following', () => {
  const m = mount('diary:2026-11-05');
  m.render(1); m.settle();
  m.api.onWheel?.(wheel(-120, m.el));
  m.el.scrollTop = 1000; m.api.onScroll();
  m.api.onWheel?.(wheel(120, m.el));
  m.el.scrollTop = 1500; m.api.onScroll();
  m.el.scrollHeight = 2020;
  m.render(2);
  assert.equal(m.el.scrollTop, 1520, 'back at the bottom: the next chunk pins again');
  m.api.onWheel?.(wheel(-120, m.el));
  m.api.follow();
  m.el.scrollHeight = 2040;
  m.render(3);
  assert.equal(m.el.scrollTop, 1540, 'follow() (sending a message) re-arms it');
});
