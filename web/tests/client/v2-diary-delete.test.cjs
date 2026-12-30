'use strict';
// He deletes a message or a day on the Diary's page (src/v2/surfaces/DiaryDelete.tsx), against a played server (qa/diary-talk-play.cjs): one question that says what goes and what doesn't;
// "deleted" only after the server said so; what failed or was cut off is said as that. Made-up text only.
const test = require('node:test');
const assert = require('node:assert/strict');
const { localDay, shift, gate, diary, say, OID, box1, play } = require('./v2-diary-talk-kit.cjs');

const id = (n) => `00000000-0000-4000-8000-0000000000${String(n).padStart(2, '0')}`;
const TODAY = localDay(), YEST = shift(TODAY, -1);
const rec = (n, words, extra = {}) => ({ id: id(n), day: TODAY, kind: 'capture', save: 'words-first', state: 'complete', message: words, entryTime: `${TODAY}T09:0${n}:00+00:00`, startedAt: n, words: { state: 'saved' }, answer: { state: 'complete', by: 'companion' }, summary: { state: 'saved', text: `Note ${n}.` }, content: `Answer ${n}.`, ...extra });
const ent = (n, words, note = `Note ${n}.`) => ({ xid: id(n), time: `09:0${n}`, me: words, assistant: note });
/** Two answered messages. */
function two(options = {}) {
  const p = play({ days: { [TODAY]: [ent(1, 'first words'), ent(2, 'second words')] }, ...options });
  for (const r of [rec(1, 'first words'), rec(2, 'second words')]) p.st.records.set(r.id, r);
  return p;
}
/** Three with one answer, under the last. */
function shared() {
  const p = play({ days: { [TODAY]: [ent(1, 'one', ''), ent(2, 'two', ''), ent(3, 'three')] } });
  const w = { answer: { state: 'with', id: id(3), day: TODAY }, summary: { state: 'none' }, content: '' };
  for (const r of [rec(1, 'one', w), rec(2, 'two', w), rec(3, 'three', { with: [1, 2].map((n) => `${TODAY}/${id(n)}.json`) })]) p.st.records.set(r.id, r);
  return p;
}
const menu = async (t, el) => { await t.act(async () => { el.focus(); el.dispatchEvent(new t.w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })); }); };
const askMessage = async (t, n) => { await menu(t, t.q(`[data-turn="${id(n)}"] [data-turn-menu]`)); await t.waitFor(() => t.w.document.querySelector('[data-delete-message]'), { what: 'the menu' }); await t.click(t.w.document.querySelector('[data-delete-message]')); await t.waitFor(() => win(t), { what: 'the question' }); };
const askDay = async (t) => { await menu(t, t.q('[data-day-menu]')); await t.waitFor(() => t.w.document.querySelector('[data-delete-day]'), { what: 'the menu of the day' }); await t.click(t.w.document.querySelector('[data-delete-day]')); await t.waitFor(() => win(t), { what: 'the question' }); };
const win = (t) => t.w.document.querySelector('[data-delete-question]');
const words = (t) => win(t).textContent.replace(/\s+/g, ' ');
const yes = (t) => t.click(win(t).querySelector('[data-delete-yes]'));
const asked = (t) => t.requests.filter((r) => r.url === '/api/chat' && r.body.delete).map(({ body: { entryDay, exchangeId, wholeDay, asked: about, finish } }) => ({ entryDay, ...(exchangeId ? { exchangeId } : {}), ...(wholeDay ? { wholeDay, asked: about } : {}), ...(finish ? { finish } : {}) }));
const opened = (t, n) => t.waitFor(() => t.bubbles().length === n && t.q('[data-day-menu]'), { what: 'the day' });

