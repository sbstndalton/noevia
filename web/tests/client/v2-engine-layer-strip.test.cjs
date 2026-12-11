'use strict';
// Engine > Live layer strip (W7 of the Engine view plan): an expandable "Layers" under a resident model whose placement carries a per-layer list, one cell per layer
// toned by device (with a mark per device, so colour is never the only cue), and an opt-in token flow. Rendered in jsdom with a fetch stub that records every request
// (v2-dom-harness.cjs; not a real browser: no layout, colour or real focus ring). Synthetic names only. The strip is hidden, never faked: no list, no strip.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const layer = (i, deviceId) => ({ i, deviceId, expertsDeviceId: null });
const split = (...counts) => counts.flatMap((n, k) => Array.from({ length: n }, (_, j) => layer(counts.slice(0, k).reduce((a, b) => a + b, 0) + j, `gpu${k}`)));
const entry = (over = {}) => ({
  model: 'synth-chat-big', machineId: 'local', roles: ['smart'],
  parts: [{ deviceId: 'gpu0', weightsBytes: 9.1e9, kvBytes: 1.8e9, computeBytes: 3e8 }, { deviceId: 'gpu1', weightsBytes: 4.5e9, kvBytes: 9e8, computeBytes: 3e8 }],
  spill: { ramBytes: 0, ssdBytes: 0 }, ctx: 32768, kvType: 'q8_0', splitMode: 'layer', source: 'measured', layers: split(32, 16), layersSource: 'measured', ...over,
});
const NO_LAYERS = { model: 'synth-embed', machineId: 'local', roles: ['embedding'], parts: [{ deviceId: 'gpu0', weightsBytes: 6e8, kvBytes: 0, computeBytes: 1e7 }], ctx: 8192, kvType: 'f16', splitMode: 'none', source: 'measured' };
const MODELS = () => [
  { name: 'synth-chat-big', sizeGB: 17.1, loaded: true, labels: [], maxContext: 131072, suggested: false, source: 'cache' },
  { name: 'synth-embed', sizeGB: 0.6, loaded: true, labels: ['embedding'], maxContext: 8192, suggested: false },
];
const DEVICES = () => ({ measuredAt: new Date().toISOString(), machines: [{ machineId: 'local', name: 'Local engine', kind: 'engine', source: 'agent', reason: null, devices: [
  { id: 'gpu0', kind: 'gpu', name: 'Synthetic GPU A', memTotalBytes: 17179869184, memUsedBytes: 12884901888 },
  { id: 'gpu1', kind: 'gpu', name: 'Synthetic GPU B', memTotalBytes: 17179869184, memUsedBytes: 6442450944 },
] }] });

