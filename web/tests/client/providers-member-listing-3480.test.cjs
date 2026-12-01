// noevia#3480: a member's GET /api/providers hides the engine's and shared rows' addresses.
// The web runs every listing through parseProviders, which throws unless each row has a string
// baseUrl, so a row without the key would make Integrations -> AI services fail to load for every
// member. This test feeds the real parser the listing the Rust handler produced (the golden file
// is written by rs/bins/noevia-server/tests/providers.rs with NOEVIA_WRITE_GOLDEN=1, never by hand).
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');

const golden = path.join(__dirname, '../../../rs/bins/noevia-server/tests/fixtures/member-providers-3480.json');
const inMonorepo = fs.existsSync(path.join(__dirname, '../../../rs/bins/noevia-server'));

const exportsObject = {};
vm.runInNewContext(
  ts.transpileModule(fs.readFileSync(path.join(__dirname, '../../src/settings-data.ts'), 'utf8'),
    { compilerOptions: { module: ts.ModuleKind.CommonJS } }).outputText,
  { exports: exportsObject });
const { parseProviders } = exportsObject;

test('the member listing from the Rust handler loads through parseProviders', { skip: !inMonorepo && 'rs/ is not next to web/' }, () => {
  const listing = JSON.parse(fs.readFileSync(golden, 'utf8'));
  const parsed = parseProviders(listing);
  const byId = Object.fromEntries(parsed.providers.map(p => [p.id, p]));
  // The engine row and the shared row stay in the list, with an empty address.
  assert.equal(byId.default.baseUrl, '');
  assert.equal(byId.team.baseUrl, '');
  // The member's own row keeps its address.
  assert.equal(byId.theirs.baseUrl, 'http://127.0.0.1:6');
  // No internal address is anywhere in the member's answer.
  assert.doesNotMatch(JSON.stringify(listing), /10\.0\.0\.5|127\.0\.0\.1:9/);
});

test('a listing row without baseUrl is still a load failure (the parser contract this relies on)', () => {
  assert.throws(() => parseProviders({ providers: [{ id: 'default', label: 'x' }] }));
});
