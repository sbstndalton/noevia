'use strict';
// "Try again" and the mailbox: the same message is asked for again under its own id, never beside itself, and the server puts it with what waits. Nothing he wrote is sent twice
// under another id, no press is lost, and a closed talk begins nothing. A played server and a played clock; made-up text only.
const test = require('node:test');
const assert = require('node:assert/strict');
const { diary, play, saved, say, gate } = require('./v2-diary-talk-kit.cjs');

const DAY = '2026-12-28';
const shelf = () => { const rows = new Map(); return { rows, getItem: (k) => rows.get(k) ?? null, setItem: (k, v) => { rows.set(k, v); }, removeItem: (k) => { rows.delete(k); } }; };
/** A talk over an api whose answers are told by `lines`: one generator for each request, in order. */
function talkOver(t, lines) {
  const asked = [], cuts = [], timers = new Set(), store = shelf();
  const clock = { now: () => new Date(), later: (run, ms) => { const timer = { ms, run }; timers.add(timer); return timer; }, cancel: (timer) => { timers.delete(timer); } };
  // The day cannot be read here: what the page knows is what the lines have told it.
  const away = async () => { throw new Error('away'); };
  const api = { records: away, text: away, words: async () => ({ kind: 'saved' }), stop: async () => true, edit: async () => 'saved', typing: async () => {},
    async *answer(ask, signal) { const n = asked.push(ask.exchangeId) - 1; cuts.push(signal); const gone = new Promise((_, no) => { signal.addEventListener('abort', () => no(new Error('cut'))); }); gone.catch(() => {}); yield* (lines[n] ?? (async function* () { yield { type: 'done' }; }))((held) => Promise.race([held, gone])); } };
  const talk = new t.data.DiaryTalk('u1', DAY, api, store, clock);
  return { api, talk, asked, cuts, timers, store, state: (id) => talk.get().turns.find((x) => x.id === id)?.answerState };
}
const SAVED = { type: 'saved', part: 'words' }, FAILED = { type: 'answer_failed', code: 'modelFailed' }, DONE = { type: 'done' };

test('while another answer is being written: it goes into the box, once, and the other one goes on', async () => {
  await diary(play(), async (t) => {
    const b = gate();
    const x = talkOver(t, [async function* () { yield SAVED; yield FAILED; yield DONE; }, async function* (or) { yield SAVED; yield { type: 'delta', text: 'Half' }; await or(b.wait); yield { type: 'answered', by: 'companion' }; yield DONE; }, async function* () { yield SAVED; yield { type: 'waiting' }; yield DONE; }]);
    assert.ok(x.talk.send('The first.')); await t.settle(20); const first = x.asked[0]; assert.equal(x.state(first), 'failed');
    assert.ok(x.talk.send('The second.')); await t.settle(20); const second = x.asked[1]; assert.equal(x.talk.get().live, second);
    for (let i = 0; i < 4; i += 1) { x.talk.retry(first); await t.settle(10); }
    assert.deepEqual(x.asked, [first, second, first], 'THE PRESS IS LOST, OR SENT MORE THAN ONCE'); assert.equal(x.state(first), 'waiting', 'the server has it');
    assert.equal(x.talk.get().live, second, 'the other one is still the one being answered'); assert.equal(x.cuts[1].aborted, false);
    b.open(); await t.settle(30); assert.equal(x.state(second), 'complete'); assert.equal(x.asked.length, 3); x.talk.close();
  });
});

test('pressed while the line of the failed answer is open, and then the talk is closed: it stays closed, and nothing goes out', async () => {
  await diary(play(), async (t) => {
    const a = gate(), x = talkOver(t, [async function* (or) { yield SAVED; yield FAILED; await or(a.wait); yield DONE; }]);
    assert.ok(x.talk.send('Made-up words.')); await t.settle(20); x.talk.retry(x.asked[0]); await t.settle(20); assert.equal(x.asked.length, 1);
    const kept = [...x.store.rows.values()].join(); x.talk.close(); a.open(); await t.settle(40);
    assert.equal(x.asked.length, 1, 'A CLOSED TALK ASKS AGAIN'); assert.equal(x.timers.size, 0, 'no timer is left'); assert.equal([...x.store.rows.values()].join(), kept);
    x.talk.retry(x.asked[0]); await t.settle(20); assert.equal(x.asked.length, 1, 'a press on a closed talk does nothing');
  });
});

test('pressed, and closed before the server said a word: the press is on its way and is not cut off; it ends as soon as the server has it', async () => {
  await diary(play(), async (t) => {
    const a = gate(), after = [], x = talkOver(t, [async function* () { yield SAVED; yield FAILED; yield DONE; }, async function* (or) { await or(a.wait); yield SAVED; after.push('listened on'); await or(new Promise(() => {})); }]);
    assert.ok(x.talk.send('Made-up words.')); await t.settle(20); x.talk.retry(x.asked[0]); await t.settle(20); assert.equal(x.asked.length, 2);
    x.talk.close(); await t.settle(20); assert.equal(x.cuts[1].aborted, false, 'THE PRESS IS CUT OFF ON ITS WAY');
    a.open(); await t.settle(20); assert.equal(x.cuts[1].aborted, true, 'nobody listens any more'); assert.deepEqual(after, []); assert.equal(x.timers.size, 0, 'no timer is left');
  });
});