/** `placement` is the body GET /api/engine/placement answers, or a number (the status it answers with). */
function world({ placement, role = 'admin', devices = DEVICES() } = {}) {
  const st = { placement, role, devices };
  st.handler = (rel) => {
    const path = rel.split('?')[0];
    if (path === '/api/features') return { flags: { engineView: true } };
    if (path === '/api/models/installed') return MODELS();
    if (path === '/api/auto-roles') return { configured: true, roles: { smart: 'synth-chat-big' } };
    if (path === '/api/stats') return { up: true, tokensPerSecond: 41.2, timeToFirstToken: 0.4, requestCount: 7, vramGb: 21.6 };
    if (path === '/api/models/machines') return st.role === 'admin' ? { machines: [{ id: 'local', builtIn: true, name: null, address: null, services: [] }], services: [{ id: 'chatSmart', mode: 'chat', machine: 'local' }], health: { services: {}, machines: { local: 'up' } } } : json({ error: 'Administrator access is required.' }, 403);
    if (path === '/api/models/inference-budget') return { budgetGib: 24, source: 'deployment', defaultGib: 24, minGib: 4, maxGib: 96 };
    if (path === '/api/models/assignments') return { admin: true, services: [] };
    if (path === '/api/engine/devices') return st.devices;
    if (path === '/api/engine/placement') return typeof st.placement === 'number' ? json({ error: 'x' }, st.placement) : { version: 'pl-1', models: st.placement };
    return undefined;
  };
  return st;
}
const LONG = 600_000;
async function mountLive(d, { isAdmin = true, placementMs = LONG } = {}) {
  const { clearRequestCache } = await d.ssr('/src/shared/request-cache.ts');
  clearRequestCache();
  const { EngineLive } = await d.ssr('/src/v2/surfaces/EngineLive.tsx');
  await d.mount(d.React.createElement(EngineLive, { isAdmin, models: MODELS(), intervals: { stats: LONG, machines: LONG, slow: LONG, devices: LONG, placement: placementMs, age: LONG } }));
  await d.settle(200);
}
const rowOf = (d, model) => d.q(`[data-model="${model}"]`);
const toggleOf = (d, model) => rowOf(d, model)?.querySelector('[data-model-layers] button[aria-expanded]');
async function open(d, model = 'synth-chat-big') {
  const b = toggleOf(d, model);
  assert.ok(b, `a Layers button under ${model}`);
  await d.click(b);
  await d.settle(60);
  return rowOf(d, model).querySelector('[data-layer-strip]');
}
const placementRequests = (d) => d.requests.filter((r) => r.url.split('?')[0] === '/api/engine/placement');
const playButton = (d) => d.q('[data-flow-play]');
const flowOf = (d) => d.q('[data-layer-strip]').getAttribute('data-flow');
const dotShown = (d) => d.q('[data-flow-dot] > span').className.includes('opacity-100');
const lit = (d) => d.qa('[data-layer-cell][data-lit="1"], [data-layer-cell][data-lit="2"], [data-layer-run][data-lit="1"], [data-layer-run][data-lit="2"]');
/** Counts the intervals and animation frames a page starts, and the ones still running. */
function watchTimers(w) {
  const open = new Set();
  let frames = 0;
  const [si, ci] = [w.setInterval.bind(w), w.clearInterval.bind(w)];
  w.setInterval = (...a) => { const id = si(...a); open.add(id); return id; };
  w.clearInterval = (id) => { open.delete(id); return ci(id); };
  const raf = w.requestAnimationFrame?.bind(w);
  if (raf) w.requestAnimationFrame = (...a) => { frames += 1; return raf(...a); };
  return { open, frames: () => frames };
}
const reducedMotion = (w) => { w.matchMedia = (q) => ({ matches: /prefers-reduced-motion/.test(q), addEventListener() {}, removeEventListener() {} }); };

// ---------- What an administrator sees ----------

test('admin: a model with a per-layer list has a collapsed Layers button; one without has none (no strip, no empty heading)', async () => {
  const st = world({ placement: [entry(), NO_LAYERS] });
  await withDom(server, { role: 'admin', hash: '#/engine/live', handler: st.handler }, async (d) => {
    await mountLive(d);
    const b = toggleOf(d, 'synth-chat-big');
    assert.ok(b);
    assert.equal(b.getAttribute('aria-expanded'), 'false');
    assert.equal(b.textContent, 'Layers');
    assert.match(b.getAttribute('aria-label'), /Layers of synth-chat-big/);
    assert.equal(d.q('[data-layer-strip]'), null, 'closed: nothing of the strip is on the page');
    assert.equal(toggleOf(d, 'synth-embed'), null, 'no list, no Layers button');
    assert.equal(placementRequests(d).length, 1);
  });
});