test('a message: one question that says what goes, then it is gone, and only then that is said', async () => {
  const p = two(), g = gate(); p.st.deletes.push({ hold: g.wait });
  await diary(p, async (t) => {
    await opened(t, 2); await askMessage(t, 1);
    assert.match(words(t), /Your words, the answer and its summary are deleted from your Diary\. This can’t be undone\./);
    assert.match(words(t), /Other answers may still mention it\. What Novie or the model still remembers of it isn’t removed by this\. The nightly copies at home normally forget it within 7 days\. Older safety copies there may keep it longer\./);
    assert.deepEqual(asked(t), [], 'nothing happens before he says yes');
    await yes(t); await yes(t); // pressed twice
    assert.deepEqual([win(t) !== null, words(t).includes('Deleting…'), t.q('[data-deleted]'), t.bubbles().length], [true, true, null, 2]);
    g.open(); await t.waitFor(() => t.q('[data-deleted=message]'), { what: 'the end' });
    assert.deepEqual([win(t), t.bubbles(), asked(t)], [null, ['second words'], [{ entryDay: TODAY, exchangeId: id(1) }]]);
    assert.equal(say(t).includes('first words') || say(t).includes('Answer 1'), false);
    await t.reload(); await opened(t, 1); assert.deepEqual(t.bubbles(), ['second words']);
  });
});

test('"deleted" is said of the last one only: not beside one that is half deleted', async () => {
  const p = two(); p.st.deletes.push({}, { code: 'companionAway', changed: true });
  await diary(p, async (t) => {
    await opened(t, 2); await askMessage(t, 1); await yes(t); await t.waitFor(() => t.q('[data-deleted=message]'));
    await askMessage(t, 2); await yes(t); await t.waitFor(() => win(t).querySelector('[data-delete-failed]')); await t.click([...win(t).querySelectorAll('button')][0]); await t.waitFor(() => !win(t));
    assert.deepEqual([!!t.q('[data-deleting=left]'), t.q('[data-deleted]'), say(t).includes('The message is deleted')], [true, null, false]);
  });
});

test('in the new front too: a message by its menu, the day by its button under it, one question for each', async () => {
  const start = (dom) => { const m = dom.w.document.createElement('meta'); m.setAttribute('name', 'noevia-front'); m.setAttribute('content', 'next'); dom.w.document.head.append(m); };
  await diary(two(), async (t) => {
    await t.waitFor(() => t.bubbles().length === 2 && t.q('[data-diary-under] [data-delete-day]'), { what: 'the day' }); assert.equal(t.q('[data-day-menu]'), null);
    await askMessage(t, 1); await yes(t); await t.waitFor(() => t.q('[data-deleted=message]')); assert.deepEqual(t.bubbles(), ['second words']);
    await t.click(t.q('[data-diary-under] [data-delete-day]')); await t.waitFor(() => win(t)); assert.match(words(t), /Delete this day\?/); assert.equal(asked(t).length, 1, 'nothing happens before he says yes');
    await yes(t); await t.waitFor(() => t.q('[data-deleted=day]')); assert.deepEqual([t.bubbles(), t.q('[data-delete-day]')], [[], null]);
    assert.deepEqual(asked(t).map((r) => !!r.wholeDay), [false, true]); await t.waitFor(() => t.w.document.activeElement === t.q('[data-diary-heading]'), { what: 'the focus on the day' });
  }, { start });
  await diary(two({ canDelete: false }), async (t) => { await t.waitFor(() => t.bubbles().length === 2); await t.settle(200); assert.equal(t.q('[data-delete-day]'), null, 'a server that can’t is not asked'); }, { start });
});

test('Keep it: nothing is asked of the server', async () => {
  await diary(two(), async (t) => { await opened(t, 2); await askMessage(t, 1); await t.click([...win(t).querySelectorAll('button')].find((b) => b.textContent === 'Keep it')); await t.waitFor(() => !win(t)); assert.deepEqual([asked(t), t.bubbles().length], [[], 2]); });
});

