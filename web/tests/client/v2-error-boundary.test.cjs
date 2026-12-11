'use strict';
// Review B6: a screen that throws while rendering shows a short sentence in the person's language and a Reload button, never a blank page and never
// the error text. jsdom through Vite SSR; not a real browser.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const Boom = () => { throw new Error('secret stack detail'); };

for (const [language, title] of [['en-GB', 'Something went wrong'], ['de-DE', 'Etwas ist schiefgelaufen']]) {
  test(`a throwing screen shows the ${language} page and no error text`, async () => {
    const quiet = console.error; console.error = () => {};
    try {
      await withDom(server, { language }, async (d) => {
        const { ErrorBoundary } = await d.ssr('/src/v2/shell/ErrorBoundary.tsx');
        await d.mount(d.React.createElement(ErrorBoundary, null, d.React.createElement(Boom)));
        await d.settle(150);
        assert.equal(d.q('[role="alert"] h1').textContent, title);
        assert.ok(d.qa('button').some((b) => /Reload|Neu laden/.test(b.textContent)));
        assert.ok(!d.text().includes('secret stack detail'));
      });
    } finally { console.error = quiet; }
  });
}

test('a screen that renders fine is left alone, and the boundary wraps the whole page', async () => {
  await withDom(server, {}, async (d) => {
    const { ErrorBoundary } = await d.ssr('/src/v2/shell/ErrorBoundary.tsx');
    await d.mount(d.React.createElement(ErrorBoundary, null, d.React.createElement('p', { id: 'fine' }, 'fine')));
    assert.ok(d.q('#fine'));
    assert.equal(d.q('[role="alert"]'), null);
  });
  assert.match(require('node:fs').readFileSync(require('node:path').join(__dirname, '../../src/v2/main.tsx'), 'utf8'), /<ErrorBoundary>[\s\S]*<SessionGate[\s\S]*<\/SessionGate>\s*<\/ErrorBoundary>/);
});