test('open: one cell per layer toned by device, a legend that names devices from the data with their share, the source, and a text equivalent', async () => {
  const st = world({ placement: [entry(), NO_LAYERS] });
  await withDom(server, { role: 'admin', hash: '#/engine/live', handler: st.handler }, async (d) => {
    await mountLive(d);
    const strip = await open(d);
    assert.equal(toggleOf(d, 'synth-chat-big').getAttribute('aria-expanded'), 'true');
    assert.equal(strip.getAttribute('data-mode'), 'cells');
    const cells = strip.querySelectorAll('[data-layer-cell]');
    assert.equal(cells.length, 48);
    assert.deepEqual([...new Set([...cells].map((c) => c.getAttribute('data-device')))], ['gpu0', 'gpu1']);
    assert.equal(strip.querySelectorAll('[data-layer-cell][data-device="gpu0"]').length, 32);
    assert.equal(strip.querySelectorAll('[data-layer-cell][data-device="gpu1"]').length, 16);
    assert.equal(cells[0].getAttribute('data-tone'), '0');
    assert.equal(cells[47].getAttribute('data-tone'), '1');
    assert.ok(cells[0].innerHTML.includes('bg-seg-model') && cells[47].innerHTML.includes('bg-seg-kv'), 'each device has its own tone');
    assert.notEqual(cells[0].innerHTML.includes('size-1 rounded-full'), cells[47].innerHTML.includes('size-1 rounded-full'), 'and its own mark');
    // The legend: names come from the devices route; the share is of all layers.
    const legend = [...strip.querySelectorAll('[data-legend-device]')].map((n) => n.textContent);
    assert.deepEqual(legend, ['Synthetic GPU A: 32 of 48 layers (67%)', 'Synthetic GPU B: 16 of 48 layers (33%)']);
    assert.match(strip.querySelector('[data-layers-summary]').textContent, /48 layers on 2 devices/);
    assert.equal(strip.querySelector('[data-layers-source]').textContent, 'Measured');
    assert.equal(strip.querySelector('[data-layers-derived]'), null);
    // The text equivalent: the image has a label and a list that says which layers are where.
    const img = strip.querySelector('[role="img"]');
    assert.match(img.getAttribute('aria-label'), /48 layers on 2 devices, in order from the first layer to the last/);
    const list = strip.querySelector('[data-layers-text]');
    assert.equal(img.getAttribute('aria-describedby'), list.id);
    assert.deepEqual([...list.querySelectorAll('li')].map((n) => n.textContent), ['Layers 1-32 on Synthetic GPU A', 'Layers 33-48 on Synthetic GPU B']);
    assert.ok(list.className.includes('sr-only'), 'the list is for screen readers');
    // Tone, not outline: no border, shadow or blur on the strip (the focus ring of its scroll area is the only ring).
    assert.doesNotMatch(strip.innerHTML.replace(/focus-visible:ring-2 focus-visible:ring-ring/g, ''), /\bborder\b|shadow|blur|ring-/);
    // Collapsing takes the strip away again.
    await d.click(toggleOf(d, 'synth-chat-big'));
    assert.equal(d.q('[data-layer-strip]'), null);
  });
});

test('a device the server did not name shows its id; the estimated variant says Estimated and that the map was derived; a source the server did not give says nothing', async () => {
  const st = world({ placement: [entry({ source: 'estimated', layersSource: 'derived' })], devices: { measuredAt: null, machines: [] } });
  await withDom(server, { role: 'admin', hash: '#/engine/live', handler: st.handler }, async (d) => {
    await mountLive(d);
    const strip = await open(d);
    assert.deepEqual([...strip.querySelectorAll('[data-legend-device]')].map((n) => n.textContent), ['gpu0: 32 of 48 layers (67%)', 'gpu1: 16 of 48 layers (33%)']);
    assert.equal(strip.querySelector('[data-layers-source]').textContent, 'Estimated');
    assert.match(strip.querySelector('[data-layers-derived]').textContent, /worked out from the offload settings/);
  });
  const unknown = world({ placement: [entry({ source: 'guessed', layersSource: null })] });
  await withDom(server, { role: 'admin', hash: '#/engine/live', handler: unknown.handler }, async (d) => {
    await mountLive(d);
    const strip = await open(d);
    assert.equal(strip.querySelector('[data-layers-source]'), null);
    assert.equal(strip.querySelector('[data-layers-derived]'), null);
  });
});

