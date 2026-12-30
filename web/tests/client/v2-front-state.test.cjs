'use strict';
// Under which names of the next front end's header her state stands ("Here", "Locked"): her own pages, and no other address the app knows. It opens the whole shell once for each, and so
// has a file of its own. Made-up servers; no network.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });
const { app, BOTH } = require('./v2-front-app.cjs')(() => server);

const HERS = ['#/agents', '#/agents/our-tasks', '#/agents/our-tasks/t1', '#/agents/more/made'];
const said = async (hash, open = true) => { let of; await app({ hash, flags: { ...BOTH }, open }, async (d) => { await d.settle(400); of = d.qa('main [data-next-her]').map((e) => e.dataset.nextHer).filter((id) => id.startsWith('next.')); }); return of; };

test('what she is doing stands under her own pages, and "Locked" under each that is covered, her screen too', async () => {
  for (const hash of HERS) assert.equal((await said(hash)).length, 1, hash);
  for (const hash of [...HERS, '#/workspace/novie-computer']) assert.deepEqual(await said(hash, false), ['next.her.locked'], `${hash}, locked`);
});

test('nowhere else does it read as if she were there: not in Settings, in a channel, or under any other address', async () => {
  // Every surface the app knows, so a new one is asked about too, and what stands below her address without being hers.
  const { SURFACES } = await server.ssrLoadModule('/src/v2/shell/routes.ts'), { MENU_PAGES } = await server.ssrLoadModule('/src/v2/next/menu/pages.ts');
  const OTHERS = [...SURFACES.filter((x) => x !== 'agents').map((x) => `#/${x}`), '#/settings/general', '#/agents/channels/ops', '#/agents/channels', '#/agents/tasks', '#/agents/tasks/r1', ...MENU_PAGES.filter((x) => x !== 'made').map((x) => `#/agents/more/${x}`), '#/agents/more/code'];
  for (const hash of OTHERS) assert.deepEqual(await said(hash), [], hash);
});
