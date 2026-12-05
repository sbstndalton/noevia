// #1537: the Local badge said "sensitivity check is unavailable (http-503)" in the browser's plain tooltip.
// The tooltip is now one plain sentence in the app's styled tooltip (data-tip), and the HTTP code is kept
// only as a data attribute for support.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const ROOT = path.resolve(__dirname, '../..');

async function withSsr(run) {
  const { createServer } = require('./vite-ssr-server.cjs');
  const server = await createServer({
    configFile: false,
    root: ROOT,
    server: { middlewareMode: true },
    appType: 'custom',
    plugins: [(await import('@vitejs/plugin-react')).default()],
  });
  global.window = { matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }), addEventListener() {}, removeEventListener() {} };
  global.document = { documentElement: { dataset: {} } };
  global.localStorage = { getItem: () => null, setItem() {}, removeItem() {} };
  global.navigator = { language: 'en-GB', languages: ['en-GB'], clipboard: { writeText: () => Promise.resolve() } };
  try {
    await run(server);
  } finally {
    delete global.window; delete global.document; delete global.localStorage; delete global.navigator;
    await server.close();
  }
}

test('#1537 the check-unavailable copy has no {detail} placeholder left in any locale', () => {
  const dir = path.join(ROOT, 'src/shared/i18n');
  for (const file of fs.readdirSync(dir).filter((f) => f.endsWith('.ts'))) {
    const src = fs.readFileSync(path.join(dir, file), 'utf8');
    const line = /'chat\.routing\.reason\.checkUnavailable': "([^"]*)"/.exec(src);
    if (!line) continue;
    assert.doesNotMatch(line[1], /\{detail\}/, `${file} still interpolates the code`);
  }
});