test('a long model is drawn as runs (one block per device stretch) and the words still say how many layers; more devices than tones are listed, not drawn', async () => {
  const wide = world({ placement: [entry({ layers: split(90, 50, 20) })] });
  await withDom(server, { role: 'admin', hash: '#/engine/live', handler: wide.handler }, async (d) => {
    await mountLive(d);
    const strip = await open(d);
    assert.equal(strip.getAttribute('data-mode'), 'runs');
    assert.equal(strip.querySelectorAll('[data-layer-cell]').length, 0, 'not a cell per layer');
    assert.deepEqual([...strip.querySelectorAll('[data-layer-run]')].map((n) => n.getAttribute('data-layer-run')), ['1-90', '91-140', '141-160']);
    assert.match(strip.querySelector('[data-layers-summary]').textContent, /160 layers on 3 devices/);
    assert.deepEqual([...strip.querySelectorAll('[data-layers-text] li')].map((n) => n.textContent), ['Layers 1-90 on Synthetic GPU A', 'Layers 91-140 on Synthetic GPU B', 'Layers 141-160 on gpu2']);
    assert.equal(new Set([...strip.querySelectorAll('[data-legend-device] [data-swatch]')].map((n) => n.getAttribute('data-swatch'))).size, 3, 'a tone and a mark of its own each');
  });
  const many = world({ placement: [entry({ layers: split(2, 2, 2, 2, 2, 2, 2) })] });
  await withDom(server, { role: 'admin', hash: '#/engine/live', handler: many.handler }, async (d) => {
    await mountLive(d);
    const strip = await open(d);
    assert.equal(strip.getAttribute('data-mode'), 'text');
    assert.equal(strip.querySelectorAll('[data-layer-cell], [data-layer-run]').length, 0, 'nothing drawn');
    assert.equal(playButton(d), null, 'and nothing to animate');
    assert.match(strip.querySelector('[data-layers-too-many]').textContent, /listed instead/);
    assert.equal(strip.querySelectorAll('[data-layers-text] li').length, 7, 'the list is shown, not hidden');
    assert.ok(!strip.querySelector('[data-layers-text]').className.includes('sr-only'));
  });
});

// ---------- Hidden, never faked ----------

test('no per-layer list, or one that cannot be trusted: no Layers button anywhere', async () => {
  const bad = [{ ...entry(), layers: undefined }, entry({ layers: [layer(0, 'gpu0'), layer(2, 'gpu0')] }), entry({ layers: [layer(0, 'gpu0'), { i: NaN, deviceId: 'gpu0' }] }), entry({ layers: [] })];
  for (const one of bad) {
    const st = world({ placement: [one] });
    await withDom(server, { role: 'admin', hash: '#/engine/live', handler: st.handler }, async (d) => {
      await mountLive(d);
      assert.ok(rowOf(d, 'synth-chat-big'), 'the model row is still there');
      assert.equal(d.q('[data-model-layers]'), null);
      assert.equal(d.q('[data-layer-strip]'), null);
    });
  }
});

test('404 (the route is off or not shipped): nothing on screen, one request, no retry; 403 stops for good; a member never asks; a failure keeps trying slowly, not at once', async () => {
  for (const status of [404, 403]) {
    const st = world({ placement: status });
    await withDom(server, { role: 'admin', hash: '#/engine/live', handler: st.handler }, async (d) => {
      await mountLive(d, { placementMs: 30 });
      await d.settle(500);
      assert.equal(d.q('[data-model-layers]'), null, `${status}: no strip`);
      assert.equal(placementRequests(d).length, 1, `${status}: one request in 500 ms at a 30 ms poll`);
      assert.doesNotMatch(d.q('[data-engine-live]').textContent, /Layers/);
    });
  }
  const member = world({ placement: [entry()], role: 'member' });
  await withDom(server, { role: 'member', hash: '#/engine/live', handler: member.handler }, async (d) => {
    await mountLive(d, { isAdmin: false, placementMs: 30 });
    await d.settle(300);
    assert.equal(placementRequests(d).length, 0, 'a member asks for no placement at all');
    assert.equal(d.q('[data-model-layers]'), null);
  });
  const failing = world({ placement: 500 });
  await withDom(server, { role: 'admin', hash: '#/engine/live', handler: failing.handler }, async (d) => {
    await mountLive(d, { placementMs: 30 });
    await d.settle(500);
    assert.equal(placementRequests(d).length, 1, 'a failed read backs off (seconds), it does not retry at the poll rate');
    assert.equal(d.q('[data-model-layers]'), null);
  });
});

