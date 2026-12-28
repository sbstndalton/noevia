'use strict';
// The Diary's conversation when Novie answers: her address, what waits and why, her question, and the way back to the home model. A played server; made-up text only.
const test = require('node:test');
const assert = require('node:assert/strict');
const { diary, saved, say, localDay, json, play } = require('./v2-diary-talk-kit.cjs');

const HERS = '/api/novie-tab/diary';
const start = (dom) => dom.w.localStorage.setItem('noevia.v2.diaryAnswers', '"novie"');
const until = () => new Date(Date.now() + 3 * 3_600_000).toISOString();
const card = (more = {}) => ({ run: 'run_1', request: 'req_1', generation: 1, command: 'ls -la /made/up', reason: 'to see what is there', choices: ['once', 'deny'], expires: new Date(Date.now() + 240_000).toISOString(), ...more });
const waits = (t) => t.q('[data-novie-waits]');
/** A menu opens on the pointer, not on the click. */
const open = async (t, el) => { await t.act(async () => { el.dispatchEvent(new t.w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); }); };
const look = async (t) => { t.w.dispatchEvent(new t.w.Event('focus')); };

test('Novie is chosen under the box and answers at her own address; the home model again with one more press', async () => {
  const p = play({ novie: true });
  await diary(p, async (t) => {
    const line = await t.waitFor(() => t.q('[data-who]')); assert.equal(line.dataset.who, 'home');
    await open(t, line); await t.click(await t.waitFor(() => t.q('[data-choose=novie]')));
    await t.waitFor(() => t.q('[data-who=novie]')); assert.match(t.q('[data-who]').textContent, /Novie answers here/);
    await t.write('To her.'); await t.waitFor(() => t.q('[data-summary-fold]'));
    assert.equal(t.sent(HERS).length, 1); assert.equal(t.sent().length, 0); assert.match(t.answers()[0], /^Novie.*made-up answer of hers/); assert.ok(saved(t));
    assert.match(p.fileOf(localDay()), /\*\*Novie:\*\* She took it up/);
    await open(t, t.q('[data-who]')); await t.click(await t.waitFor(() => t.q('[data-choose=home]'))); await t.write('To the other one.'); await t.waitFor(() => t.qa('[data-summary-fold]').length === 2);
    assert.equal(t.sent().length, 1); assert.equal(t.sent(HERS).length, 1); assert.doesNotMatch(t.answers()[1], /^Novie/);
    await t.reload(); await t.waitFor(() => t.answers().length === 2 && t.qa('[data-summary-fold]').length === 2); assert.deepEqual(t.bubbles(), ['To her.', 'To the other one.']); assert.equal(t.qa('[data-by=novie]').length, 1);
  });
});

test('where she may not answer nothing of her is on the page, whatever was chosen before', async () => {
  const p = play();
  await diary(p, async (t) => { await t.write('Only the home model.'); await t.waitFor(() => t.q('[data-summary-fold]')); assert.equal(t.q('[data-who]'), null); assert.doesNotMatch(say(t), /Novie/); assert.equal(t.sent().length, 1); assert.deepEqual(p.st.at, []); }, { start });
});

for (const [code, line] of [['asleep', /Novie is asleep until \d.*She answers when she wakes up\./], ['behind', /She answers your message before this one first\./], ['kept', /Novie is just starting up again\. She answers afterwards\./]]) test(`${code}: said, the box stays free, the next message goes out, and the answer comes by itself`, async () => {
  const p = play({ novie: true }); p.st.next.push({ hers: { waits: code, ...(code === 'asleep' ? { until: until() } : {}) } }, { hers: { waits: 'behind' } });
  await diary(p, async (t) => {
    await t.write('Good night.'); await t.waitFor(() => waits(t)); assert.match(say(t), line); assert.ok(saved(t)); assert.equal(t.q('.composer .stop'), null); assert.ok(waits(t).querySelector('[data-take-back]')); assert.doesNotMatch(say(t), /No answer came|being written/);
    await t.write('And one more.'); await t.waitFor(() => t.qa('[data-novie-waits]').length === 2); assert.deepEqual(t.bubbles(), ['Good night.', 'And one more.']);
    await t.reload(); await t.waitFor(() => t.qa('[data-novie-waits]').length === 2); assert.match(say(t), line);
    const [first, second] = [...p.st.records.keys()]; p.goOn(first); p.goOn(second); await look(t);
    await t.waitFor(() => t.qa('[data-summary-fold]').length === 2); assert.equal(waits(t), null); assert.equal(t.sent(HERS).length, 2, 'sent once each'); assert.ok(!p.st.at.includes('follow'), 'no line for what waits');
  }, { start });
});

