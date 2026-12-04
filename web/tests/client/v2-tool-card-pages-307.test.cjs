'use strict';
// web#307: an opened web search card lists the pages it found as links a phone can open; the raw text is one tap away. Other tools stay raw.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const SEARCH = '[compacted: long values shortened.] ' + JSON.stringify({ query: 'node lts', results: [
  { url: 'https://www.herodevs.com/blog-posts/node-eol', title: 'Node.js EOL dates', content: 'Node.js 26 is the Active LTS line.' },
  { url: 'https://nodejs.org/en/about/previous-releases', title: 'Previous releases', content: 'Release schedule' },
] });

async function openCard(d, calls) {
  const { ToolCalls } = await d.ssr('/src/v2/surfaces/Chat.tsx');
  await d.mount(d.React.createElement(ToolCalls, { calls }));
  await d.click(d.q('ul[aria-label="Tools used"] button'));
  await d.waitFor(() => d.q('ul[aria-label="Tools used"] pre'), { what: 'the opened card' });
}

test('web#307: a search result reads as page links (new tab, no opener), with the raw text behind a toggle', async () => {
  await withDom(server, { role: 'member' }, async (d) => {
    await openCard(d, [{ name: 'tavily_search', args: '{"query":"node lts"}', result: SEARCH, status: 'done', public: true }]);
    const links = d.qa('a[data-tool-page]');
    assert.equal(links.length, 2, 'one link per page found');
    assert.deepEqual(links.map((a) => a.getAttribute('href')), ['https://www.herodevs.com/blog-posts/node-eol', 'https://nodejs.org/en/about/previous-releases']);
    assert.equal(links.every((a) => a.getAttribute('target') === '_blank' && a.getAttribute('rel') === 'noopener noreferrer'), true);
    assert.match(links[0].textContent, /Node\.js EOL dates/);
    assert.match(links[0].textContent, /herodevs\.com/);
    assert.equal(d.qa('ul[aria-label="Tools used"] pre').length, 1, 'only the arguments are shown raw until asked');
    const toggle = d.byText('button', 'Show the raw result');
    assert.ok(toggle, 'a way to the raw result');
    await d.click(toggle);
    assert.equal(d.qa('ul[aria-label="Tools used"] pre').length, 2, 'the raw result after the toggle');
    assert.ok(d.byText('button', 'Hide the raw result'));
  });
});

test('web#307: another tool result stays raw text, with no page links', async () => {
  await withDom(server, { role: 'member' }, async (d) => {
    await openCard(d, [{ name: 'diary_read_month', args: '{"month":"2026-11"}', result: 'Entries: https://example.test/not-a-search', status: 'done' }]);
    assert.equal(d.qa('a[data-tool-page]').length, 0);
    assert.equal(d.qa('ul[aria-label="Tools used"] pre').length, 2, 'arguments and result, raw');
  });
});