test('an administrator whose switch is on polls placement at its own pace and an answer that arrives later shows the strip', async () => {
  const st = world({ placement: 404 });
  await withDom(server, { role: 'admin', hash: '#/engine/live', handler: st.handler }, async (d) => {
    await mountLive(d);
    assert.equal(d.q('[data-model-layers]'), null);
    st.placement = [entry()];
    d.requests.length = 0;
  });
  const later = world({ placement: [entry()] });
  await withDom(server, { role: 'admin', hash: '#/engine/live', handler: later.handler }, async (d) => {
    await mountLive(d, { placementMs: 80 });
    await d.settle(400);
    assert.ok(placementRequests(d).length >= 2, `polled: ${placementRequests(d).length}`);
    assert.ok(toggleOf(d, 'synth-chat-big'));
  });
});

// ---------- The token flow ----------
// It is an illustration, and says so beside its button: live activity is the "Right now" panel (v2-engine-now.test.cjs).

test('it never autoplays: opened, the strip sits still (no dot, nothing lit, state idle) however long it stays open', async () => {
  const st = world({ placement: [entry()] });
  await withDom(server, { role: 'admin', hash: '#/engine/live', handler: st.handler }, async (d) => {
    const timers = watchTimers(d.w);
    await mountLive(d);
    await open(d);
    await d.settle(900);
    assert.equal(flowOf(d), 'idle');
    assert.equal(dotShown(d), false);
    assert.equal(lit(d).length, 0);
    assert.equal(timers.open.size, 0, 'no timer of its own is running');
    assert.equal(playButton(d).textContent, 'Show layer order (illustration)');
  });
});

test('Play steps a dot through the layers in order, lighting the device it is in; pressing again stops it; Escape stops it; focus stays on the button', async () => {
  const st = world({ placement: [entry()] });
  await withDom(server, { role: 'admin', hash: '#/engine/live', handler: st.handler }, async (d) => {
    await mountLive(d);
    await open(d);
    const button = playButton(d);
    button.focus();
    await d.click(button);
    assert.equal(flowOf(d), 'playing');
    assert.equal(playButton(d), button, 'the same button (it is not remounted)');
    assert.equal(button.textContent, 'Stop illustration');
    assert.equal(dotShown(d), true);
    const first = d.qa('[data-layer-cell][data-lit="2"]').map((c) => Number(c.getAttribute('data-layer-cell')));
    assert.deepEqual(first, [1], 'the dot starts on the first layer');
    assert.ok(d.qa('[data-layer-cell][data-lit="1"]').every((c) => c.getAttribute('data-device') === 'gpu0'), 'the rest of its device stretch is lit lightly');
    assert.equal(lit(d).length, 32, 'the whole stretch of the first device');
    await d.waitFor(() => { const at = d.qa('[data-layer-cell][data-lit="2"]').map((c) => Number(c.getAttribute('data-layer-cell')))[0]; return at > 3; }, { what: 'the dot to move on' });
    const dot = d.q('[data-flow-dot]');
    assert.match(dot.getAttribute('style'), /width: 2\.0833\d*%/);
    assert.match(dot.getAttribute('style'), /transform: translateX\((?!0%)\d+00%\)/, 'moved by transform only');
    assert.doesNotMatch(dot.getAttribute('style'), /left|top|margin/);
    assert.equal(d.w.document.activeElement, button, 'focus stayed on the button');
    // Pressing again stops it at once and puts everything back.
    await d.click(button);
    assert.equal(flowOf(d), 'idle');
    assert.equal(dotShown(d), false);
    assert.equal(lit(d).length, 0);
    assert.equal(button.textContent, 'Show layer order (illustration)');
    // Escape stops it too.
    await d.click(button);
    assert.equal(flowOf(d), 'playing');
    await d.act(async () => { button.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); });
    assert.equal(flowOf(d), 'idle');
    assert.equal(d.w.document.activeElement, button, 'focus is still on the button');
    // Another key does not.
    await d.click(button);
    await d.act(async () => { button.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'a', bubbles: true })); });
    assert.equal(flowOf(d), 'playing');
    await d.click(button);
  });
});

