// Client tests for model download pause, resume, truthful kept bytes, changed-file restart,
// older manager without pause capability, > 1 GB cancel confirmation, polling & cross-page sync,
// stale error clearing, error codes, counts, focus retention, and phone auto-fold rules.
'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const textOf = (el) => (el?.textContent ?? '').replace(/\s+/g, ' ').trim();
const posts = (d, re) => d.requests.filter((r) => r.method === 'POST' && re.test(r.url));

function makeHandler(state) {
  return (rel, method, body) => {
    const p = rel.split('?')[0];
    if (p === '/api/features') return { flags: { aiPane: true, aiProviders: true, engineView: true, modelCatalog: true } };
    if (p === '/api/model-manager/downloads' && method === 'GET') {
      state.gets = (state.gets ?? 0) + 1;
      return state.caps === false
        ? { jobs: state.jobs }
        : { jobs: state.jobs, capabilities: state.caps ?? { pause: true } };
    }
    if (/^\/api\/model-manager\/downloads\/[^/]+\/pause$/.test(p) && method === 'POST') {
      return state.onPause ? state.onPause(p) : { ok: true, status: 'paused' };
    }
    if (/^\/api\/model-manager\/downloads\/[^/]+\/resume$/.test(p) && method === 'POST') {
      return state.onResume ? state.onResume(p, body) : { ok: true, status: 'queued' };
    }
    if (/^\/api\/model-manager\/downloads\/[^/]+\/cancel$/.test(p) && method === 'POST') {
      return state.onCancel ? state.onCancel(p) : { ok: true };
    }
    if (p === '/api/models/autotune/queue') return { items: [] };
    if (p === '/api/models/autotune/untuned') return { models: [], skipped: [] };
    if (p === '/api/model-manager/sections') return { unregistered: [] };
    if (p === '/api/models/installed') return [];
    return undefined;
  };
}

test('older manager without capabilities.pause hides Pause, Go on downloading, and Start over buttons', async () => {
  const state = {
    caps: false,
    jobs: [
      { id: 'j1', repo: 'synth/r', filename: 'Run.gguf', status: 'downloading', bytes: 14.2e9, downloaded: 6.1e9, pct: 43 },
      { id: 'j2', repo: 'synth/r', filename: 'Broken.gguf', status: 'error', error: 'RemoteProtocolError: peer closed connection', bytes: 10e9, downloaded: 3.2e9, pct: 32 },
    ],
  };
  await withDom(server, { role: 'admin', hash: '#/chat', handler: makeHandler(state) }, async (d) => {
    const { DownloadsTray } = await d.ssr('/src/v2/components/DownloadsTray.tsx');
    await d.mount(d.React.createElement(DownloadsTray));
    await d.waitFor(() => d.q('[data-tray-toggle]'));
    await d.click(d.q('[data-tray-toggle]'));
    await d.waitFor(() => d.q('[data-tray-job="j2"]'));
    assert.equal(d.q('[data-tray-pause]'), null, 'no Pause button on older manager');
    assert.equal(d.q('[data-tray-resume]'), null, 'no Resume button on older manager');
    assert.doesNotMatch(textOf(d.q('[data-tray-job="j2"]')), /and stay here/, 'older manager does not claim kept bytes');
  });
});

