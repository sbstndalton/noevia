'use strict';
// #2964: a file found by the sidebar search showed its name and its project side by side, the project clipped to 38% of the
// row, so two projects "QA search many" and "QA search many B" both read "QA search m…" and file names were cut before
// the extension. The row now stacks the two: the file name and the project each get the whole width beside the icon,
// with the full text still in the title tooltip. (The repo renders no components in node tests, so the markup and the
// stylesheet are pinned from source, like source-chips and reranker-switch-2397; the pixel proof is the QA click-test at
// 1280 and 768 px.)
const test = require('node:test'), assert = require('node:assert/strict');
const fs = require('node:fs'), path = require('node:path');
const read = (file) => fs.readFileSync(path.join(__dirname, '../..', file), 'utf8');

const sidebar = read('src/components/Sidebar.tsx');
const css = read('src/styles/app.css');
const fileResults = sidebar.slice(sidebar.indexOf('const fileResults ='), sidebar.indexOf('const manualItems'));

test('#2964 every file result puts name and project in one stacked text block, not side by side in the row', () => {
  assert.ok(fileResults.length > 200, 'found the file results markup');
  const projectAt = fileResults.indexOf('className="side-page-space"');
  const textOpen = fileResults.indexOf('<span className="side-file-text">');
  const textClose = fileResults.lastIndexOf('</span>', fileResults.indexOf('</button>'));
  assert.ok(textOpen > -1 && projectAt > textOpen && projectAt < textClose, 'the project label sits inside .side-file-text');
  assert.doesNotMatch(fileResults, /file\.excerpt\s*\?\s*<span className="side-file-text">/, 'the stacked block is not only for rows with an excerpt');
});

test('#2964 the file name and the project keep the full tooltip text', () => {
  assert.match(fileResults, /<SidebarLabel text=\{file\.name\}/, 'the name label carries the whole name as its title');
  assert.match(fileResults, /title=\{file\.projectName\}/);
});

test('#2964 inside a file result the project label is not held to 38% of the row', () => {
  const rule = /\.sidebar \.side-file \.side-page-space \{([^}]*)\}/.exec(css);
  assert.ok(rule, 'a rule for the project label inside a file result');
  assert.match(rule[1], /max-width:\s*100%/);
  assert.match(css, /\.sidebar \.side-file \{[^}]*align-items:\s*flex-start/, 'every file row, not only those with an excerpt, lines up from the top');
});