test('take it back: she no longer answers it, his words stay, and Try again asks her once more', async () => {
  const p = play({ novie: true }); p.st.next.push({ hers: { waits: 'asleep', until: until() } });
  await diary(p, async (t) => {
    await t.write('Forget it.'); await t.click((await t.waitFor(() => waits(t))).querySelector('[data-take-back]'));
    const note = await t.waitFor(() => t.q('[data-stopped]')); assert.match(note.textContent, /You took the message back from Novie\. Your words are saved\./); assert.deepEqual(t.bubbles(), ['Forget it.']);
    await t.click(note.querySelector('button')); await t.waitFor(() => t.q('[data-summary-fold]')); assert.equal(new Set(t.sent(HERS).map((b) => b.exchangeId)).size, 1); assert.equal(p.st.writes.length, 1);
  }, { start });
});

test('locked is no error: his words are saved, and it goes on after the unlock', async () => {
  const p = play({ novie: true, unlocked: false });
  await diary(p, async (t) => {
    await t.write('Behind the lock.'); await t.waitFor(() => t.q('[data-novie-waits=locked]'));
    assert.match(say(t), /Your words are saved\. Unlock Novie, then she answers\./); assert.ok(t.q('[data-diary-unlock]')); assert.equal(t.q('[role=alert]'), null); assert.ok(saved(t));
    p.st.unlocked = true; p.goOn([...p.st.records.keys()][0]); await look(t); await t.waitFor(() => t.q('[data-summary-fold]')); assert.ok(p.st.at.includes('read'), 'read at her address');
  }, { start });
});

test('sendAgain: the same message goes out once more by itself, the record\'s words and not the corrected ones; after that only when he presses', async () => {
  const p = play({ novie: true }); p.st.next.push({ hers: { sendAgain: true } }, { hers: { sendAgain: true } });
  await diary(p, async (t) => {
    await t.write('Did it arive?'); await t.waitFor(() => t.sent(HERS).length === 2); await t.settle(400); assert.equal(t.sent(HERS).length, 2, 'no loop');
    const [a, b] = t.sent(HERS); assert.deepEqual([a.exchangeId, a.entryDay, a.entryTime, a.message], [b.exchangeId, b.entryDay, b.entryTime, b.message]);
    assert.match(say(t), /haven’t reached Novie yet/); p.entry(a.exchangeId).me = 'Did it arrive?'; await look(t); await t.waitFor(() => t.bubbles()[0] === 'Did it arrive?');
    await t.click([...waits(t).querySelectorAll('button')].find((x) => /Try again/.test(x.textContent))); await t.waitFor(() => t.q('[data-summary-fold]')); assert.equal(t.sent(HERS)[2].message, 'Did it arive?'); assert.equal(p.st.writes.length, 1);
  }, { start });
});

test('her question: whole and as plain text, "Deny" goes her own way, and what ran out is said, after a reload too', async () => {
  const p = play({ novie: true }), asked = []; p.st.next.push({ hers: { card: card({ command: 'echo <b>made up</b>' }) } });
  const net = { tab: (url, _m, body) => { asked.push([url, body]); if (/approval$/.test(url)) { p.decided([...p.st.records.keys()][0], body.choice); return json({ choice: body.choice }); } return json({ code: 'away' }, 503); } };
  await diary(p, async (t) => {
    await t.write('Look for it.'); const ask = await t.waitFor(() => t.q('[data-novie-ask]')); assert.equal(ask.querySelector('pre').textContent, 'echo <b>made up</b>'); assert.equal(ask.querySelector('pre b'), null); assert.equal(t.q('.composer .stop'), null);
    await t.settle(700); await t.click(ask.querySelector('[data-novie-deny]')); await t.waitFor(() => !t.q('[data-novie-ask]'));
    assert.deepEqual(asked.filter(([u]) => /approval$/.test(u)).map(([, b]) => [b.step, b.choice, b.run, b.request, b.generation]), [['answer', 'deny', 'run_1', 'req_1', 1]]);
    assert.match(say(t), /You said no\. Nothing ran\./);
    p.decided([...p.st.records.keys()][0], 'expired'); await t.reload(); await t.waitFor(() => t.q('[data-novie-outcome=expired]')); assert.match(say(t), /You didn’t answer within 5 minutes, so she didn’t do it\./); assert.equal(t.q('[data-novie-ask]'), null);
  }, { start, net });
});

