'use strict';
// #1580 review: the plain main text stays for everyone, but an administrator can still see the operator's
// technical name (an environment variable) for a setting. Members must never see one. The names are
// rendered only through <TechnicalDetail isAdmin={...} name="..."/>, and each place that renders it takes
// the role from the signed-in profile (or from its parent, which already gates on it). Synthetic data only.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { catalogue, LOCALES } = require('./i18n-catalogue.cjs');

const ROOT = path.join(__dirname, '../..');
const read = (rel) => fs.readFileSync(path.join(ROOT, rel), 'utf8');
const ENV_NAMES = ['CODE_HARNESS_ENDPOINT', 'CODE_REPOS', 'GOOGLE_OAUTH_CLIENT_ID', 'MCP_SERVERS'];
const SURFACES = [
  'src/components/features/FeatureSettings.tsx',
  'src/components/connectors/ConnectorsSettings.tsx',
  'src/components/McpStatus.tsx',
  'src/components/code/CodePanel.tsx',
  'src/components/features/DecisionServiceSettings.tsx',
];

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

test('#1580 every interface locale has the administrator line, with exactly one {name} placeholder', () => {
  for (const locale of LOCALES) {
    const text = catalogue(locale)['common.technicalDetail'];
    assert.ok(typeof text === 'string' && text.trim(), `${locale} has common.technicalDetail`);
    assert.deepEqual(text.match(/\{\w+\}/g), ['{name}'], `${locale} keeps the {name} placeholder`);
  }
  assert.equal(catalogue('en-GB')['common.technicalDetail'], 'Technical detail: {name}');
});