for (const [name, step, text, left] of [
  ['the storage is away', { code: 'storageAway', changed: false }, /Not deleted: your Diary’s storage can’t be reached\./, false],
  ['another day may begin in it', { code: 'unclear', status: 409, changed: false }, /there is a heading with a date, and it isn’t clear whether another day begins there\. You find it in Files\./, false],
  ['changed by hand', { code: 'byHand', status: 409, changed: false }, /it isn’t clear in the file where this entry begins or ends\. You can delete the whole day instead\./, false],
  ['a page of somebody else answers instead of the server', { code: 'x', status: 200, changed: true }, /It isn’t known yet whether all of it is gone\./, true],
  ['begun, and then nobody knows', { code: 'companionAway', changed: true }, /It isn’t known yet whether all of it is gone\./, true],
]) test(`an error is never called deleted: ${name}`, async () => {
  const p = two(); p.st.deletes.push(step);
  await diary(p, async (t) => {
    await opened(t, 2); await askMessage(t, 1); await yes(t);
    await t.waitFor(() => win(t).querySelector('[data-delete-failed]'), { what: 'why' });
    assert.match(words(t), text); assert.equal(t.q('[data-deleted]'), null);
    await t.click([...win(t).querySelectorAll('button')][0]); await t.waitFor(() => !win(t));
    assert.deepEqual([t.bubbles().length, !!t.q('[data-deleting=left]'), say(t).includes('isn’t fully deleted yet')], [2, left, left], 'and it is still there to be finished');
    if (!left) return;
    // Also after a reload; nothing goes on by itself, and he is not asked twice.
    await t.reload(); await opened(t, 2); assert.equal(asked(t).length, 1);
    assert.equal(say(t).includes('Answer 1.') || !say(t).includes('Answer 2.'), false, 'no answer stands under it as if nothing were');
    await t.click(t.q('[data-deleting=left] button')); await t.waitFor(() => t.q('[data-deleted=message]'), { what: 'the end' });
    assert.deepEqual(t.bubbles(), ['second words']);
  });
});

test('the line breaks: not known, the window stays, the same again finishes it', async () => {
  const net = {};
  await diary(two(), async (t) => {
    await opened(t, 2); await askMessage(t, 1); net.down = true; await yes(t); await t.waitFor(() => win(t).querySelector('[data-delete-failed=lost]')); assert.match(words(t), /isn’t known yet/);
    net.down = false; await yes(t); await t.waitFor(() => t.q('[data-deleted=message]')); assert.deepEqual(t.bubbles(), ['second words']);
  }, { net });
});

test('the app is busy with its model or locked: nothing was begun, and that is what it says', async () => {
  for (const [status, code] of [[503, 'inferenceMaintenance'], [403, 'diaryLocked'], [429, 'tooMany']]) {
    const net = {};
    await diary(two(), async (t) => { await opened(t, 2); await askMessage(t, 1); Object.assign(net, { status, code }); await yes(t); await t.waitFor(() => win(t).querySelector('[data-delete-failed]')); assert.match(words(t), /Not deleted yet\. Try again in a moment\./); assert.equal(t.bubbles().length, 2); }, { net });
  }
});

test('one of several with one answer: it says so, and the others say what became of it', async () => {
  await diary(shared(), async (t) => {
    await opened(t, 3); await askMessage(t, 1);
    assert.match(words(t), /Your words are deleted from your Diary\. The answer was for 3 messages at once\. It goes too; the other messages stay, without an answer\./);
    await yes(t); await t.waitFor(() => t.q('[data-deleted=message]'));
    assert.deepEqual([t.bubbles(), t.qa('[data-no-answer=answerDeleted]').length, say(t).includes('Answer 3'), say(t).split('was deleted together with another message').length], [['two', 'three'], 1, false, 2]);
  });
});

