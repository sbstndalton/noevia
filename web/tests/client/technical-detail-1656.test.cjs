'use strict';
// #1656: two notes still named an operator environment variable to everyone. The account-step warning named
// ADDITIONAL_TRUSTED_ORIGINS (SetupWizard) and the Browser panel's offline note named CODE_EGRESS_PORT. The plain
// words are for everyone, in every interface locale; the variable name renders only through
// <TechnicalDetail isAdmin={...} />, so an administrator sees it and a member does not. Synthetic data only.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { catalogue, LOCALES } = require('./i18n-catalogue.cjs');

const ROOT = path.join(__dirname, '../..');
const read = (rel) => fs.readFileSync(path.join(ROOT, rel), 'utf8');
const ENV_LIKE = /\b[A-Z][A-Z0-9]*_[A-Z0-9_]+\b/;

async function withServer(fn) {
  const { createServer } = require('./vite-ssr-server.cjs');
  const server = await createServer({ configFile: false, root: ROOT, server: { middlewareMode: true }, appType: 'custom', plugins: [(await import('@vitejs/plugin-react')).default()] });
  global.window = { matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }), addEventListener() {}, removeEventListener() {} };
  global.document = { documentElement: { dataset: {}, lang: '' } };
  global.localStorage = { getItem: () => null, setItem() {}, removeItem() {} };
  Object.defineProperty(global, 'navigator', { value: { language: 'en-GB', languages: ['en-GB'] }, configurable: true, writable: true });
  try {
    return await fn(server);
  } finally {
    delete global.window; delete global.document; delete global.localStorage; delete global.navigator;
    await server.close();
  }
}

test('#1656 every interface locale has both plain notes, with no placeholder and no environment variable name', () => {
  const keys = ['wizard.originPrivateLan', 'browser.egressUnavailable'];
  for (const locale of LOCALES) {
    const dict = catalogue(locale);
    for (const key of keys) {
      const text = dict[key];
      assert.ok(typeof text === 'string' && text.trim(), `${locale} has ${key}`);
      assert.doesNotMatch(text, ENV_LIKE, `${locale} ${key} names no environment variable`);
      assert.doesNotMatch(text, /\{\w+\}/, `${locale} ${key} has no placeholder to fill`);
    }
  }
  const en = catalogue('en-GB');
  assert.equal(en['browser.egressUnavailable'], 'The network proxy is not available, so a browser task cannot open right now. It may only be restarting; if it stays unavailable, an administrator sets it up in the server configuration.');
  assert.match(en['wizard.originPrivateLan'], /^This address only works on your local network\./);
});