test('the flow reaches the last layer and ends on its own: state done, nothing lit, one polite "Token flow shown", and it can be played again', async () => {
  const st = world({ placement: [entry({ layers: split(4, 2) })] });
  await withDom(server, { role: 'admin', hash: '#/engine/live', handler: st.handler }, async (d) => {
    const timers = watchTimers(d.w);
    await mountLive(d);
    await open(d);
    const status = d.q('[data-flow-status]');
    assert.equal(status.getAttribute('aria-live'), 'polite');
    assert.equal(status.textContent, '', 'nothing said before or while it runs');
    await d.click(playButton(d));
    const seen = new Set();
    await d.waitFor(() => { d.qa('[data-layer-cell][data-lit="2"]').forEach((c) => seen.add(Number(c.getAttribute('data-layer-cell')))); return flowOf(d) === 'done'; }, { what: 'the flow to end', timeout: 8000 });
    assert.deepEqual([...seen].sort((a, b) => a - b), [1, 2, 3, 4, 5, 6], 'every layer was passed, in order');
    assert.equal(lit(d).length, 0);
    assert.equal(dotShown(d), false);
    assert.equal(status.textContent, 'Illustration finished');
    assert.equal(playButton(d).textContent, 'Show layer order (illustration)');
    assert.equal(timers.open.size, 0, 'the timer is gone once the flow ended');
    assert.equal(timers.frames(), 0, 'no animation frame loop either (transform and opacity transitions only)');
    await d.click(playButton(d));
    assert.equal(flowOf(d), 'playing', 'it plays again');
    assert.equal(status.textContent, '', 'and the note is cleared for the next one');
    await d.click(playButton(d));
  });
});

test('a long model is stepped through in strides so the flow still takes about three seconds; the dot ends on the last layer', async () => {
  const st = world({ placement: [entry({ layers: split(90, 50, 20) })] });
  await withDom(server, { role: 'admin', hash: '#/engine/live', handler: st.handler }, async (d) => {
    await mountLive(d);
    await open(d);
    await d.click(playButton(d));
    const begun = Date.now();
    assert.deepEqual(d.qa('[data-layer-run][data-lit="2"]').map((n) => n.getAttribute('data-layer-run')), ['1-90'], 'the run the dot is in is lit');
    await d.waitFor(() => flowOf(d) === 'done', { what: 'the long flow to end', timeout: 9000 });
    const took = Date.now() - begun;
    assert.ok(took >= 2000 && took <= 6000, `took ${took} ms`);
    assert.match(d.q('[data-flow-dot]').getAttribute('style'), /translateX\(15900%\)/, 'rests on the last of 160 layers');
  });
});

test('leaving the strip (closing it, or the section going away) clears the timer: none left', async () => {
  const st = world({ placement: [entry()] });
  await withDom(server, { role: 'admin', hash: '#/engine/live', handler: st.handler }, async (d) => {
    const timers = watchTimers(d.w);
    await mountLive(d);
    await open(d);
    await d.click(playButton(d));
    assert.equal(timers.open.size, 1, 'one timer while it plays');
    await d.click(toggleOf(d, 'synth-chat-big'));
    assert.equal(d.q('[data-layer-strip]'), null);
    assert.equal(timers.open.size, 0, 'closing the Layers stops it');
    await open(d);
    await d.click(playButton(d));
    assert.equal(timers.open.size, 1);
    await d.mount(d.React.createElement('div'));
    assert.equal(timers.open.size, 0, 'closing the whole section stops it too');
    assert.equal(timers.frames(), 0);
  });
});