test('an answer on another day stays, and its summary is named only when it has one: for the message and for the day', async () => {
  for (const [note, has, not] of [[true, /stays there, and so does its summary, which may mention this\./, /stays there\./], [undefined, /An answer that stands on another day stays there\./, /its summary/]]) for (const ask of [(t) => askMessage(t, 2), askDay]) {
    const p = two(); Object.assign(p.st.records.get(id(2)), { answer: { state: 'with', id: id(9), day: shift(TODAY, 1), ...(note ? { note } : {}) }, content: '', summary: { state: 'none' } }); p.entry(id(2)).assistant = '';
    await diary(p, async (t) => { await opened(t, 2); await ask(t); assert.match(words(t), has); assert.doesNotMatch(words(t), not); });
  }
  await diary(two(), async (t) => { await opened(t, 2); await askDay(t); assert.doesNotMatch(words(t), /another day/); });
});

test('a message without an answer: only his words are named', async () => {
  const p = two(); Object.assign(p.st.records.get(id(2)), { answer: { state: 'failed', code: 'modelFailed' }, content: '', summary: { state: 'none' } }); p.entry(id(2)).assistant = '';
  await diary(p, async (t) => { await opened(t, 2); await askMessage(t, 2); assert.match(words(t), /Your words are deleted from your Diary\. This/); });
});

test('a day: his own writing in it is named, everything of it goes, no other day, and nothing of it stays in this tab', async () => {
  const p = two(); p.st.days[YEST] = [ent(5, 'words of yesterday')]; p.st.records.set(id(5), rec(5, 'words of yesterday', { day: YEST }));
  p.st.days[TODAY].push({ raw: 'written by hand\n' });
  await diary(p, async (t) => {
    await opened(t, 3); const { safeSession } = await t.ssr('/src/shared/safe-storage.ts');
    await t.setValue(t.box(), 'just being typed');
    for (const key of ['draft', 'noteedit']) safeSession.set(`noevia.v2.diary.${key}:u1:${TODAY}`, 'second words, opened on the page of the day');
    safeSession.set(`noevia.v2.diary.draft:u1:${YEST}`, 'of another day');
    safeSession.set(`noevia.v2.diary.talk:u1:${TODAY}:${id(1)}:me`, 'first words, half changed');
    await askDay(t);
    assert.match(words(t), /Everything of .+ is deleted from your Diary: your words, the answers and the summaries\. What you wrote into this day outside the conversation goes too\. This can’t be undone\./);
    await yes(t); await t.waitFor(() => t.q('[data-deleted=day]'));
    assert.deepEqual([t.bubbles(), asked(t), t.box().value, p.st.records.has(id(5)), p.fileOf(YEST).includes('words of yesterday'), t.q('[data-day-menu]')], [[], [{ entryDay: TODAY, wholeDay: true, asked: [id(1), id(2), 'entry-2'] }], 'just being typed', true, true, null]);
    assert.equal(say(t).includes('written by hand'), false);
    assert.deepEqual(safeSession.keys().filter((k) => /words/.test(safeSession.get(k))), [], 'what was opened of it goes too');
    assert.equal(safeSession.get(`noevia.v2.diary.draft:u1:${YEST}`), 'of another day');
  });
});

test('a day without anything by hand does not speak of it', async () => { await diary(two(), async (t) => { await opened(t, 2); await askDay(t); assert.equal(/outside the conversation/.test(words(t)), false); }); });

test('a day that was cut off in the middle is said once, and finished with one press', async () => {
  const p = two(); p.st.deletes.push({ code: 'companionAway', changed: true });
  await diary(p, async (t) => {
    await opened(t, 2); await askDay(t); await yes(t); await t.waitFor(() => win(t).querySelector('[data-delete-failed]')); await t.click([...win(t).querySelectorAll('button')][0]); await t.waitFor(() => !win(t));
    assert.deepEqual([t.qa('[data-deleting=left]').length, say(t).includes('This day isn’t fully deleted yet.')], [1, true]);
    await t.click(t.q('[data-deleting=left] button')); await t.waitFor(() => t.q('[data-deleted=finished]')); assert.deepEqual([t.bubbles(), asked(t).map((a) => Object.keys(a)[1]), t.q('[data-deleted]').textContent], [[], ['wholeDay', 'finish'], 'That is deleted now.']);
  });
});

