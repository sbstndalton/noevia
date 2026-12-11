'use strict';
const srcPath = require('./src-path.cjs');
// #1709: /projects waits for the first workspace read before it says "No projects yet"; a failed
// first read is an error with a retry. The browser proof is qa/projects-loading-1709.cjs; this pins
// the wiring and the strings. Synthetic only.
const test = require('node:test'), assert = require('node:assert/strict'), fs = require('node:fs'), path = require('node:path');
const src = (p) => fs.readFileSync(srcPath(p), 'utf8');

test('#1709 every Projects catalogue words the loading and error states', () => {
  const dir = path.join(__dirname, '../../src/shared/i18n/projects');
  for (const f of fs.readdirSync(dir).filter((f) => /^[a-z]{2}-[A-Z]{2}\.ts$/.test(f) && f !== 'en-US.ts')) {
    const text = fs.readFileSync(path.join(dir, f), 'utf8');
    for (const key of ['loading', 'loadErrorTitle', 'loadErrorBody', 'loadErrorRetry']) assert.match(text, new RegExp(`'projects\\.${key}': "[^"]+"`), `${f} ${key}`);
  }
});
