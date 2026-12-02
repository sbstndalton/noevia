'use strict';
// sbstndalton/noevia#3049: a checkout that uses the shared read credential (token:) must not leave it in the
// checkout's .git/config (actions/checkout's default persist-credentials: true), where npm install, build and
// test steps (and any dependency lifecycle script) could read it. No later step fetches or pushes from them.
const test = require('node:test'), assert = require('node:assert/strict');
const fs = require('node:fs'), path = require('node:path');

// The checkout itself, or (in the laid-out workspace, where this runs from ws/apps/web) the `self` checkout beside it.
const web = path.resolve(__dirname, '../..');
const self = fs.existsSync(path.join(web, '.github/workflows/ci.yml')) ? web : path.resolve(web, '../../../self');
const dir = path.join(self, '.github/workflows');

/** Every `uses: actions/checkout` step of a workflow: its first line number and its own lines. */
function checkouts(text) {
  const lines = text.split('\n');
  const found = [];
  lines.forEach((line, i) => {
    const m = /^(\s*)-\s+uses:\s+actions\/checkout@/.exec(line);
    if (!m) return;
    const indent = m[1].length;
    const own = [line];
    for (let j = i + 1; j < lines.length; j++) {
      const next = lines[j];
      if (next.trim() === '' || next.trim().startsWith('#')) { own.push(next); continue; }
      const lead = next.length - next.trimStart().length;
      if (lead <= indent) break;
      own.push(next);
    }
    found.push({ line: i + 1, own: own.join('\n') });
  });
  return found;
}

test('every checkout that is given a token does not persist it', () => {
  const files = fs.readdirSync(dir).filter((f) => /\.ya?ml$/.test(f));
  assert.ok(files.includes('ci.yml'), 'the workflows are read');
  let tokened = 0;
  for (const file of files) {
    for (const step of checkouts(fs.readFileSync(path.join(dir, file), 'utf8'))) {
      if (!/^\s*token:/m.test(step.own)) continue;
      tokened++;
      assert.match(step.own, /^\s*persist-credentials:\s*false\s*$/m, `${file}:${step.line} keeps its token in .git/config`);
    }
  }
  assert.ok(tokened > 0, 'the cross-repository checkouts are found');
});