test('"Finish deleting" takes only what he was asked about: what he has written since stays, and that is said', async () => {
  const p = two(); p.st.deletes.push({ code: 'companionAway', changed: true });
  await diary(p, async (t) => {
    await opened(t, 2); await askDay(t); await yes(t); await t.waitFor(() => win(t).querySelector('[data-delete-failed]')); await t.click([...win(t).querySelectorAll('button')][0]); await t.waitFor(() => !win(t));
    p.st.records.set(id(3), rec(3, 'written afterwards')); p.st.days[TODAY].push(ent(3, 'written afterwards'));
    await t.reload(); await t.waitFor(() => t.bubbles().length === 3); await t.click(t.q('[data-deleting=left] button')); await t.waitFor(() => t.q('[data-deleted=finished]'));
    assert.deepEqual([t.bubbles(), p.st.records.has(id(3)), win(t)], [['written afterwards'], true, null]);
    assert.match(t.q('[data-deleted]').textContent, /^That is deleted now\. What still stands on this day stays until you delete it\.$/);
  });
});

test('a message whose entry he took out of the file himself is named with its day, though it is not shown; nobody speaks of something new', async () => {
  const p = play({ days: { [TODAY]: [ent(2, 'second words')] } }); for (const r of [rec(1, 'first words'), rec(2, 'second words')]) p.st.records.set(r.id, r);
  // One this page can't read is named too.
  p.st.records.set('of-another-kind', { id: 'of-another-kind', day: TODAY, kind: 'a newer kind', save: 'words-first', answer: { state: 'none' }, words: { state: 'saved' } });
  await diary(p, async (t) => {
    await opened(t, 1); assert.deepEqual(t.bubbles(), ['second words']); await askDay(t); await yes(t); await t.waitFor(() => t.q('[data-deleted=day]'));
    assert.deepEqual([asked(t)[0].asked.toSorted(), t.bubbles(), p.st.records.size], [[id(1), id(2), 'of-another-kind'].toSorted(), [], 0]);
  });
});

test('finished later, and something stays under another day: said there as well', async () => {
  const p = two(); p.st.deletes.push({ code: 'companionAway', changed: true }, { left: true });
  await diary(p, async (t) => {
    await opened(t, 2); await askDay(t); await yes(t); await t.waitFor(() => win(t).querySelector('[data-delete-failed]')); await t.click([...win(t).querySelectorAll('button')][0]); await t.waitFor(() => !win(t));
    await t.click(t.q('[data-deleting=left] button')); await t.waitFor(() => t.q('[data-deleted=finished]'));
    assert.match(t.q('[data-deleted]').textContent, /^That is deleted now\. Some lines stay, because they may belong somewhere else\./);
  });
});

test('something new came while the question stood there: nothing is deleted, and he is told why', async () => {
  const p = two();
  await diary(p, async (t) => {
    await opened(t, 2); await askDay(t);
    p.st.records.set(id(3), rec(3, 'from another device')); p.st.days[TODAY].push(ent(3, 'from another device'));
    await yes(t); await t.waitFor(() => win(t).querySelector('[data-delete-failed=newer]')); assert.match(words(t), /Nothing was deleted: something new was written on this day meanwhile\./); assert.equal(p.st.days[TODAY].length, 3);
    await t.click([...win(t).querySelectorAll('button')][0]); await t.waitFor(() => !win(t) && t.bubbles().length === 3);
    await askDay(t); await yes(t); await t.waitFor(() => t.q('[data-deleted=day]')); assert.deepEqual(t.bubbles(), []);
  });
});

test('half deleted, and the storage still away at the second press: it stays on the page, to be finished', async () => {
  const p = two(); p.st.deletes.push({ code: 'storageAway', changed: true }, { code: 'storageAway', changed: false });
  await diary(p, async (t) => {
    await opened(t, 2); await askMessage(t, 1); await yes(t); await t.waitFor(() => win(t).querySelector('[data-delete-failed]')); await yes(t); await t.waitFor(() => asked(t).length === 2 && win(t).querySelector('[data-delete-failed]'));
    assert.match(words(t), /isn’t known yet whether all of it is gone/);
    await t.click([...win(t).querySelectorAll('button')][0]); await t.waitFor(() => !win(t)); assert.ok(t.q('[data-deleting=left] button'));
    await t.reload(); await opened(t, 2); await t.click(t.q('[data-deleting=left] button')); await t.waitFor(() => t.q('[data-deleted=message]')); assert.deepEqual(t.bubbles(), ['second words']);
  });
});