test('half a question is never shown with a button that allows it', async () => {
  const p = play({ novie: true }); p.st.next.push({ hers: { card: { ...card(), command: undefined } } });
  await diary(p, async (t) => { await t.write('Half.'); await t.waitFor(() => waits(t)); assert.equal(t.q('[data-novie-ask], [data-novie-allow]'), null); assert.match(say(t), /Novie asks for your OK first/); }, { start });
});

test('she is not switched on (any more): not saved, said so, and the home model gets the same message only when he presses', async () => {
  const p = play({ novie: true });
  await diary(p, async (t) => {
    p.st.novie = false; await t.write('Anybody there?'); const note = await t.waitFor(() => t.q('[data-not-saved=novieOff]')); assert.match(note.textContent, /Novie doesn’t answer in the Diary right now/); await t.settle(300); assert.equal(t.sent().length, 0); assert.ok(!saved(t));
    await t.click(note.querySelector('[data-ask-home]')); await t.waitFor(() => t.q('[data-summary-fold]')); assert.equal(t.sent()[0].exchangeId, t.sent(HERS)[0].exchangeId); assert.equal(p.st.writes.length, 1); assert.deepEqual(t.bubbles(), ['Anybody there?']);
  }, { start });
});

test('she could not be reached: his words are saved, Try again asks her and nobody else', async () => {
  const p = play({ novie: true }); p.st.next.push({ hers: { away: true } });
  await diary(p, async (t) => { await t.write('Hello?'); const note = await t.waitFor(() => t.q('[data-no-answer=novieAway]')); assert.match(note.textContent, /Your words are saved\. Novie couldn’t be reached\./); await t.click(note.querySelector('button')); await t.waitFor(() => t.q('[data-summary-fold]')); assert.equal(t.sent().length, 0); }, { start });
});

test('the label **Novie:**: hers is read as hers; a line of his that begins with it stays his, with an older label under it and when it is escaped', async () => {
  const day = localDay(), id = (n) => `0000000${n}-0000-4000-8000-000000000000`;
  const p = play({ days: { [day]: [
    { xid: id(1), time: '08:00', me: 'x', assistant: '', raw: `### 08:00\n\n**Me:** One.\n\n**Novie:** Her note.\n\n<!-- xid:${id(1)} -->\n` },
    { xid: id(2), time: '09:00', me: 'x', assistant: '', raw: `### 09:00\n\n**Me:** I dreamt.\n**Novie:** come here, she said.\n\n**Assistant:** A note.\n\n<!-- xid:${id(2)} -->\n` },
    { xid: id(3), time: '10:00', me: 'x', assistant: '', raw: `### 10:00\n\n**Me:** Again.\n\\*\\*Novie:** come here.\n\n**Novie:** Hers.\n\n<!-- xid:${id(3)} -->\n` }] } });
  await diary(p, async (t) => {
    await t.waitFor(() => t.bubbles().length === 3); assert.deepEqual(t.bubbles(), ['One.', 'I dreamt.\n**Novie:** come here, she said.', 'Again.\n**Novie:** come here.']);
    const notes = t.qa('[data-summary]').map((n) => n.textContent); assert.match(notes[0], /^Novie.*Her note\./); assert.doesNotMatch(notes[1], /Novie/); assert.match(notes[2], /^Novie.*Hers\./);
  });
});

test('the unlock is hers, from "Our talk": what goes wrong with it is said, and nothing is sent again', async () => {
  const p = play({ novie: true, unlocked: false }), net = { tab: () => json({ code: 'away' }, 503) };
  await diary(p, async (t) => {
    await t.write('Open up.'); const button = await t.waitFor(() => t.q('[data-diary-unlock]')); await t.click(button);
    const why = await t.waitFor(() => t.q('[data-novie-waits] [role=alert]')); assert.ok(why.textContent.trim().length > 10); assert.equal(t.sent(HERS).length, 1); assert.ok(t.requests.some((r) => r.url === '/api/novie-tab/unlock' && r.body.step === 'begin'));
  }, { start, net });
});

test('opening the Diary asks nobody for a finger', async () => {
  const p = play({ novie: true, unlocked: false });
  await diary(p, async (t) => { await t.settle(300); assert.ok(!t.requests.some((r) => /novie-tab\/(unlock|status)/.test(r.url))); }, { start });
});

