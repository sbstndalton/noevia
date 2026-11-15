'use strict';
// Test-only Node oracle for the front's auto-roles snapshot state (council p22, src/auto_roles_state.rs). For every
// case of tests/fixtures/auto-roles-state-cases.json it runs core's own rust-auto-roles.cjs `autoRolesState` over
// core's own chat-machines.cjs `createChatMachines`, wired as core server/index.cjs wires them for the publisher
// (`servedCatalogue`, `remoteRoles`, `machineModels`), with the native registry's `chatTarget` answers scripted by
// the case (inference-machines.cjs is `native: true`). Nothing is fetched and no model runs.
//
//   node bins/noevia-server/tests/auto-roles-state-oracle.cjs <core-checkout> <cases.json>
//
// Writes { core: <rust-auto-roles.cjs sha256>, results: [{ name, state } | { name, threw }] } to stdout, where
// `state` is JSON.stringify of what core would publish (without the snapshot envelope) and `threw` the code of
// the error core's build threw (null: none). tests/auto_roles_state.rs compares each with the front's state.
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');

const [core, casesFile] = process.argv.slice(2);
if (!core || !casesFile) throw new Error('Usage: node auto-roles-state-oracle.cjs <core-checkout> <cases.json>');
const server = path.join(path.resolve(core), 'server');
const { autoRolesState } = require(path.join(server, 'rust-auto-roles.cjs'));
const { createChatMachines } = require(path.join(server, 'chat-machines.cjs'));
const { cases } = JSON.parse(fs.readFileSync(casesFile, 'utf8'));

function machinesFor(targets) {
  return {
    native: true,
    chatTarget(role) {
      const answer = Object.hasOwn(targets, role) ? targets[role] : undefined;
      if (answer === undefined) return null;
      if (Object.hasOwn(answer, 'throw')) {
        const err = new Error('synthetic registry refusal');
        if (answer.throw !== null) err.code = answer.throw;
        throw err;
      }
      return answer.target;
    },
    beginTurn: () => () => {},
  };
}

(async () => {
  const results = [];
  for (const c of cases) {
    const chatMachines = createChatMachines({ machines: machinesFor(c.targets || {}) });
    try {
      const state = await autoRolesState({
        servedCatalogue: async () => c.catalogue,
        remoteRoles: () => chatMachines.remoteRoles(),
        machineModels: () => chatMachines.machineModels(),
      });
      results.push({ name: c.name, state: JSON.stringify(state) });
    } catch (err) {
      results.push({ name: c.name, threw: err?.code ?? null });
    }
  }
  const source = fs.readFileSync(path.join(server, 'rust-auto-roles.cjs'));
  process.stdout.write(JSON.stringify({ core: crypto.createHash('sha256').update(source).digest('hex'), results }));
})().catch((err) => { console.error(err); process.exit(1); });
