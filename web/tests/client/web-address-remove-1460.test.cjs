const srcPath = require('./src-path.cjs');
// #1460 (web half): Settings → Web address lists each earlier address with its own Remove control. Removing
// one asks first (the confirm says passkeys made at that address stop working there), then calls the core
// endpoint core implements (draft b21, server/routes/web-address.cjs): POST /api/admin/web-address/remove with { origin }, answered
// with the same view as GET (current, source, previous, rpId) or { error }. The settings-row fetch happens in
// an effect, so the list itself is checked by source contract (the click path is a browser check, unverified).
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const SRC = path.join(__dirname, '../../src');
const read = (f) => fs.readFileSync(srcPath(f), 'utf8');

test('every settings catalogue carries the six remove strings', () => {
  for (const file of ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR']) {
    const src = read(`i18n/settings/${file}.ts`);
    for (const key of ['webAddress.remove', 'webAddress.removeNamed', 'webAddress.removeWarn', 'webAddress.removeConfirm', 'webAddress.removeKeep', 'webAddress.removeError']) {
      assert.match(src, new RegExp(`'${key.replace(/\./g, '\\.')}'`), `${file} ${key}`);
    }
  }
});