test('lines that stay in the day\'s file, and a summary of his own that stays, are said', async () => {
  const p = two(); p.st.deletes.push({ left: true });
  await diary(p, async (t) => { await opened(t, 2); await askDay(t); await yes(t); await t.waitFor(() => t.q('[data-deleted=day]')); assert.match(t.q('[data-deleted]').textContent, /This day is deleted\. Some lines stay, because they may belong somewhere else\./); });
  const q = shared(); q.entry(id(3)).assistant = 'My own summary.';
  await diary(q, async (t) => { await opened(t, 3); await askMessage(t, 1); assert.match(words(t), /The summary you changed yourself stays\./); });
  // There was nothing worth a note, and he wrote one himself.
  const own = shared(); own.entry(id(3)).assistant = 'My own summary.'; own.st.records.get(id(3)).summary = { state: 'saved', text: '', edited: false, none: true };
  await diary(own, async (t) => { await opened(t, 3); await askMessage(t, 1); assert.match(words(t), /The summary you changed yourself stays\./); });
  await diary(shared(), async (t) => { await opened(t, 3); await askMessage(t, 1); assert.doesNotMatch(words(t), /changed yourself/); });
});

test('what cannot be deleted here is not offered: old entries, a page of his own, an older server', async () => {
  const p = play({ days: { [TODAY]: [{ raw: `### Morning\n\n**Me:** old words\n\n**Claude:** old note\n\n<!-- xid:${id(7)} -->\n` }, { raw: 'by hand\n' }] } });
  await diary(p, async (t) => {
    await t.waitFor(() => t.bubbles().length === 2); assert.equal(t.q('[data-day-menu]'), null);
    for (const m of t.qa('[data-turn-menu]')) { await menu(t, m); await t.waitFor(() => t.w.document.querySelector('[role=menuitem]')); assert.equal(t.w.document.querySelector('[data-delete-message]'), null); await t.act(async () => { t.w.document.activeElement.dispatchEvent(new t.w.KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); }); }
  });
  await diary(two({ canDelete: false }), async (t) => { await t.waitFor(() => t.bubbles().length === 2); assert.equal(t.q('[data-day-menu]'), null); });
});

test('words that wait in this tab only: deleted here, and never sent again', async () => {
  const p = play(); p.st.next.push({ refuse: { status: 503, code: 'x' } });
  await diary(p, async (t) => {
    await t.write('not there yet'); await t.waitFor(() => t.q('[data-not-saved]'));
    const mine = t.q('[data-turn]').getAttribute('data-turn'); await menu(t, t.q('[data-turn-menu]')); await t.waitFor(() => t.w.document.querySelector('[data-delete-message]')); await t.click(t.w.document.querySelector('[data-delete-message]')); await t.waitFor(() => win(t)); await yes(t);
    await t.waitFor(() => t.q('[data-deleted=message]')); const sent = t.sent().length;
    assert.deepEqual([t.bubbles(), [...Array(t.w.sessionStorage.length)].some((_, i) => t.w.sessionStorage.getItem(t.w.sessionStorage.key(i)).includes('not there yet'))], [[], false]);
    await new Promise((r) => { setTimeout(r, 3300); }); assert.equal(t.sent().length, sent, `nothing more is sent of ${mine}`);
  });
});

