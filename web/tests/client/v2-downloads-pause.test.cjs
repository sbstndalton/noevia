// Client tests for model download pause, resume, truthful kept bytes, changed-file restart,
// older manager without pause capability, and > 1 GB cancel confirmation.
'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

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
      return { ok: true };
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

test('tray shows Pause, Paused state, connection-lost kept state, file-changed Start over, and confirms Cancel only over 1 GB', async () => {
  const state = {
    jobs: [
      { id: 'jrun', repo: 'synth/r', filename: 'Run.gguf', status: 'downloading', bytes: 14.2e9, downloaded: 0.5e9, pct: 3.5 },
      { id: 'jpause', repo: 'synth/r', filename: 'Paused.gguf', status: 'paused', bytes: 14.2e9, downloaded: 6.1e9, pct: 43 },
      { id: 'jlost', repo: 'synth/r', filename: 'Lost.gguf', status: 'error', error: 'RemoteProtocolError: peer closed connection', bytes: 14.2e9, downloaded: 4.5e9, pct: 31.7 },
      { id: 'jchg', repo: 'synth/r', filename: 'Changed.gguf', status: 'error', error: 'FileChanged: The file changed at the publisher.', changed: true, bytes: 14.2e9, downloaded: 2.0e9, pct: 14 },
    ],
  };
  await withDom(server, { role: 'admin', hash: '#/chat', handler: makeHandler(state) }, async (d) => {
    const { DownloadsTray } = await d.ssr('/src/v2/components/DownloadsTray.tsx');
    await d.mount(d.React.createElement(DownloadsTray));
    await d.waitFor(() => d.q('[data-tray-toggle]'));
    assert.equal(textOf(d.q('[data-tray-toggle]')), 'Downloads · 1 running · 1 paused');
    await d.click(d.q('[data-tray-toggle]'));
    await d.waitFor(() => d.q('[data-tray-job="jchg"]'));

    // Exact wording checks.
    assert.equal(textOf(d.q('[data-tray-job="jpause"] [data-tray-bytes]')), 'Paused, 6.1 of 14.2 GB are here');
    assert.match(textOf(d.q('[data-tray-job="jlost"] [data-tray-bytes]')), /The connection was lost\. 4\.5 of 14\.2 GB are here and stay here\./);
    assert.match(textOf(d.q('[data-tray-job="jchg"] [data-tray-bytes]')), /file changed at the publisher/i);
    assert.equal(textOf(d.q('[data-tray-job="jchg"] [data-tray-resume]')), 'Start over');
    assert.equal(textOf(d.q('[data-tray-job="jpause"] [data-tray-resume]')), 'Go on downloading');
    assert.equal(textOf(d.q('[data-tray-job="jrun"] [data-tray-pause]')), 'Pause');

    // Pause active job.
    await d.click(d.q('[data-tray-job="jrun"] [data-tray-pause]'));
    await d.waitFor(() => posts(d, /\/jrun\/pause$/).length === 1, { what: 'pause POST' });

    // Resume paused job sends empty body (restart not requested).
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

    // Cancel > 1 GB (jpause is 6.1 GB) asks once before deleting!
    await d.click(d.q('[data-tray-job="jpause"] [data-tray-cancel]'));
    await d.waitFor(() => d.q('[data-tray-cancel-dialog]'), { what: 'cancel confirm dialog over 1 GB' });
    assert.equal(posts(d, /\/jpause\/cancel$/).length, 0, 'nothing deleted before confirm');
    await d.click(d.q('[data-tray-cancel-confirm]'));
    await d.waitFor(() => posts(d, /\/jpause\/cancel$/).length === 1, { what: 'confirmed cancel' });
  });
});

test('downloadErrorKey classifies FileChanged and RangesIgnored cleanly', async () => {
  await withDom(server, { role: 'admin', hash: '#/chat', handler: makeHandler({ jobs: [] }) }, async (d) => {
    const { downloadErrorKey } = await d.ssr('/src/v2/data/download-errors.ts');
    assert.equal(downloadErrorKey('FileChanged: The file changed at the publisher.'), 'ai.dl.errChanged');
    assert.equal(downloadErrorKey('RangesIgnored: The publisher does not allow continuing from where it stopped.'), 'ai.dl.errRangesIgnored');
  });
});
