'use strict';
// Where a day of the Diary begins, and whose the lines are: the page reads by the same table as the service and its deletion (tests/fixtures/day-headings.json, read by services/diary/tests/test_days.py too).
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer } = require('./v2-dom-harness.cjs');
const TABLE = require('../fixtures/day-headings.json');

let server, dates, talk;
test.before(async () => { server = await startServer(); dates = await server.ssrLoadModule('/src/shared/diary-data.ts'); talk = await server.ssrLoadModule('/src/v2/lib/diary-talk.ts'); });
test.after(async () => { await server.close(); });

test('a heading begins a day only when it is one', () => { for (const [line, day] of TABLE.headings) assert.equal(dates.dayOfHeading(line), day, JSON.stringify(line)); });
test('whose the lines are', () => {
  for (const { name, fallback, lines } of TABLE.texts) {
    const want = {}; for (const [line, day] of lines) if (day) want[day] = `${want[day] ?? ''}${line}\n`;
    assert.deepEqual(dates.splitDays(lines.map(([line]) => line).join('\n'), fallback), want, name);
  }
});
test('in the conversation a heading that only mentions a day is his own line', () => {
  const [page] = talk.readDay('# 2030-05-05\n\n## Looking back at May 4, 2030\n\nhis lines\n');
  assert.deepEqual([page.kind, page.words], ['page', '## Looking back at May 4, 2030\n\nhis lines']);
});