test('the talk is closed while the page only listens to an answer: that line ends at once, also when nobody said yet that the words are saved', async () => {
  await diary(play(), async (t) => {
    const x = talkOver(t, [async function* (or) { await or(new Promise(() => {})); }]), id = '00000000-0000-4000-8000-000000000001';
    const row = { id, day: DAY, kind: 'capture', save: 'words-first', state: 'running', message: 'Made-up words.', entryTime: `${DAY}T21:00:00+00:00`, startedAt: 1, words: { state: 'pending' }, answer: { state: 'running' }, summary: { state: 'none' }, content: '' };
    x.api.records = async () => ({ rows: [row], all: true }); x.api.text = async () => '';
    const leave = x.talk.watch(); await t.settle(20); for (const timer of [...x.timers]) { x.timers.delete(timer); timer.run(); } await t.settle(20);
    assert.deepEqual(x.asked, [id], 'it listens'); assert.equal(x.cuts[0].aborted, false);
    x.talk.close(); await t.settle(20); assert.equal(x.cuts[0].aborted, true, 'A CLOSED TALK LISTENS ON'); assert.equal(x.timers.size, 0, 'no timer is left'); leave();
  });
});

test('his words go to an address of their own first, and he signs out while they are being saved: no answer is asked for, whoever is signed in by then', async () => {
  await diary(play(), async (t) => {
    await (await t.ssr('/src/v2/data/diary-talk-switch.ts')).askTalkSwitch({ able: async () => ({ first: true, alone: true, off: false }) });
    for (const [how, leave, asks] of [['closed', (x) => x.talk.close(), 0], ['the outbox emptied from outside', (x) => x.store.rows.clear(), 0], ['still signed in', () => {}, 1]]) {
      const a = gate(), x = talkOver(t, [async function* () { yield SAVED; yield DONE; }]), saves = [];
      x.api.words = async (w) => { saves.push(w.text); await a.wait; return { kind: 'saved' }; };
      assert.ok(x.talk.send('Made-up words.')); await t.settle(20); assert.deepEqual([saves, x.asked.length], [['Made-up words.'], 0], `${how}: the words go first`);
      leave(x); a.open(); await t.settle(40); assert.equal(x.asked.length, asks, `${how}: HIS WORDS GO OUT ONCE MORE, WITH WHOEVER IS SIGNED IN BY NOW`); x.talk.close();
    }
  });
});

/** Holds back the end of the first line that says that no answer came. */
function late(p, wait) {
  const real = p.handle; let one = false;
  p.handle = (url, method, body) => { const out = real(url, method, body); if (!out?.events) return out;
    return { ...out, events: (async function* () { let failed = false; for await (const ev of out.events) { if (ev.type === 'answer_failed' && !one) { failed = one = true; } if (failed && ev.type === 'done') await wait; yield ev; } })() }; };
  return p;
}
const button = (t) => t.waitFor(() => { const b = t.byText('button', 'Try again'); return b && !b.disabled ? b : null; }, { what: 'the button' });

test('the answer that failed was for two messages, and the page only listened to it: one press, one answer for both, and nothing is saved twice', async () => {
  const one = gate(), two = gate(), end = gate(), p = late(play({ quiet: 30 }), end.wait);
  p.st.next.push({ hold: { answer: one.wait } }, { hold: { answer: two.wait }, fail: { code: 'modelFailed' } }, { answer: 'One answer for both.' });
  await diary(p, async (t) => {
    await t.write('First.'); await t.waitFor(() => saved(t)); await t.write('Second.'); await t.write('Third.'); await t.waitFor(() => t.q('[data-mail]')?.dataset.mail === '2');
    one.open(); await t.waitFor(() => p.st.asked.length === 2 && t.requests.some((r) => r.body?.follow) && t.q('.composer .stop'), { what: 'the page listens to it' }); await t.settle(60);
    two.open(); await t.waitFor(() => t.q('[data-no-answer]')); await t.click(await button(t)); await t.settle(60);
    assert.equal(p.st.asked.length, 2, 'not beside the open line'); end.open();
    await t.waitFor(() => say(t).includes('One answer for both.'), { what: 'THE PRESS IS LOST' }); await t.settle(200);
    assert.deepEqual(p.st.asked.map((a) => (a.with ?? []).length), [0, 1, 1], 'asked once more, for both, and only once'); assert.deepEqual(p.st.writes.map((w) => w.me), ['First.', 'Second.', 'Third.']);
    assert.deepEqual(t.bubbles(), ['First.', 'Second.', 'Third.']); assert.equal(t.qa('[data-no-answer], [data-mail]').length, 0);
  }).finally(() => { one.open(); two.open(); end.open(); });
});

test('he writes on after a failed answer and then presses: both are answered, each one once', async () => {
  const two = gate(), p = play({ quiet: 30 }); p.st.next.push({ fail: { code: 'modelFailed' } }, { hold: { answer: two.wait }, answer: 'For the second.' }, { answer: 'For the first after all.' });
  await diary(p, async (t) => {
    await t.write('First.'); await t.waitFor(() => t.q('[data-no-answer]')); await t.write('Second.'); await t.waitFor(() => p.st.asked.length === 2);
    const talk = t.data.diaryTalkOf('u1', p.st.asked.length && [...p.st.records.values()][0].day), first = [...p.st.records.values()][0].id;
    await t.act(async () => { talk.retry(first); talk.retry(first); }); await t.settle(60); assert.equal(p.st.asked.length, 2, 'one answer at a time');
    two.open(); await t.waitFor(() => say(t).includes('For the first after all.') && say(t).includes('For the second.'), { what: 'THE PRESS IS LOST' }); await t.settle(150);
    assert.deepEqual([p.st.asked.map((a) => a.id === first), p.st.writes.length, t.bubbles()], [[true, false, true], 2, ['First.', 'Second.']]);
  }).finally(two.open);
});