// ---------- Reduced motion ----------

test('reduced motion (system setting): no Play button, no dot, nothing moves; the order is shown as numbers and in words', async () => {
  const st = world({ placement: [entry()] });
  await withDom(server, { role: 'admin', hash: '#/engine/live', handler: st.handler }, async (d) => {
    reducedMotion(d.w);
    const timers = watchTimers(d.w);
    await mountLive(d);
    const strip = await open(d);
    assert.equal(playButton(d), null, 'no button to start an animation');
    assert.equal(strip.querySelector('[data-flow-rail]'), null);
    assert.equal(strip.querySelector('[data-flow-dot]'), null);
    assert.equal(strip.querySelector('[data-flow-status]'), null);
    assert.match(strip.querySelector('[data-flow-reduced]').textContent, /Motion is off, so the order is shown with numbers: layer 1 first, layer 48 last\./);
    assert.deepEqual([...strip.querySelectorAll('[data-layer-ticks] [data-tick]')].map((n) => n.getAttribute('data-tick')), ['1', '33', '48'], 'numbered ticks at the start of each stretch and at the last layer');
    assert.equal(strip.querySelector('[data-layer-ticks]').getAttribute('aria-hidden'), 'true');
    await d.settle(500);
    assert.equal(lit(d).length, 0);
    assert.equal(timers.open.size, 0);
    assert.equal(strip.getAttribute('data-flow'), 'idle');
    assert.equal(strip.querySelectorAll('[data-layer-cell]').length, 48, 'the strip itself is the same');
    assert.equal(strip.querySelectorAll('[data-layers-text] li').length, 2, 'and so is the text equivalent');
  });
});

test('reduced motion set in Settings (data-motion on the root) does the same, and switching it on while the dot runs ends the flow at once', async () => {
  const st = world({ placement: [entry()] });
  await withDom(server, { role: 'admin', hash: '#/engine/live', handler: st.handler }, async (d) => {
    d.w.document.documentElement.dataset.motion = 'reduce';
    await mountLive(d);
    await open(d);
    assert.equal(playButton(d), null);
    assert.ok(d.q('[data-flow-reduced]'));
    delete d.w.document.documentElement.dataset.motion;
    await d.act(async () => { await new Promise((r) => setTimeout(r, 30)); });
    await d.settle(60);
    assert.ok(playButton(d), 'the button comes back when motion is allowed again');
    await d.click(playButton(d));
    assert.equal(flowOf(d), 'playing');
    await d.act(async () => { d.w.document.documentElement.dataset.motion = 'reduce'; await new Promise((r) => setTimeout(r, 30)); });
    await d.settle(60);
    assert.equal(d.q('[data-layer-strip]').getAttribute('data-flow'), 'idle');
    assert.equal(playButton(d), null);
    assert.equal(lit(d).length, 0);
  });
});

// ---------- Languages ----------

test('the strip speaks the interface language', async () => {
  const st = world({ placement: [entry()] });
  await withDom(server, { role: 'admin', hash: '#/engine/live', handler: st.handler, language: 'de-DE' }, async (d) => {
    await mountLive(d);
    await d.waitFor(() => toggleOf(d, 'synth-chat-big')?.textContent === 'Schichten', { what: 'the German label' });
    const strip = await open(d);
    assert.match(strip.querySelector('[data-layers-summary]').textContent, /48 Schichten auf 2 Geräten/);
    assert.equal(playButton(d).textContent, 'Schichtreihenfolge zeigen (Illustration)');
    assert.deepEqual([...strip.querySelectorAll('[data-layers-text] li')].map((n) => n.textContent), ['Schichten 1-32 auf Synthetic GPU A', 'Schichten 33-48 auf Synthetic GPU B']);
  });
});