test('tray shows Pause, Paused state, changed-with-paused reason, phone-true connection lost copy, Keep it dialog, and Start over warning', async () => {
  const state = {
    jobs: [
      { id: 'jrun', repo: 'synth/r', filename: 'Run.gguf', status: 'downloading', bytes: 14.2e9, downloaded: 0.5e9, pct: 3.5 },
      { id: 'jpause', repo: 'synth/r', filename: 'Paused.gguf', status: 'paused', bytes: 14.2e9, downloaded: 6.1e9, pct: 43 },
      { id: 'jlost', repo: 'synth/r', filename: 'Lost.gguf', status: 'error', error: 'RemoteProtocolError: peer closed connection', bytes: 14.2e9, downloaded: 4.5e9, pct: 31.7 },
      // Review #2: server marks changed=true while leaving status='paused'.
      { id: 'jchg', repo: 'synth/r', filename: 'Changed.gguf', status: 'paused', error: 'FileChanged: The file changed at the publisher.', changed: true, bytes: 14.2e9, downloaded: 2.0e9, pct: 14 },
    ],
  };
  await withDom(server, { role: 'admin', hash: '#/chat', handler: makeHandler(state) }, async (d) => {
    const { DownloadsTray } = await d.ssr('/src/v2/components/DownloadsTray.tsx');
    const { DOWNLOADS_CHANGED } = await d.ssr('/src/v2/data/model-catalog.ts');
    let changedEvents = 0;
    d.w.addEventListener(DOWNLOADS_CHANGED, () => { changedEvents += 1; });

    await d.mount(d.React.createElement(DownloadsTray));
    await d.waitFor(() => d.q('[data-tray-toggle]'));
    assert.equal(textOf(d.q('[data-tray-toggle]')), 'Downloads · 1 stopped · 1 changed at the source · 1 running · 1 paused');
    await d.click(d.q('[data-tray-toggle]'));
    await d.waitFor(() => d.q('[data-tray-job="jchg"]'));

    assert.equal(textOf(d.q('[data-tray-job="jpause"] [data-tray-bytes]')), 'Paused, 6.1 of 14.2 GB are here');
    assert.equal(d.q('[data-tray-job="jpause"] [data-tray-bytes]').getAttribute('role'), null, 'bytes line must not be role=status');
    assert.equal(d.q('[data-tray-job="jpause"] [data-tray-announce]').getAttribute('role'), 'status', 'dedicated hidden line announces state');
    assert.equal(textOf(d.q('[data-tray-job="jpause"] [data-tray-announce]')), 'Paused');
    assert.match(textOf(d.q('[data-tray-job="jlost"] [data-tray-bytes]')), /The connection was lost\. 4\.5 of 14\.2 GB are here and stay here\. Check whether the computer running Noevia is online\./);
    assert.match(textOf(d.q('[data-tray-job="jchg"] [data-tray-bytes]')), /file changed at the publisher.*Starting over deletes what is here/i);
    assert.equal(textOf(d.q('[data-tray-job="jchg"] [data-tray-resume]')), 'Start over');
    assert.equal(textOf(d.q('[data-tray-job="jpause"] [data-tray-resume]')), 'Go on downloading');
    assert.equal(textOf(d.q('[data-tray-job="jrun"] [data-tray-pause]')), 'Pause');

    // Pause active job fires DOWNLOADS_CHANGED so Engine page stays in sync.
    const beforeEv = changedEvents;
    await d.click(d.q('[data-tray-job="jrun"] [data-tray-pause]'));
    await d.waitFor(() => posts(d, /\/jrun\/pause$/).length === 1, { what: 'pause POST' });
    assert.ok(changedEvents > beforeEv, 'tray notifies Models page after pause');

    // Resume paused job sends empty body.
    await d.click(d.q('[data-tray-job="jpause"] [data-tray-resume]'));
    await d.waitFor(() => posts(d, /\/jpause\/resume$/).length === 1, { what: 'resume POST' });
    assert.equal(posts(d, /\/jpause\/resume$/)[0].body?.restart, undefined);

    // Changed file sends restart: true only on explicit Start over.
    await d.click(d.q('[data-tray-job="jchg"] [data-tray-resume]'));
    await d.waitFor(() => posts(d, /\/jchg\/resume$/).length === 1, { what: 'start over POST' });
    assert.equal(posts(d, /\/jchg\/resume$/)[0].body?.restart, true);

    // Cancel <= 1 GB (jrun is 0.5 GB) skips the extra dialog.
    await d.click(d.q('[data-tray-job="jrun"] [data-tray-cancel]'));
    await d.waitFor(() => posts(d, /\/jrun\/cancel$/).length === 1, { what: 'immediate cancel under 1 GB' });
    assert.equal(d.q('[data-tray-cancel-dialog]'), null);

    // Cancel > 1 GB on a paused job asks once and dismiss button says "Keep it".
    await d.click(d.q('[data-tray-job="jpause"] [data-tray-cancel]'));
    await d.waitFor(() => d.q('[data-tray-cancel-dialog]'), { what: 'cancel confirm dialog over 1 GB' });
    assert.match(textOf(d.q('[data-tray-cancel-dialog]')), /Keep it/);
    assert.equal(posts(d, /\/jpause\/cancel$/).length, 0, 'nothing deleted before confirm');
    await d.click(d.q('[data-tray-cancel-confirm]'));
    await d.waitFor(() => posts(d, /\/jpause\/cancel$/).length === 1, { what: 'confirmed cancel' });
  });
});