test('a second device learns of it at its next reading, also when it held the words as waiting for the storage', async () => {
  const p = two(); p.st.deleted.push(OID);
  await diary(p, async (t) => {
    await t.waitFor(() => t.bubbles().length === 2 && t.q('[data-entry-gone]'), { what: 'the one that was deleted elsewhere' });
    p.handle('/api/chat', 'POST', { spaceId: 'diary', save: 'words-first', delete: true, entryDay: TODAY, exchangeId: id(1) });
    await t.act(async () => { t.w.dispatchEvent(new t.w.Event('focus')); }); await t.waitFor(() => t.bubbles().length === 1); assert.deepEqual(t.bubbles(), ['second words']);
  }, { start: (dom) => dom.w.sessionStorage.setItem(`noevia.v2.diary.outbox:u1:${TODAY}`, box1(TODAY, 'kept elsewhere', { state: 'queued', code: null })) });
});

test('where the Diary lies in a storage of his own, its earlier versions are named', async () => {
  await diary(two(), async (t) => {
    const { DeleteQuestion } = await t.ssr('/src/v2/surfaces/DiaryDelete.tsx'); const h = (health, kind) => ({ health, kind, checkNow() {} });
    const state = { turns: [], recorded: [], readFailed: false }; const talk = { remove: async () => ({ gone: true, left: false }) };
    let key = 0;
    for (const [storage, has, not] of [[h({ state: 'ok', status: { mode: 'legacy', backup: 'not_configured' } }, 'webdav'), /earlier versions/, /backup in/], [h({ state: 'ok', status: { mode: 'managed', backup: 'complete' } }, 'webdav'), /The backup in your connected storage keeps what it has/, /earlier versions/], [h({ state: 'ok', status: { mode: 'managed', backup: 'not_configured' } }, 'local'), /within 7 days/, /earlier versions|backup in/], [h({ state: 'down' }, null), /earlier versions/, /backup in/]]) {
      await t.mount(t.React.createElement(DeleteQuestion, { key: ++key, turn: null, day: TODAY, talk, state, storage, onClose() {}, onGone() {} })); await t.waitFor(() => win(t));
      assert.match(words(t), has); assert.doesNotMatch(words(t), not);
      // For a day too, wherever the Diary lies; and nothing says that it will be forgotten later.
      assert.equal(words(t).split('What Novie or the model still remembers of it isn’t removed by this.').length, 2); assert.doesNotMatch(words(t), /clears|will forget|later/);
    }
  });
});

test('an older copy that a deletion does not reach is named with its last day, and only when there is one', async () => {
  for (const ask of [(t) => askMessage(t, 1), askDay]) {
    await diary(two({ olderUntil: '2020-10-15' }), async (t) => { await opened(t, 2); await ask(t); assert.match(words(t), /An older copy of your Diary still has what was written up to Thursday,? 15 October 2020\./); });
    // Nobody can tell, or it is told in a way this page doesn't understand: said without a day. Only a server that names none is silent.
    for (const olderUntil of ['unknown', 'yesterday']) await diary(two({ olderUntil }), async (t) => { await opened(t, 2); await ask(t); assert.match(words(t), /An older copy of your Diary may still have it\./); assert.doesNotMatch(words(t), /written up to|yesterday|Invalid/); });
    await diary(two(), async (t) => { await opened(t, 2); await ask(t); assert.doesNotMatch(words(t), /older copy/); });
  }
});

test('no sentence of it has a dash, and every language has its own', async () => {
  await diary(two(), async (t) => {
    const all = {}; for (const loc of ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) all[loc] = Object.values(await t.ssr(`/src/v2/i18n/diary/${loc}.ts`)).find((v) => v && typeof v === 'object');
    const keys = Object.keys(all['en-GB']).filter((k) => k.startsWith('diary.del.') || k === 'diary.ed.clearBodyTalk'); assert.ok(keys.length > 30);
    for (const [loc, words_] of Object.entries(all)) for (const k of keys) { assert.ok(words_[k] && !/[—–]/.test(words_[k]), `${loc} ${k}`); if (loc !== 'en-GB') assert.notEqual(words_[k], all['en-GB'][k], `${loc} ${k}`); }
  });
});