test('back to the home model while something waits for Novie: that stays hers and is said, the next message goes to the home model, and her answer still comes', async () => {
  const p = play({ novie: true }); p.st.next.push({ hers: { waits: 'asleep', until: until() } });
  await diary(p, async (t) => {
    await t.write('For her.'); await t.waitFor(() => waits(t)); assert.equal(t.q('[data-novie-still]'), null);
    await open(t, t.q('[data-who]')); await t.click(await t.waitFor(() => t.q('[data-choose=home]')));
    assert.match((await t.waitFor(() => t.q('[data-novie-still]'))).textContent, /stays with her\. She still answers it\./); assert.ok(t.q('[data-novie-waits=asleep]'));
    await t.write('For the home model.'); await t.waitFor(() => t.q('[data-summary-fold]'));
    assert.deepEqual([t.sent(HERS).map((b) => b.message), t.sent().map((b) => b.message)], [['For her.'], ['For the home model.']]); assert.ok(waits(t), 'still hers');
    await t.reload(); await t.waitFor(() => waits(t) && t.q('[data-novie-still]')); assert.equal(t.q('[data-who]').dataset.who, 'home');
    p.goOn([...p.st.records.keys()][0]); await look(t); await t.waitFor(() => t.qa('[data-summary-fold]').length === 2);
    assert.match(t.answers()[0], /^Novie.*of hers/); assert.equal(t.q('[data-novie-still]'), null); assert.equal(t.sent(HERS).length, 1); assert.equal(t.sent().length, 1);
  }, { start });
});

test('a closed talk (signed out, another account) stops listening; words still on their way are not cut off, and nothing keeps running after them', async () => {
  await diary(play(), async (t) => {
    for (const sentYet of [true, false]) {
      const timers = new Set(), told = []; let go, cut = null, reads = 0; const held = new Promise((r) => { go = r; });
      const clock = { now: () => new Date(), later: (_run, ms) => { const timer = { ms }; timers.add(timer); return timer; }, cancel: (timer) => { timers.delete(timer); } };
      const api = { records: async () => { reads += 1; return { rows: [], all: true }; }, text: async () => '', words: async () => ({ kind: 'saved' }), stop: async () => { told.push('stop'); return true; }, edit: async () => 'saved',
        async *answer(_ask, signal) { cut = signal; if (!sentYet) await held; yield { type: 'saved', part: 'words' }; told.push('went on'); if (sentYet) await new Promise((r) => { signal.addEventListener('abort', r); }); } };
      const store = new Map(), talk = new t.data.DiaryTalk('u1', '2026-12-28', api, { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => { store.set(k, v); }, removeItem: (k) => { store.delete(k); } }, clock);
      assert.ok(talk.send('Made-up words.')); await t.settle(20); assert.equal(cut.aborted, false); assert.equal(timers.size, 1, 'it listens, with an end to it');
      const before = [...store.values()].join(), read = reads; talk.close(); await t.settle(20);
      if (!sentYet) { assert.equal(cut.aborted, false, 'HIS WORDS ARE CUT OFF ON THEIR WAY'); go(); await t.settle(20); }
      assert.equal(cut.aborted, true, 'nobody listens any more'); assert.deepEqual([...timers], [], 'no timer is left'); assert.equal([...store.values()].join(), before, 'a closed talk writes nothing');
      assert.ok(!told.includes('stop'), 'her answer is not stopped by it'); assert.equal(reads, read, 'and the day is not read again');
    }
  });
});

test('Try again pressed while the line of the failed answer is still open: it is asked again right after, once', async () => {
  await diary(play(), async (t) => {
    const asked = [], store = new Map(); let go; const held = new Promise((r) => { go = r; });
    const api = { records: async () => ({ rows: [], all: true }), text: async () => '', words: async () => ({ kind: 'saved' }), stop: async () => true, edit: async () => 'saved',
      async *answer(ask) { asked.push(ask.exchangeId); yield { type: 'saved', part: 'words' }; if (asked.length === 1) { yield { type: 'answer_failed', code: 'novieAway' }; await held; } else yield { type: 'done' }; } };
    const talk = new t.data.DiaryTalk('u1', '2026-12-28', api, { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => { store.set(k, v); }, removeItem: (k) => { store.delete(k); } }, { now: () => new Date(), later: () => ({}), cancel: () => {} });
    assert.ok(talk.send('Made-up words.', 'novie')); await t.settle(20); const id = asked[0]; assert.equal(talk.get().turns.find((x) => x.id === id).answerState, 'failed');
    talk.retry(id); talk.retry(id); await t.settle(20); assert.equal(asked.length, 1, 'not twice at the same time');
    go(); await t.settle(40); assert.deepEqual(asked, [id, id], 'THE PRESS IS LOST'); talk.close();
  });
});