test('review #1 & #4: tab return refreshes paused jobs (second device), lost answer clears on next list, 409 codes and ok:false cancel are translated', async () => {
  const state = {
    jobs: [{ id: 'j1', repo: 'synth/r', filename: 'One.gguf', status: 'paused', bytes: 10e9, downloaded: 2e9, pct: 20 }],
    onResume: () => json({ error: 'network dropped' }, 502),
    onCancel: () => ({ ok: false }),
  };
  await withDom(server, { role: 'admin', hash: '#/chat', handler: makeHandler(state) }, async (d) => {
    const { DownloadsTray } = await d.ssr('/src/v2/components/DownloadsTray.tsx');
    await d.mount(d.React.createElement(DownloadsTray));
    await d.waitFor(() => d.q('[data-tray-toggle]'));
    await d.click(d.q('[data-tray-toggle]'));
    await d.waitFor(() => d.q('[data-tray-job="j1"]'));

    // Lost resume answer shows failure, then clears automatically when next list shows job running.
    const getsBeforeFail = state.gets;
    await d.click(d.q('[data-tray-job="j1"] [data-tray-resume]'));
    await d.waitFor(() => d.q('[data-tray-failure]') && state.gets > getsBeforeFail, { what: 'lost answer failure' });
    state.jobs = [{ id: 'j1', repo: 'synth/r', filename: 'One.gguf', status: 'downloading', bytes: 10e9, downloaded: 2.1e9, pct: 21 }];
    const getsBefore = state.gets;
    Object.defineProperty(d.w.document, 'visibilityState', { value: 'visible', configurable: true });
    await d.act(async () => { d.w.document.dispatchEvent(new d.w.Event('visibilitychange')); });
    await d.waitFor(() => state.gets > getsBefore && d.q('[data-tray-job="j1"][data-job-status="downloading"]'), { what: 'visibilitychange refreshes' });
    assert.equal(d.q('[data-tray-failure]'), null, 'stale failure cleared when list confirmed state');

    // 409 not_running code shows translated sentence, never raw English.
    state.onPause = () => json({ ok: false, code: 'not_running', error: 'RAW ENGLISH SERVER TEXT' }, 409);
    await d.click(d.q('[data-tray-job="j1"] [data-tray-pause]'));
    await d.waitFor(() => d.q('[data-tray-failure]'), { what: '409 failure' });
    assert.equal(textOf(d.q('[data-tray-failure]')), 'That download is no longer running.');
    assert.doesNotMatch(textOf(d.q('[data-tray-failure]')), /RAW ENGLISH/);

    // cancel returning 200 { ok: false } is NOT treated as done.
    state.jobs = [{ id: 'j1', repo: 'synth/r', filename: 'One.gguf', status: 'downloading', bytes: 10e9, downloaded: 0.2e9, pct: 2 }];
    const { notifyDownloadsChanged } = await d.ssr('/src/v2/data/model-catalog.ts');
    await d.act(async () => { notifyDownloadsChanged(); });
    await d.waitFor(() => textOf(d.q('[data-tray-job="j1"] [data-tray-bytes]')).includes('0.2'), { what: 'small job size rendered' });
    await d.click(d.q('[data-tray-job="j1"] [data-tray-cancel]'));
    await d.waitFor(() => textOf(d.q('[data-tray-failure]')).includes('no longer active'), { what: 'ok:false cancel refused' });
  });
});

