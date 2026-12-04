'use strict';
// web#307: a web search's JSON result reads as a short list of pages with links; anything else stays raw text.
const test = require('node:test'), assert = require('node:assert/strict'), fs = require('node:fs'), path = require('node:path'), vm = require('node:vm'), ts = require('typescript');
const read = (file) => fs.readFileSync(path.join(__dirname, '../..', file), 'utf8');
const load = (file) => { const exports = {}; vm.runInNewContext(ts.transpileModule(read(file), { compilerOptions: { module: ts.ModuleKind.CommonJS } }).outputText, { exports, require, URL }); return exports; };
const { parseSearchResults, SEARCH_RESULTS_MAX } = load('src/shared/search-results.ts');
const plain = (v) => JSON.parse(JSON.stringify(v));

test('the live shape, after the server note that it shortened the result, gives title, host and a short snippet', () => {
  const live = '[compacted: empty fields removed and long values shortened; 14424 → 5143 characters.] ' + JSON.stringify({
    query: 'latest Node.js LTS',
    results: [
      { url: 'https://www.herodevs.com/blog-posts/node-js-end-of-life-dates', title: 'Node.js Versions, EOL Dates', content: '#### What is the latest Node.js LTS version?\n\nNode.js 26 is the Active LTS line.' },
      { url: 'https://nodejs.org/en/about/previous-releases', title: '', content: 'Release schedule' },
    ],
  });
  assert.deepEqual(plain(parseSearchResults(live)), [
    { url: 'https://www.herodevs.com/blog-posts/node-js-end-of-life-dates', title: 'Node.js Versions, EOL Dates', host: 'herodevs.com', snippet: 'What is the latest Node.js LTS version? Node.js 26 is the Active LTS line.' },
    { url: 'https://nodejs.org/en/about/previous-releases', title: 'nodejs.org', host: 'nodejs.org', snippet: 'Release schedule' },
  ]);
});

test('only http(s) pages, each once, at most the limit; long snippets are cut', () => {
  const results = [
    { url: 'javascript:alert(1)', title: 'bad' },
    { url: 'file:///etc/passwd', title: 'bad' },
    { url: 'not a url', title: 'bad' },
    { url: 'https://a.example/x', title: 'A', content: 'x'.repeat(400) },
    { url: 'https://a.example/x', title: 'A again' },
    ...Array.from({ length: 12 }, (_, i) => ({ url: `https://p${i}.example/`, title: `P${i}` })),
  ];
  const out = parseSearchResults(JSON.stringify({ results }));
  assert.equal(out.length, SEARCH_RESULTS_MAX);
  assert.equal(out[0].url, 'https://a.example/x');
  assert.ok(out[0].snippet.length <= 160 && out[0].snippet.endsWith('…'));
  assert.equal(out.filter((r) => r.url === 'https://a.example/x').length, 1);
});

test('anything that is not a search result stays raw (null)', () => {
  for (const raw of [undefined, '', 'Results: https://nodejs.org', '{"results": "none"}', '{"results": []}', '{"items": [{"url": "https://x.example"}]}', '{"results": [{"url": "https://x.example"}', '[{"url": "https://x.example"}]']) {
    assert.equal(parseSearchResults(raw), null, String(raw));
  }
});
