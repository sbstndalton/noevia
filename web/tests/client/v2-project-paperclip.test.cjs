'use strict';
// The paperclip of a project page, before its later part (ProjectUploadStrip) has been fetched. Only that part is held back here, by the server that hands out the modules.
const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const { withDom } = require('./v2-dom-harness.cjs');
const { createServer } = require('./vite-ssr-server.cjs');

const project = (id) => ({ id, name: `Made-up ${id}`, goal: '', instructions: '', memories: [], files: [], chats: [], routing: 'auto' });

async function late(fn) {
  let open; const held = new Promise((r) => { open = r; }); let asked = 0;
  const server = await createServer({ configFile: false, root: path.join(__dirname, '..', '..'), server: { middlewareMode: true }, appType: 'custom',
    plugins: [(await import('@vitejs/plugin-react')).default(), { name: 'the-later-part', async load(id) { if (id.replace(/\\/g, '/').endsWith('/surfaces/ProjectFiles.tsx')) { asked += 1; await held; } return null; } }] });
  const uploads = [], xhr = global.XMLHttpRequest, gate = { wait: null, bad: new Set() }; // `wait`: until then no upload comes to its end; `bad`: these fail
  global.XMLHttpRequest = class { upload = {}; open(_method, url) { this.url = url; } setRequestHeader() {} getResponseHeader() { return null; }
    send(text) { uploads.push([/projects\/([^/]+)\/upload/.exec(this.url)[1], JSON.parse(text).name]); void Promise.resolve(gate.wait).then(() => setTimeout(() => { const no = gate.bad.has(JSON.parse(text).name); this.status = no ? 400 : 200; this.responseText = no ? '{"error":"Made-up trouble."}' : '{"poll":"/api/jobs/j1"}'; this.onload(); }, 5)); } };
  try {
    await withDom(server, { hash: '#/projects/p1', handler: (rel) => {
      if (rel === '/api/workspace') return { projects: [project('p1'), project('p2')], freeChats: [] };
      if (rel.startsWith('/api/jobs/')) return { done: true, status: 200, body: { name: 'x', path: 'x', bytes: 4, attachment: { state: 'extracted', group: 'Text' } } };
      return undefined;
    } }, async (d) => {
      const { Composer } = await d.ssr('/src/v2/components/Composer.tsx'), { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
      const show = (id) => d.mount(d.React.createElement(WorkspaceProvider, null, d.React.createElement(Composer, { project: project(id), showModel: false })));
      const field = () => d.q('.composer input[type=file]');
      const choose = (...names) => d.act(async () => { const f = field(); Object.defineProperty(f, 'files', { value: names.map((n) => new d.w.File(['soup'], n, { type: 'text/plain' })), configurable: true }); f.dispatchEvent(new d.w.Event('change', { bubbles: true })); });
      await show('p1'); await d.settle(200); assert.equal(asked, 1, 'the later part is held back'); assert.ok(d.q('.composer textarea'), 'and only that part: the box is there');
      await fn({ ...d, show, field, choose, uploads, gate, comes: async () => { open(); } });
    });
  } finally { open(); global.XMLHttpRequest = xhr; await server.close(); }
}

test('pressed at once: the picker opens within the press, before the later part is there', async () => {
  await late(async (d) => {
    let opened = 0; d.field().addEventListener('click', () => { opened += 1; });
    await d.act(async () => { d.q('button[data-control="attach"]').click(); assert.equal(opened, 1, 'NO PICKER WITHIN THE PRESS'); });
    await d.comes(); await d.settle(400); assert.equal(opened, 1, 'and none comes later by itself');
  });
});

test('files chosen before the later part is there: kept, said to be on their way, and taken once, for the project they were meant for', async () => {
  await late(async (d) => {
    await d.choose('soup.txt'); await d.choose('bread.txt', 'salt.txt'); assert.ok(d.q('.composer [data-lazy-loading]'), 'he sees that something is coming'); assert.deepEqual(d.uploads, []);
    await d.show('p2'); await d.settle(50); assert.equal(d.q('.composer [data-lazy-loading]'), null, 'the other project has nothing on its way'); await d.choose('nails.txt');
    await d.comes(); await d.waitFor(() => d.uploads.some(([to]) => to === 'p2'), { what: 'the files of the second project' }); await d.settle(200);
    assert.deepEqual(d.uploads, [['p2', 'nails.txt']], 'A FILE GOES INTO ANOTHER PROJECT');
    await d.show('p1'); await d.waitFor(() => d.uploads.length === 4, { what: 'THE FILES CHOSEN BEFORE ARE LOST' }); await d.settle(300);
    assert.deepEqual(d.uploads.slice(1).sort(), [['p1', 'bread.txt'], ['p1', 'salt.txt'], ['p1', 'soup.txt']], 'each of them once');
    await d.choose('later.txt'); await d.waitFor(() => d.uploads.length === 5); await d.settle(200); assert.deepEqual(d.uploads.slice(4), [['p1', 'later.txt']], 'A FILE IS TAKEN TWICE');
  });
});

test('chosen while another upload runs: it waits its turn and is taken once, also when he has gone to another project meanwhile', async () => {
  await late(async (d) => {
    await d.comes(); await d.settle(300); const names = () => d.uploads.map((x) => x.join('/'));
    let go; const hold = () => { d.gate.wait = new Promise((r) => { go = () => { d.gate.wait = null; r(); }; }); };
    hold(); await d.choose('first.txt'); await d.waitFor(() => d.uploads.length === 1); await d.choose('second.txt'); await d.choose('third.txt'); await d.settle(100);
    assert.deepEqual(names(), ['p1/first.txt'], 'one after another'); go();
    await d.waitFor(() => d.uploads.length === 3, { what: 'A FILE CHOSEN DURING AN UPLOAD IS DROPPED WITHOUT A WORD' }); await d.settle(200); assert.deepEqual(names(), ['p1/first.txt', 'p1/second.txt', 'p1/third.txt']);
    hold(); await d.choose('fourth.txt'); await d.waitFor(() => d.uploads.length === 4); await d.choose('fifth.txt'); await d.show('p2'); await d.choose('nails.txt'); await d.settle(100); assert.equal(d.uploads.length, 4); go();
    await d.waitFor(() => d.uploads.length === 5); await d.settle(200); assert.deepEqual(names().slice(4), ['p2/nails.txt'], 'A FILE GOES INTO ANOTHER PROJECT');
    await d.show('p1'); await d.waitFor(() => d.uploads.length === 6); await d.settle(200); assert.deepEqual(names().slice(5), ['p1/fifth.txt'], 'and the one for the first is still there');
  });
});

test('an upload failed and the next one starts: what went wrong stays to be read, once, until he tries that file again, dismisses it, or uploads into another project', async () => {
  await late(async (d) => {
    await d.comes(); await d.settle(300);
    const failed = () => d.qa('.composer [role=group] [role=alert]').map((e) => `${e.parentElement.querySelector('.truncate').textContent}: ${e.textContent}`);
    const rows = () => d.qa('.composer [role=group] .truncate').map((e) => e.textContent), up = (n) => d.waitFor(() => d.uploads.length === n && d.byText('button', 'Dismiss'), { what: `${n} uploads at their end` });
    let go; d.gate.bad.add('bad.txt').add('worse.txt'); d.gate.wait = new Promise((r) => { go = () => { d.gate.wait = null; r(); }; });
    await d.choose('bad.txt'); await d.waitFor(() => d.uploads.length === 1); await d.choose('second.txt'); await d.settle(50); go(); await up(2); await d.settle(100);
    assert.deepEqual(rows(), ['bad.txt', 'second.txt'], 'THE MESSAGE OF A FAILED UPLOAD IS WIPED BY THE NEXT ONE'); const [said] = failed(); assert.match(said, /^bad\.txt: ./); assert.equal(failed().length, 1);
    await d.choose('bad.txt'); await up(3); await d.settle(100); assert.deepEqual([rows(), failed()], [['bad.txt'], [said]], 'failed again: said once, and what went well is gone');
    await d.choose('worse.txt'); await up(4); await d.settle(100); assert.deepEqual(rows(), ['bad.txt', 'worse.txt']);
    d.gate.bad.delete('bad.txt'); await d.choose('bad.txt'); await up(5); await d.settle(100); assert.deepEqual([rows(), failed().length], [['worse.txt', 'bad.txt'], 1], 'tried again, and it went well');
    await d.click(d.byText('button', 'Dismiss')); assert.deepEqual(rows(), []); await d.choose('third.txt'); await up(6); await d.settle(100); assert.deepEqual(rows(), ['third.txt'], 'dismissed is dismissed');
    await d.choose('worse.txt'); await up(7); await d.settle(100); assert.equal(failed().length, 1);
    await d.show('p2'); await d.choose('nails.txt'); await up(8); await d.settle(100); assert.deepEqual(rows(), ['nails.txt'], 'A FAILURE OF ANOTHER PROJECT STANDS HERE');
  });
});