test('review #5 & #7: header counts all 5 paused jobs with "+1 more", and single toggle button keeps focus across Pause -> Go on', async () => {
  const mk = (i, status = 'paused') => ({ id: `j${i}`, repo: 'synth/r', filename: `M${i}.gguf`, status, bytes: 10e9, downloaded: 2e9, pct: 20 });
  const state = {
    jobs: [mk(1, 'downloading'), mk(2), mk(3), mk(4), mk(5), mk(6)],
  };
  await withDom(server, { role: 'admin', hash: '#/chat', handler: makeHandler(state) }, async (d) => {
    const { DownloadsTray } = await d.ssr('/src/v2/components/DownloadsTray.tsx');
    await d.mount(d.React.createElement(DownloadsTray));
    await d.waitFor(() => d.q('[data-tray-toggle]'));
    assert.equal(textOf(d.q('[data-tray-toggle]')), 'Downloads · 1 running · 5 paused');
    await d.click(d.q('[data-tray-toggle]'));
    await d.waitFor(() => d.q('[data-tray-more]'));
    assert.equal(textOf(d.q('[data-tray-more]')), '+2 more');

    // Focus retention on the single toggle button across state change.
    const btn = d.q('[data-tray-job="j1"] [data-tray-toggle-job]');
    btn.focus();
    assert.equal(d.w.document.activeElement, btn);
    state.jobs = [mk(1, 'paused'), mk(2), mk(3), mk(4), mk(5), mk(6)];
    const { notifyDownloadsChanged } = await d.ssr('/src/v2/data/model-catalog.ts');
    await d.act(async () => { notifyDownloadsChanged(); });
    await d.waitFor(() => textOf(d.q('[data-tray-job="j1"] [data-tray-toggle-job]')) === 'Go on downloading');
    assert.equal(d.w.document.activeElement, btn, 'focus stays on the same button node');
  });
});

test('review #8: on a phone, panel stays folded while nothing runs and opens by itself only when something new fails', async () => {
  const state = {
    jobs: [
      { id: 'jp', repo: 'synth/r', filename: 'Paused.gguf', status: 'paused', bytes: 10e9, downloaded: 2e9, pct: 20 },
      { id: 'je1', repo: 'synth/r', filename: 'OldErr.gguf', status: 'error', error: 'RemoteProtocolError: peer closed', bytes: 10e9, downloaded: 1e9, pct: 10 },
    ],
  };
  await withDom(server, { role: 'admin', hash: '#/chat', handler: makeHandler(state) }, async (d) => {
    d.w.matchMedia = (q) => ({ matches: q.includes('max-width: 767px'), media: q, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} });
    const { DownloadsTray } = await d.ssr('/src/v2/components/DownloadsTray.tsx');
    const { notifyDownloadsChanged } = await d.ssr('/src/v2/data/model-catalog.ts');
    await d.mount(d.React.createElement(DownloadsTray));
    await d.waitFor(() => d.q('[data-tray-toggle]'));
    assert.equal(d.q('[data-tray-toggle]').getAttribute('aria-expanded'), 'false', 'starts folded with only paused/old error');

    // A new running job appears on phone: stays folded until failure or tap.
    state.jobs = [...state.jobs, { id: 'jr', repo: 'synth/r', filename: 'New.gguf', status: 'downloading', bytes: 10e9, downloaded: 1e9, pct: 10 }];
    await d.act(async () => { notifyDownloadsChanged(); });
    await d.waitFor(() => textOf(d.q('[data-tray-toggle]')).includes('1 running'));
    assert.equal(d.q('[data-tray-toggle]').getAttribute('aria-expanded'), 'false');

    // That job fails: panel opens by itself on phone.
    state.jobs = state.jobs.map((j) => (j.id === 'jr' ? { ...j, status: 'error', error: 'RemoteProtocolError: peer closed' } : j));
    await d.act(async () => { notifyDownloadsChanged(); });
    await d.waitFor(() => d.q('[data-tray-toggle]').getAttribute('aria-expanded') === 'true', { what: 'auto-opens on new failure' });
  });
});

test('downloadErrorKey classifies FileChanged and RangesIgnored cleanly', async () => {
  await withDom(server, { role: 'admin', hash: '#/chat', handler: makeHandler({ jobs: [] }) }, async (d) => {
    const { downloadErrorKey } = await d.ssr('/src/v2/data/download-errors.ts');
    assert.equal(downloadErrorKey('FileChanged: The file changed at the publisher.'), 'ai.dl.errChanged');
    assert.equal(downloadErrorKey('RangesIgnored: The publisher does not allow continuing from where it stopped.'), 'ai.dl.errRangesIgnored');
  });
});

