'use strict';
// sbstndalton/noevia#2953: the sidebar search also lists project files whose TEXT holds the query (the server reads the
// stored text; the sidebar only has names). Like the message search it waits a moment after typing, needs two
// characters, is not sent over the length limit, and is kept only for the query it answered. A server without the route
// must leave the name matches exactly as they were, with no error. Source contract on the wiring; the behaviour of the
// pieces is in sidebar-search.test.cjs, the browser proof in qa/search-project-file-text-2953.cjs.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const read = (file) => fs.readFileSync(path.join(__dirname, '../../src', file), 'utf8');
const sidebar = read('components/Sidebar.tsx');
const api = read('api.ts');
const search = read('sidebar-search.ts');

test('the client asks the server for file-text matches through the app fetch, encoded', () => {
  // One session for the page (it remembers a server without the route), made on first use.
  assert.match(api, /const fileTextSearch = \(\) => \(projectFileText \?\?= createProjectFileTextSearch\(\(url\) => apiFetch\(url\)\)\);/);
  assert.match(api, /export const searchProjectFileText = \(text: string\): Promise<ProjectFileTextSearch> => fileTextSearch\(\)\.search\(text\);/);
  assert.match(api, /export const projectFileTextSearchOffered = \(\): boolean => fileTextSearch\(\)\.offered\(\);/);
  assert.match(search, /get\(`\/api\/workspace\/search\?q=\$\{encodeURIComponent\(text\)\}`\)/);
});

test('the search waits, needs two characters, respects the length limit and keeps only the current query\'s answer', () => {
  const effect = sidebar.slice(sidebar.indexOf('const [fileTextHits, setFileTextHits]'), sidebar.indexOf('// #741: a tag (sidebar Tags section'));
  assert.match(effect, /if \(!fileTextSearchOn \|\| !projectFileTextSearchOffered\(\) \|\| textQuery\.length < 2 \|\| queryTooLong\) \{ setFileTextHits\(null\); return; \}/);
  assert.match(effect, /window\.setTimeout\(\(\) => \{[\s\S]*?searchProjectFileText\(textQuery\)[\s\S]*?\}, 300\);/);
  assert.match(effect, /if \(live\) setFileTextHits\(\{ \.\.\.r, query: textQuery \}\);/);
  assert.match(effect, /return \(\) => \{ live = false; window\.clearTimeout\(timer\); \};/);
  assert.match(sidebar, /const fileTextAnswer = fileTextSearchOn && fileTextHits\?\.query === textQuery \? fileTextHits : null;/);
  // Not in Code mode and not for a #tag query, like the page search.
  assert.match(sidebar, /const fileTextSearchOn = mode !== 'code' && !pageTagQuery;/);
});

test('a failed request shows nothing: the Files group is then the name matches', () => {
  assert.match(sidebar, /\.catch\(\(\) => \{ if \(live\) setFileTextHits\(\{ files: \[\], truncated: false, query: textQuery \}\); \}\);/);
  assert.match(sidebar, /mergeProjectFileHits\(matchingProjectFiles\(projects, textQuery\), fileTextAnswer\?\.files \?\? \[\], projects\)/);
  assert.match(search, /if \(!textHits\.length\) return nameHits\.slice\(0, FILE_RESULTS_MAX\);/);
});

test('the no-results line waits only while the server may still answer, and an incomplete search says so', () => {
  assert.match(sidebar, /const filesPending = fileTextSearchOn && projectFileTextSearchOffered\(\) && textQuery\.length >= 2 && !queryTooLong && fileTextHits\?\.query !== textQuery;/);
  assert.match(sidebar, /!pagesPending && !filesPending && searchResults\.length === 0/);
  assert.match(sidebar, /fileTextAnswer\?\.truncated && <p className="side-hint" role="status">\{t\('sidebar\.searchFilesTruncated'\)\}<\/p>/);
});

test('the excerpt is plain text with the match marked, and it describes the row', () => {
  assert.match(sidebar, /highlightSegments\(file\.excerpt, textQuery\)\.map\(s => s\.match \? <mark key=\{s\.key\} className="sidebar-search-highlight">\{s\.text\}<\/mark> : <span key=\{s\.key\}>\{s\.text\}<\/span>\)/);
  assert.match(sidebar, /aria-description=\{file\.excerpt \|\| undefined\}/);
  assert.doesNotMatch(sidebar.slice(sidebar.indexOf('const fileResults ='), sidebar.indexOf('const manualItems =')), /dangerouslySetInnerHTML/);
});

test('every catalogue has the incomplete-search line', () => {
  for (const locale of ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    assert.match(read(`i18n/${locale}.ts`), /^ {2}'sidebar\.searchFilesTruncated': ".+",$/m, locale);
  }
});
