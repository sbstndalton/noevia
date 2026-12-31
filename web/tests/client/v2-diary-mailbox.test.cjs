'use strict';
// The Diary as a mailbox, on the page: he writes on while an answer is being made, and what waits gets one answer. Played server (qa/diary-talk-play.cjs), made-up text only.
const test = require('node:test');
const assert = require('node:assert/strict');
const { gate, diary, saved, say, play } = require('./v2-diary-talk-kit.cjs');

const stop = (t) => t.q('.composer .stop'), sendKey = (t) => t.q('.composer [data-control=send]');
const wait = (t) => t.q('[data-mail]');
const held = () => { const g = gate(); return { g, step: { hold: { answer: g.wait } } }; };

test('two more while she answers: saved at once, said to wait once, one answer under the last', async () => {
  const p = play({ quiet: 200 }), one = held(); p.st.next.push(one.step, { answer: 'One answer for both.' });
  await diary(p, async (t) => {
    await t.write('First.'); await t.waitFor(() => stop(t) && saved(t));
    assert.equal(sendKey(t), null, 'an empty box offers only Stop');
    await t.write('Second.'); await t.waitFor(() => wait(t)?.dataset.mail === '1'); assert.match(wait(t).textContent, /This message is read next/);
    assert.equal(t.box().value, ''); assert.ok(stop(t), 'the first is still being answered');
    await t.write('Third.'); await t.waitFor(() => wait(t)?.dataset.mail === '2');
    assert.equal(t.qa('[data-mail]').length, 1); assert.match(wait(t).textContent, /2 messages are waiting\. They get one answer/);
    assert.deepEqual([p.st.writes.map((w) => w.me), p.st.asked.length, t.qa('[data-no-answer]').length], [['First.', 'Second.', 'Third.'], 1, 0]);
    one.g.open();
    await t.waitFor(() => say(t).includes('One answer for both.'), { what: 'the answer comes by itself' });
    await t.waitFor(() => !wait(t) && !stop(t));
    assert.deepEqual([p.st.asked.length, p.st.asked[1].with.length, t.bubbles()], [2, 1, ['First.', 'Second.', 'Third.']]);
    assert.equal(t.qa('[data-no-answer], [data-stopped], [role=alert]').length, 0);
    const order = t.qa('[data-turn], [data-role=assistant]').map((n) => n.dataset.role); assert.deepEqual(order, ['user', 'assistant', 'user', 'user', 'assistant']);
  });
});

test('a reload and another device while they wait: the same is said, and the answer comes', async () => {
  for (const how of ['reload', 'device']) {
    const p = play({ quiet: 150 }), one = held(); p.st.next.push(one.step, { answer: 'For both.' });
    await diary(p, async (t) => {
      await t.write('First.'); await t.waitFor(() => saved(t)); await t.write('Second.'); await t.write('Third.'); await t.waitFor(() => wait(t)?.dataset.mail === '2');
      await t[how](); await t.waitFor(() => wait(t)?.dataset.mail === '2');
      one.g.open(); await t.waitFor(() => say(t).includes('For both.') && !wait(t));
      assert.deepEqual([p.st.writes.length, p.st.asked.length], [3, 2]);
    });
  }
});

test('Stop ends what is being written, and is said once for all it was for', async () => {
  const p = play({ quiet: 30 }), one = held(), two = held(); p.st.next.push(one.step, two.step);
  await diary(p, async (t) => {
    await t.write('First.'); await t.waitFor(() => saved(t)); await t.write('Second.'); await t.write('Third.'); await t.waitFor(() => wait(t)?.dataset.mail === '2');
    one.g.open(); await t.waitFor(() => p.st.asked.length === 2 && stop(t) && !wait(t), { what: 'the second answer is followed, with Stop' });
    await t.click(stop(t)); await t.waitFor(() => t.q('[data-stopped]'));
    assert.equal(t.qa('[data-stopped]').length, 1); assert.equal(stop(t), null);
  });
});

test('no answer came and the server tries again: it says so', async () => {
  const p = play(); p.st.next.push({ fail: { code: 'contextFailed' }, again: true });
  await diary(p, async (t) => { await t.write('Hello?'); await t.waitFor(() => /tried again by itself/.test(t.q('[data-no-answer]')?.textContent ?? '')); });
});

test('Enter pressed twice while she answers is one message, and the same words later are another', async () => {
  const p = play({ quiet: 5_000 }), one = held(); p.st.next.push(one.step);
  await diary(p, async (t) => {
    await t.write('First.'); await t.waitFor(() => saved(t)); await t.setValue(t.box(), 'Yes.');
    const press = () => t.box().dispatchEvent(new t.w.KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
    await t.act(async () => { press(); press(); }); await t.waitFor(() => p.st.writes.length === 2); await t.settle(50);
    assert.equal(p.st.writes.length, 2);
    await t.write('Yes.'); await t.waitFor(() => p.st.writes.length === 3); one.g.open();
  });
});

test('that he writes on is told while something waits, seldom, and never what', async () => {
  const p = play({ quiet: 5_000 }), one = held(); p.st.next.push(one.step);
  await diary(p, async (t) => {
    await t.setValue(t.box(), 'Begun'); await t.settle(30); assert.equal(p.st.typing, 0, 'nothing waits: nothing is told');
    await t.write('First.'); await t.waitFor(() => saved(t));
    for (const w of ['a', 'ab', 'a secret']) await t.setValue(t.box(), w);
    await t.waitFor(() => p.st.typing === 1); await t.settle(30); assert.equal(p.st.typing, 1);
    assert.ok(!JSON.stringify(t.requests.filter((r) => r.body?.typing)).includes('secret')); one.g.open();
  });
});