test('checksumMissing renders an honest unverified message instead of bare Done', async () => {
  const state = {
    jobs: [
      { id: 'nc1', repo: 'synth/r', filename: 'Unverified.gguf', status: 'done', bytes: 1e9, downloaded: 1e9, pct: 100, checksumMissing: true },
    ],
  };
  await withDom(server, { role: 'admin', hash: '#/chat', handler: makeHandler(state) }, async (d) => {
    const { DownloadsTray } = await d.ssr('/src/v2/components/DownloadsTray.tsx');
    await d.mount(d.React.createElement(DownloadsTray));
    await d.waitFor(() => d.q('[data-tray-toggle]'));
    await d.click(d.q('[data-tray-toggle]'));
    await d.waitFor(() => d.q('[data-tray-job="nc1"]'));
    const txt = textOf(d.q('[data-tray-job="nc1"] [data-tray-bytes]'));
    assert.ok(txt.includes('no checksum'), `expected unverified checksum text, got: ${txt}`);
  });
});

test('second-look #1: folded line names stopped and changed; second failure re-opens; never folds under finger', async () => {
  const state = {
    jobs: [
      { id: 'je', repo: 'synth/r', filename: 'Err.gguf', status: 'error', error: 'RemoteProtocolError: peer closed', bytes: 10e9, downloaded: 2e9, pct: 20 },
      { id: 'jc', repo: 'synth/r', filename: 'Chg.gguf', status: 'paused', changed: true, bytes: 10e9, downloaded: 1e9, pct: 10 },
    ],
  };
  await withDom(server, { role: 'admin', hash: '#/chat', handler: makeHandler(state) }, async (d) => {
    d.w.matchMedia = (q) => ({ matches: q.includes('max-width: 767px'), media: q, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} });
    const { DownloadsTray } = await d.ssr('/src/v2/components/DownloadsTray.tsx');
    const { notifyDownloadsChanged } = await d.ssr('/src/v2/data/model-catalog.ts');
    await d.mount(d.React.createElement(DownloadsTray));
    await d.waitFor(() => d.q('[data-tray-toggle]'));
    assert.equal(d.q('[data-tray-toggle]').getAttribute('aria-expanded'), 'false', 'starts folded on phone');
    assert.equal(textOf(d.q('[data-tray-toggle]')), 'Downloads · 1 stopped · 1 changed at the source');

    // Second failure after "Go on" opens the tray again because seenErrors forgot the id while running.
    state.jobs = [
      { id: 'je', repo: 'synth/r', filename: 'Err.gguf', status: 'downloading', bytes: 10e9, downloaded: 2.5e9, pct: 25 },
    ];
    await d.act(async () => { notifyDownloadsChanged(); });
    await d.waitFor(() => textOf(d.q('[data-tray-toggle]')).includes('1 running'));
    state.jobs = [
      { id: 'je', repo: 'synth/r', filename: 'Err.gguf', status: 'error', error: 'RemoteProtocolError: peer closed', bytes: 10e9, downloaded: 3e9, pct: 30 },
    ];
    await d.act(async () => { notifyDownloadsChanged(); });
    await d.waitFor(() => d.q('[data-tray-toggle]').getAttribute('aria-expanded') === 'true', { what: 'second failure re-opens' });

    // Never fold under his finger when he pauses the only running download after opening it himself.
    state.jobs = [{ id: 'jr', repo: 'synth/r', filename: 'Run.gguf', status: 'downloading', bytes: 10e9, downloaded: 1e9, pct: 10 }];
    state.onPause = () => {
      state.jobs = [{ id: 'jr', repo: 'synth/r', filename: 'Run.gguf', status: 'paused', bytes: 10e9, downloaded: 1e9, pct: 10 }];
      return { ok: true, status: 'paused' };
    };
    await d.act(async () => { notifyDownloadsChanged(); });
    await d.waitFor(() => d.q('[data-tray-job="jr"] [data-tray-pause]'));
    await d.click(d.q('[data-tray-job="jr"] [data-tray-pause]'));
    await d.waitFor(() => d.q('[data-tray-job="jr"][data-job-status="paused"]'));
    assert.equal(d.q('[data-tray-toggle]').getAttribute('aria-expanded'), 'true', 'stays open after pressing Pause');
  });
});

