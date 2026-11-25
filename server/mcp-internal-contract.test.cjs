'use strict';
// noevia#3207: the in-app tool definitions' drift guard, ALWAYS run (no other checkout, no environment switch).
//
// The Rust front serves noevia's own MCP tools from a recorded copy of THESE definitions (noevia-rs
// bins/noevia-server/src/mcp_internal_tools.v1.json, recorded by tools/gen-mcp-internal-catalogue.cjs, and its
// tests/fixtures/mcp-internal-catalogue.v1.json) when NOEVIA_RUST_MCP_INTERNAL=1. Its drift test only runs with a core checkout
// named by NOEVIA_MCP_INTERNAL_ORACLE_CORE, so a change here could reach a release unmirrored. This test pins the same four
// tools/list constructions in a snapshot checked in beside core: change a definition and it fails until the snapshot is
// re-recorded AND noevia-rs has the same change (contract copy + fixture, via the generator), reviewed together.
//
// Snapshot: tests/fixtures/mcp-internal-catalogue.v1.json { lists } = core's catalogueOf(createInternalTools(ports)) for the four
// constructions the listener makes (Diary write on/off x storage tools on/off), recorded with fake ports only.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { catalogueOf } = require('./mcp-internal.cjs');
const { createInternalTools } = require('./mcp-internal-tools.cjs');

const SNAPSHOT = path.join(__dirname, '..', 'tests', 'fixtures', 'mcp-internal-catalogue.v1.json');
const never = () => { throw new Error('not called'); };
const ports = (diaryWrite, storage) => ({
  cap: 8000, getProject: never, diary: never, readProjectFile: never, ragAvailable: never, search: never, writeTextFile: never,
  storageAccount: () => null, storageTools: storage, ...(diaryWrite ? { diaryAppend: never } : {}),
});
const CONSTRUCTIONS = [['diaryWrite+storage', true, true], ['diaryWrite', true, false], ['storage', false, true], ['plain', false, false]];
const HOW = 're-record: node <noevia-rs>/tools/gen-mcp-internal-catalogue.cjs <this checkout> <rs>/bins/noevia-server/src/mcp_internal_tools.v1.json <rs>/bins/noevia-server/tests/fixtures/mcp-internal-catalogue.v1.json, copy its "lists" into tests/fixtures/mcp-internal-catalogue.v1.json here, and land the noevia-rs side with the core change';

test('the in-app tool definitions are the checked-in snapshot the Rust front serves from', () => {
  const snap = JSON.parse(fs.readFileSync(SNAPSHOT, 'utf8'));
  assert.deepEqual(Object.keys(snap.lists), CONSTRUCTIONS.map(([label]) => label));
  for (const [label, d, s] of CONSTRUCTIONS) {
    assert.deepEqual(catalogueOf(createInternalTools(ports(d, s))), snap.lists[label], `${label}: core's tools/list changed; ${HOW}`);
  }
});

test('the snapshot holds the sixteen tools, the write set, and the filters the front reproduces', () => {
  const snap = JSON.parse(fs.readFileSync(SNAPSHOT, 'utf8'));
  const all = snap.lists['diaryWrite+storage'];
  const names = all.map((t) => t.name);
  assert.equal(names.length, 16);
  assert.equal(new Set(names).size, 16);
  assert.deepEqual(names.filter((n) => all.find((t) => t.name === n).annotations?.readOnlyHint !== true).sort(), [
    'diary_append', 'project_append_file', 'project_create_file', 'project_replace_text',
    'storage_create_folder', 'storage_delete_file', 'storage_write_file',
  ], 'the write tools (every other tool is read-only)');
  const without = (lists, drop) => lists.filter((t) => !drop.includes(t.name));
  const storageTools = names.filter((n) => n.startsWith('storage_'));
  assert.equal(storageTools.length, 6);
  assert.deepEqual(snap.lists.diaryWrite, without(all, storageTools));
  assert.deepEqual(snap.lists.storage, without(all, ['diary_append']));
  assert.deepEqual(snap.lists.plain, without(all, [...storageTools, 'diary_append']));
});
