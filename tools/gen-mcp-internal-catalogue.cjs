'use strict';
// noevia#2987: records core's in-app MCP tool catalogue (server/mcp-internal.cjs catalogueOf over
// server/mcp-internal-tools.cjs createInternalTools) for the front's own listener (bins/noevia-server/src
// mcp_internal_server.rs). Writes two files:
//   <src-out>      the full list (Diary write and storage tools on), in core's order: the front's contract copy
//   <fixture-out>  the tools/list answer core's listener gives in each of the four constructions, with the core head
// Only fake ports are passed (nothing is read, no account, no network).
//
//   node tools/gen-mcp-internal-catalogue.cjs <core-checkout> <src-out.json> <fixture-out.json> [<expected-ref>]
const fs = require('node:fs');
const path = require('node:path');
const { execFileSync } = require('node:child_process');

const [core, srcOut, fixtureOut, expected] = process.argv.slice(2);
const die = (why) => { process.stderr.write(`mcp-internal catalogue: ${why}\n`); process.exit(2); };
if (!core || !srcOut || !fixtureOut) die('usage: node gen-mcp-internal-catalogue.cjs <core-checkout> <src-out.json> <fixture-out.json> [<expected-ref>]');
const server = path.join(path.resolve(core), 'server');
for (const m of ['mcp-internal.cjs', 'mcp-internal-tools.cjs']) if (!fs.existsSync(path.join(server, m))) die(`no server/${m} in ${server}`);
let coreRef = expected || '';
if (fs.existsSync(path.join(path.resolve(core), '.git'))) {
  coreRef = execFileSync('git', ['-C', path.resolve(core), 'rev-parse', 'HEAD'], { encoding: 'utf8' }).trim();
  if (expected && coreRef !== expected) die(`the core checkout is at ${coreRef}, not ${expected}`);
}
if (!/^[0-9a-f]{40}$/.test(coreRef)) die('name the core commit as <expected-ref> (no .git)');
const { catalogueOf } = require(path.join(server, 'mcp-internal.cjs'));
const { createInternalTools } = require(path.join(server, 'mcp-internal-tools.cjs'));
const never = () => { throw new Error('not called'); };
const ports = (diaryWrite, storage) => ({
  cap: 8000, getProject: never, diary: never, readProjectFile: never, ragAvailable: never, search: never, writeTextFile: never,
  storageAccount: () => null, storageTools: storage, ...(diaryWrite ? { diaryAppend: never } : {}),
});
const lists = {};
for (const [label, d, s] of [['diaryWrite+storage', true, true], ['diaryWrite', true, false], ['storage', false, true], ['plain', false, false]]) {
  lists[label] = catalogueOf(createInternalTools(ports(d, s)));
}
fs.writeFileSync(srcOut, `${JSON.stringify(lists['diaryWrite+storage'], null, 2)}\n`);
fs.writeFileSync(fixtureOut, `${JSON.stringify({ coreRef, lists }, null, 2)}\n`);
process.stdout.write(`recorded ${lists['diaryWrite+storage'].length} tools at core ${coreRef}\n`);
