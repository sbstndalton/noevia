'use strict';
// noevia-web#210: every signed-in page probed GET /api/agents/summary, which 404s where Agents is off and logs a console error.
// The server now says first (`agents` in /api/features): with the flag off or absent nothing is probed and Agents stays hidden;
// with it on, the one probe still decides for this account.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const features = (flags) => ({ flags, features: [] });

async function run(flags) {
  const handler = (rel) => {
    if (rel === '/api/features') return flags === undefined ? undefined : features(flags);
    if (rel === '/api/agents/summary') return { agents: [] };
    return undefined;
  };
  return withDom(server, { handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const { AgentsAvailabilityProvider, useAgentsAvailable, useAgentsProbeSettled } = await d.ssr('/src/v2/data/agents-availability.tsx');
    const E = d.React.createElement;
    const Show = () => E('p', { id: 'out' }, `${useAgentsAvailable()}/${useAgentsProbeSettled()}`);
    await d.mount(E(AgentsAvailabilityProvider, null, E(Show)));
    await d.settle(400);
    return { out: d.q('#out').textContent, probes: d.requests.filter((r) => r.url === '/api/agents/summary').length };
  });
}

test('#210 the agents flag off: no probe, Agents hidden and settled', async () => {
  const r = await run({ agents: false });
  assert.equal(r.probes, 0);
  assert.equal(r.out, 'false/true');
});

test('#210 an old server without the flag: no probe either (safe default off)', async () => {
  const r = await run({});
  assert.equal(r.probes, 0);
  assert.equal(r.out, 'false/true');
});

test('#210 the agents flag on: one probe decides for this account', async () => {
  const r = await run({ agents: true });
  assert.ok(r.probes >= 1);
  assert.equal(r.out, 'true/true');
});
