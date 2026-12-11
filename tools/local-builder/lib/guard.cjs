'use strict';

const rules = require('./deny.json').map(pattern => new RegExp(pattern, 'i'));

function denied(paths, { symlinks = [] } = {}) {
  const links = new Set(symlinks);
  return paths.filter(path => typeof path !== 'string' || !path ||
    /[\\:\x00-\x1f\x7f]/.test(path) ||
    path.split('/').some(part => !part || part === '.' || part === '..') ||
    links.has(path) || rules.some(rule => rule.test(path)));
}

// Both inputs use Git's NUL-delimited output so spaces and rename sides stay intact.
function diffPaths(text, raw, symlinks) {
  if (!text) return [];
  if (!text.endsWith('\0')) throw Error('incomplete diff');
  const fields = text.slice(0, -1).split('\0'), paths = [];
  for (let i = 0; i < fields.length;) {
    const entry = fields[i++];
    const match = (raw ? /^:([0-7]{6}) ([0-7]{6}) [a-f0-9]+ [a-f0-9]+ ([ACDMRTUXB])\d*$/ :
      /^()()([ACDMRTUXB])\d*$/).exec(entry);
    if (!match) throw Error('invalid diff entry');
    const count = ['R', 'C'].includes(match[3]) ? 2 : 1;
    const names = fields.slice(i, i += count);
    if (names.length !== count || names.includes('')) throw Error('missing diff path');
    if (match.slice(1, 3).some(mode => mode === '120000' || mode === '160000')) symlinks.push(...names);
    paths.push(...names);
  }
  return paths;
}

function guardDiff(nameStatusText, rawModeText) {
  const symlinks = [];
  const paths = new Set(diffPaths(nameStatusText, false, symlinks));
  const modes = new Set(diffPaths(rawModeText, true, symlinks));
  if (paths.size !== modes.size || [...paths].some(path => !modes.has(path))) throw Error('diff paths disagree');
  return denied([...paths], { symlinks });
}

module.exports = { denied, guardDiff };