test('second-look #2, #3, #4, #5: announce stays silent on byte ticks; first list ends pendingAct; aria-disabled keeps focus; slow pause clears not_running', async () => {
  let resolvePause;
  const state = {
    jobs: [{ id: 'j1', repo: 'synth/r', filename: 'One.gguf', status: 'downloading', bytes: 10e9, downloaded: 1e9, pct: 10 }],
    onPause: () => new Promise((r) => { resolvePause = r; }),
  };
  await withDom(server, { role: 'admin', hash: '#/chat', handler: makeHandler(state) }, async (d) => {
    const { DownloadsTray } = await d.ssr('/src/v2/components/DownloadsTray.tsx');
    const { notifyDownloadsChanged } = await d.ssr('/src/v2/data/model-catalog.ts');
    await d.mount(d.React.createElement(DownloadsTray));
    await d.waitFor(() => d.q('[data-tray-toggle]'));
    await d.click(d.q('[data-tray-toggle]'));
    await d.waitFor(() => d.q('[data-tray-job="j1"] [data-tray-toggle-job]'));

    // #2: bytes advance, hidden announce stays strictly "Downloading".
    assert.equal(textOf(d.q('[data-tray-job="j1"] [data-tray-announce]')), 'Downloading');
    assert.equal(d.q('[data-tray-job="j1"] [data-tray-bytes]').getAttribute('role'), null);
    state.jobs = [{ id: 'j1', repo: 'synth/r', filename: 'One.gguf', status: 'downloading', bytes: 10e9, downloaded: 3e9, pct: 30 }];
    await d.act(async () => { notifyDownloadsChanged(); });
    await d.waitFor(() => textOf(d.q('[data-tray-job="j1"] [data-tray-bytes]')).includes('3.0'));
    assert.equal(textOf(d.q('[data-tray-job="j1"] [data-tray-announce]')), 'Downloading');

    // #4: during press, aria-disabled="true" (NOT disabled) keeps focus on the button.
    const btn = d.q('[data-tray-job="j1"] [data-tray-toggle-job]');
    btn.focus();
    await d.click(btn);
    await d.waitFor(() => btn.getAttribute('aria-disabled') === 'true', { what: 'aria-disabled during press' });
    assert.equal(btn.hasAttribute('disabled'), false, 'must not set HTML disabled during press');
    assert.equal(d.w.document.activeElement, btn, 'focus stays on button during press');

    // #5: slow pause gets 409 not_running, then clears once the list shows paused.
    resolvePause(json({ ok: false, code: 'not_running', error: 'Download is not running.' }, 409));
    await d.waitFor(() => textOf(d.q('[data-tray-failure]')) === 'That download is no longer running.', { what: 'not_running message' });
    state.jobs = [{ id: 'j1', repo: 'synth/r', filename: 'One.gguf', status: 'paused', bytes: 10e9, downloaded: 3e9, pct: 30 }];
    await d.act(async () => { notifyDownloadsChanged(); });
    await d.waitFor(() => d.q('[data-tray-job="j1"][data-job-status="paused"]') && !d.q('[data-tray-failure]'), { what: 'not_running clears on paused' });

    // #3: press Go on downloading, answered by another device (next list says error): button unlocks immediately!
    state.onResume = () => {
      state.jobs = [{ id: 'j1', repo: 'synth/r', filename: 'One.gguf', status: 'error', error: 'RemoteProtocolError: peer closed', bytes: 10e9, downloaded: 3e9, pct: 30 }];
      return { ok: true, status: 'queued' };
    };
    await d.click(d.q('[data-tray-job="j1"] [data-tray-toggle-job]'));
    await d.waitFor(() => d.q('[data-tray-job="j1"][data-job-status="error"]'));
    await d.waitFor(() => !d.q('[data-tray-job="j1"] [data-tray-toggle-job]').getAttribute('aria-disabled'), { what: 'button unlocks after first list even when desired state never came' });
    assert.equal(textOf(d.q('[data-tray-job="j1"] [data-tray-announce]')), 'Stopped');
  });
});
