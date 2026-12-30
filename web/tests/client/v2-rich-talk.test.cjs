'use strict';
// Inline rich cards in Novie's answers (src/v2/lib/novie-cards.ts, surfaces/NovieCards.tsx, NovieChat.tsx, NovieTasks.tsx, NovieWords.tsx, next/chat/MessageActs.tsx).
// Tests all eight points of RICH-TALK.md plus the door rules (streaming raw text, aside, cut:true, MEDIA:/data: stripping) and includes planted-fault-catching assertions for points 2, 3, and 5.
// Made-up words only; no network.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const fence = (obj, lang = 'noevia-card', mark = '```') => `${mark}${lang}\n${typeof obj === 'string' ? obj : JSON.stringify(obj, null, 2)}\n${mark}`;

const CARDS = {
  checklist: { v: 1, nodes: [{ type: 'checklist', id: 'prep', title: 'Garden prep', items: [{ id: 'a', label: 'Check soil', checked: true }, { id: 'b', label: 'Water beds' }] }], fallback: 'Garden prep: [x] Check soil, [ ] Water beds' },
  chart: { v: 1, nodes: [{ type: 'chart', kind: 'bar', title: 'Rain this week', xLabel: 'Day', yLabel: 'mm', unit: 'mm', points: [{ label: 'Mon', value: 4 }, { label: 'Tue', value: 12 }, { label: 'Wed', value: 2 }], summary: 'Rain peaked on Tuesday at 12 mm.' }], fallback: 'Rain peaked on Tuesday at 12 mm.' },
  table: { v: 1, nodes: [{ type: 'table', title: 'Seed packets', columns: [{ id: 'n', label: 'Seed' }, { id: 'd', label: 'Days', align: 'right' }], rows: [['Basil', '14'], ['Thyme', '21']] }], fallback: 'Basil 14 days, Thyme 21 days.' },
  progress: { v: 1, nodes: [{ type: 'progress', title: 'Bench build', steps: [{ label: 'Cut timber', state: 'done' }, { label: 'Sand edges', state: 'active' }, { label: 'Apply oil', state: 'pending' }] }], fallback: 'Bench build: Cut timber done, Sand edges active, Apply oil pending.' },
  keyvalue: { v: 1, nodes: [{ type: 'keyvalue', title: 'Greenhouse', rows: [{ key: 'Morning', value: '18 C' }, { key: 'Afternoon', value: '24 C' }] }], fallback: 'Greenhouse: Morning 18 C, Afternoon 24 C.' },
  diagram: { v: 1, nodes: [{ type: 'diagram', title: 'Watering flow', nodes: [{ id: 't', label: 'Tank' }, { id: 'p', label: 'Pump' }, { id: 'b', label: 'Beds' }], edges: [{ from: 't', to: 'p', label: 'hose' }, { from: 'p', to: 'b', label: 'drip' }], summary: 'Tank feeds pump, pump feeds beds.' }], fallback: 'Tank -> Pump -> Beds.' },
};

test('point 1 & 2: all six allowed card types validate and draw; choices, confirm, and form are refused to plain words', async () => {
  const { parseNovieCards } = await server.ssrLoadModule('/src/v2/lib/novie-cards.ts');
  for (const [name, spec] of Object.entries(CARDS)) {
    const parts = parseNovieCards(`Intro.\n\n${fence(spec)}\n\nOutro.`);
    assert.equal(parts.length, 3, name);
    assert.equal(parts[0].kind, 'md');
    assert.equal(parts[1].kind, 'card', `${name} renders as card`);
    assert.equal(parts[1].hasChecklist, name === 'checklist');
    assert.equal(parts[2].kind, 'md');
  }
  const disallowed = [
    { v: 1, nodes: [{ type: 'choices', id: 'c1', mode: 'single', prompt: 'Pick one', options: [{ id: 'a', label: 'One' }, { id: 'b', label: 'Two' }] }], fallback: 'Pick one: One or Two' },
    { v: 1, nodes: [{ type: 'confirm', id: 'cf1', question: 'Run the fan?', yesLabel: 'Yes', noLabel: 'No' }], fallback: 'Run the fan? Yes or No' },
    { v: 1, nodes: [{ type: 'form', id: 'f1', title: 'Notes', fields: [{ id: 'n', kind: 'text', label: 'Label' }] }], fallback: 'Notes form' },
  ];
  for (const bad of disallowed) {
    const parts = parseNovieCards(fence(bad));
    assert.equal(parts.length, 1);
    assert.equal(parts[0].kind, 'plain', `${bad.nodes[0].type} must NOT render as a card`);
    assert.equal(parts[0].text, bad.fallback);
    assert.ok(!parts[0].text.includes('"type"'));
  }
});

test('point 3: invalid JSON, unknown type, too large, and 5th+ card fall back to plain words, never raw JSON', async () => {
  const { parseNovieCards } = await server.ssrLoadModule('/src/v2/lib/novie-cards.ts');
  const broken = parseNovieCards(fence('{"v":1,"nodes":[{"type":"chart","fallback":"Rain summary"'));
  assert.equal(broken[0].kind, 'plain');
  assert.ok(!broken[0].text.includes('{'));

  const unknown = parseNovieCards(fence({ v: 1, nodes: [{ type: 'mystery' }], fallback: 'Plain note.' }));
  assert.equal(unknown[0].kind, 'plain');
  assert.equal(unknown[0].text, 'Plain note.');

  const huge = parseNovieCards(fence({ v: 1, nodes: [{ type: 'keyvalue', rows: [{ key: 'k', value: 'x'.repeat(17000) }] }], fallback: 'Very long card.' }));
  assert.equal(huge[0].kind, 'plain');
  assert.equal(huge[0].text, 'Very long card.');

  const five = Array.from({ length: 5 }, (_, i) => fence({ v: 1, nodes: [{ type: 'keyvalue', title: `Card ${i + 1}`, rows: [{ key: 'k', value: 'v' }] }], fallback: `Fallback ${i + 1}` })).join('\n\n');
  const parts = parseNovieCards(five);
  assert.equal(parts.filter((p) => p.kind === 'card').length, 4);
  const fifth = parts.find((p) => p.kind === 'plain');
  assert.ok(fifth);
  assert.equal(fifth.text, 'Fallback 5');
});

test('point 4 & door rules: streaming shows quiet line, cut:true and MEDIA:/data: become plain words', async () => {
  const { parseNovieCards } = await server.ssrLoadModule('/src/v2/lib/novie-cards.ts');
  // Unfinished streaming chart block: quiet line, no JSON.
  const partial = parseNovieCards('Looking at it:\n```noevia-card\n{"v":1,"nodes":[{"type":"chart"', { streaming: true });
  assert.equal(partial[1].kind, 'drawing');
  assert.equal(partial[1].hint, 'chart');
  // Complete block while still streaming: STILL quiet line until final reply.
  const midStream = parseNovieCards(fence(CARDS.table), { streaming: true });
  assert.equal(midStream[0].kind, 'drawing');
  assert.equal(midStream[0].hint, 'table');
  // Disallowed type hint never leaks as "choices".
  const midBad = parseNovieCards('```noevia-card\n{"v":1,"nodes":[{"type":"choices"', { streaming: true });
  assert.equal(midBad[0].kind, 'drawing');
  assert.equal(midBad[0].hint, null);
  // Cut message (512 KB cut:true): plain words, never a drawn card or raw JSON.
  const cutMsg = parseNovieCards(fence(CARDS.keyvalue), { cut: true });
  assert.equal(cutMsg[0].kind, 'plain');
  assert.equal(cutMsg[0].text, CARDS.keyvalue.fallback);
  // Unclosed fence when NOT streaming: plain words, never raw JSON.
  const unclosed = parseNovieCards('```noevia-card\n{"v":1,"fallback":"Half written card"');
  assert.equal(unclosed[0].kind, 'plain');
  assert.equal(unclosed[0].text, 'Half written card');
  // MEDIA: and data: image inside JSON strings: refused to plain words with tokens stripped.
  const withMedia = parseNovieCards(fence({ v: 1, nodes: [{ type: 'keyvalue', rows: [{ key: 'Pic', value: 'MEDIA:/tmp/x.png' }] }], fallback: 'Photo MEDIA:/tmp/x.png here.' }));
  assert.equal(withMedia[0].kind, 'plain');
  assert.ok(!withMedia[0].text.includes('MEDIA:'));
  const withData = parseNovieCards(fence({ v: 1, nodes: [{ type: 'keyvalue', rows: [{ key: 'Pic', value: 'data:image/png;base64,AAAA' }] }], fallback: 'Inline data:image/png;base64,AAAA stripped.' }));
  assert.equal(withData[0].kind, 'plain');
  assert.ok(!/data:image/i.test(withData[0].text));
});

test('point 5: quotes and cards nested inside another fenced block never turn into cards', async () => {
  const { parseNovieCards } = await server.ssrLoadModule('/src/v2/lib/novie-cards.ts');
  const quoted = `> ${fence(CARDS.keyvalue).split('\n').join('\n> ')}`;
  assert.deepEqual(parseNovieCards(quoted).map((p) => p.kind), ['md']);

  const nested = `\`\`\`\`markdown\n${fence(CARDS.chart)}\n\`\`\`\``;
  assert.deepEqual(parseNovieCards(nested).map((p) => p.kind), ['md']);
});

test('point 7: novieMessagePlainText returns plain words for Copy/Quote/screen reader, never JSON', async () => {
  const { novieMessagePlainText } = await server.ssrLoadModule('/src/v2/lib/novie-cards.ts');
  const text = `Before.\n\n${fence(CARDS.table)}\n\nAfter.`;
  const plain = novieMessagePlainText(text);
  assert.equal(plain, 'Before.\n\nBasil 14 days, Thyme 21 days.\n\nAfter.');
  assert.ok(!plain.includes('noevia-card'));
  assert.ok(!plain.includes('{'));
});

test('point 6: checklist renders local-only note and saves ticks locally across reply->history id change, different days, and distinct asides', () => withDom(server, {}, async (d) => {
  const { NovieRichText } = await d.ssr('/src/v2/surfaces/NovieCards.tsx');
  const today = '2026-12-30T15:00:00Z';
  const yesterday = '2026-12-29T15:00:00Z';
  // Same card first arrived as a fresh reply (at = today), tick the second box.
  await d.mount(d.React.createElement(NovieRichText, { text: fence(CARDS.checklist), at: today }));
  assert.ok(d.q('[data-novie-card="checklist"]'));
  assert.match(d.q('[data-novie-card-local]')?.textContent || '', /this device only/i);
  const boxes = d.qa('input[type="checkbox"]');
  assert.equal(boxes.length, 2);
  assert.equal(boxes[0].checked, true);
  assert.equal(boxes[1].checked, false);
  await d.click(boxes[1]);
  assert.equal(d.qa('input[type="checkbox"]')[1].checked, true);
  // Same card reloaded from history (same day, different message id — uiId doesn't depend on messageId).
  await d.mount(null);
  await d.mount(d.React.createElement(NovieRichText, { text: fence(CARDS.checklist), at: '2026-12-30T15:00:05Z' }));
  assert.equal(d.qa('input[type="checkbox"]')[1].checked, true, 'tick survives reload from reply to history');
  // Same list on a different day does NOT inherit today's ticks.
  await d.mount(null);
  await d.mount(d.React.createElement(NovieRichText, { text: fence(CARDS.checklist), at: yesterday }));
  assert.equal(d.qa('input[type="checkbox"]')[1].checked, false, 'yesterday list stays separate');
  // Two different lists in two asides on the same day, swapped straight over each other WITHOUT unmounting in between, never share ticks.
  await d.mount(d.React.createElement(NovieRichText, { text: fence(CARDS.checklist), at: today }));
  assert.equal(d.qa('input[type="checkbox"]')[1].checked, true, 'first list has its tick on today');
  const otherList = { v: 1, nodes: [{ type: 'checklist', id: 'shed', title: 'Shed check', items: [{ id: 'x', label: 'Lock door' }, { id: 'y', label: 'Sweep floor' }] }], fallback: 'Shed check' };
  await d.mount(d.React.createElement(NovieRichText, { text: fence(otherList), at: today }));
  assert.equal(d.qa('input[type="checkbox"]')[0].checked, false, 'second aside list starts clean');
  assert.equal(d.qa('input[type="checkbox"]')[1].checked, false, 'second aside list does not inherit first list tick');
}));

test('broken JSON or unknown card with only a title shows the title AND the card-could-not-be-shown note; inline triple backticks do not swallow following cards', () => withDom(server, {}, async (d) => {
  const { NovieRichText } = await d.ssr('/src/v2/surfaces/NovieCards.tsx');
  await d.mount(d.React.createElement(NovieRichText, { text: fence('{"v":1,"nodes":[{"type":"chart","title":"Water use", broken') }));
  const plainText = d.q('[data-novie-card="plain"]')?.textContent || '';
  assert.ok(plainText.includes('Water use'), plainText);
  assert.ok(plainText.includes('This card couldn’t be shown.'), plainText);

  // Valid JSON with an unknown card type and only a title must also append novie.card.bad.
  await d.mount(d.React.createElement(NovieRichText, { text: fence({ v: 1, nodes: [{ type: 'mystery', title: 'Water use' }] }) }));
  const mysteryText = d.q('[data-novie-card="plain"]')?.textContent || '';
  assert.ok(mysteryText.includes('Water use'), mysteryText);
  assert.ok(mysteryText.includes('This card couldn’t be shown.'), mysteryText);

  // Inline triple-backtick span on one line must NOT open a fenced code block.
  await d.mount(null);
  await d.mount(d.React.createElement(NovieRichText, { text: `Use \`\`\`one line\`\`\` here:\n\n\`\`\`one line\`\`\`\n\n${fence(CARDS.keyvalue)}`, at: '2026-12-30T15:00:00Z' }));
  assert.ok(d.q('[data-novie-card="keyvalue"] dl'), 'card after inline triple-backtick line still draws');
}));

test('NovieRichText renders all six cards, quiet streaming line, and never Allow/Deny/Submit controls for disallowed specs', () => withDom(server, {}, async (d) => {
  const { NovieRichText } = await d.ssr('/src/v2/surfaces/NovieCards.tsx');
  const all = Object.values(CARDS).slice(0, 4).map((c) => fence(c)).join('\n\n');
  await d.mount(d.React.createElement(NovieRichText, { text: all, messageId: 'm_four' }));
  assert.equal(d.qa('[data-genui]').length, 4);
  assert.ok(d.q('[data-novie-card="checklist"]'));
  assert.ok(d.q('[data-novie-card="chart"] svg'));
  assert.ok(d.q('[data-novie-card="table"] table'));
  assert.ok(d.q('[data-novie-card="progress"] ol'));

  await d.mount(d.React.createElement(NovieRichText, { text: `${fence(CARDS.keyvalue)}\n\n${fence(CARDS.diagram)}`, messageId: 'm_two' }));
  assert.ok(d.q('[data-novie-card="keyvalue"] dl'));
  assert.ok(d.q('[data-novie-card="diagram"] svg'));

  // Disallowed choices card produces zero buttons/radios/inputs.
  const choices = { v: 1, nodes: [{ type: 'choices', id: 'q', mode: 'single', prompt: 'Pick', options: [{ id: 'a', label: 'A' }, { id: 'b', label: 'B' }] }], fallback: 'Pick A or B' };
  await d.mount(d.React.createElement(NovieRichText, { text: fence(choices), messageId: 'm_no' }));
  assert.equal(d.qa('[data-genui], button, input').length, 0);
  assert.equal(d.q('[data-novie-card="plain"]')?.textContent, 'Pick A or B');

  // Streaming chart shows quiet status line and zero JSON.
  await d.mount(d.React.createElement(NovieRichText, { text: '```noevia-card\n{"v":1,"nodes":[{"type":"chart"', messageId: 'live', streaming: true }));
  assert.equal(d.q('[data-novie-card="drawing"]')?.textContent, 'Drawing a chart…');
  assert.ok(!d.w.document.body.textContent.includes('{"v":1'));
}));

test('chat & tasks: his message never renders a card; her aside draws cards cleanly; Copy/Quote get plain words', () => withDom(server, {}, async (d) => {
  const { novieMessagePlainText } = await d.ssr('/src/v2/lib/novie-cards.ts');
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
  const { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx');
  const ago = (m) => new Date(Date.now() - m * 60000).toISOString().replace(/\.\d+/, '');
  let copied = '';
  d.w.navigator.clipboard = { writeText: async (s) => { copied = s; } };
  const messages = [
    { message: 'm_1', at: ago(10), who: 'him', text: fence(CARDS.table), cut: false, pictures: 0 },
    { message: 'm_2', at: ago(5), who: 'novie', text: `Here:\n\n${fence(CARDS.table)}`, cut: false, pictures: 0 },
  ];
  const deps = {
    fetch: async (url) => {
      const p = url.replace('/api/novie-tab', '');
      if (p === '/status') return new Response(JSON.stringify({ unlocked: true, until: ago(-300), novie: 'awake', wakes: null, runs: [], waiting: [], approval: null }), { status: 200 });
      if (p.startsWith('/history')) return new Response(JSON.stringify({ messages, older: null }), { status: 200 });
      return new Response(JSON.stringify({ event: 'error', code: 'not_found', retry_after: null }), { status: 409 });
    },
    touch: async () => ({}), make: async () => ({}), uuid: () => 'u1', tab: () => 't1', now: () => Date.now(), later: () => () => {}, visible: () => true, opening: { take: () => false, still: () => false },
  };
  const tab = new NovieTab('u1', deps);
  d.w.IntersectionObserver = global.IntersectionObserver = class { observe() {} unobserve() {} disconnect() {} };
  await d.mount(d.React.createElement(NovieChat, { tab }));
  await d.waitFor(() => d.q('[data-novie-tab]')?.dataset.novieTab === 'open', { what: 'open chat' });
  await d.settle(50);
  // His message renders literal text, never a card.
  const him = d.q('[data-novie-him]');
  assert.ok(him.textContent.includes('noevia-card'));
  assert.equal(him.querySelector('[data-genui]'), null);
  // Her message renders exactly one card (the table).
  assert.equal(d.qa('[data-novie-said] [data-genui]').length, 1);
  // Copy button copies plain words, never JSON.
  const herCopy = d.q('[data-novie-message="m_2"] [data-novie-copy]');
  assert.ok(herCopy, 'copy button on her message');
  await d.click(herCopy);
  await d.settle(20);
  assert.equal(copied, novieMessagePlainText(messages[1].text));
  assert.ok(!copied.includes('noevia-card'));
  assert.ok(!copied.includes('{'));
}));

test('door contract: streaming raw text, aside card, cut:true, and MEDIA:/data: stripping through NovieChat', () => withDom(server, {}, async (d) => {
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
  const { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx');
  const ago = (m) => new Date(Date.now() - m * 60000).toISOString().replace(/\.\d+/, '');
  let pushEvent;
  let closeStream;
  const encoder = new TextEncoder();
  const finalText = `Done:\n\n${fence(CARDS.chart)}`;
  let historyMessages = [];
  const deps = {
    fetch: async (url) => {
      const p = url.replace('/api/novie-tab', '');
      if (p === '/status') return new Response(JSON.stringify({ unlocked: true, until: ago(-300), novie: 'awake', wakes: null, runs: [], waiting: [], approval: null }), { status: 200 });
      if (p.startsWith('/history')) return new Response(JSON.stringify({ messages: historyMessages, older: null }), { status: 200 });
      if (p === '/send') {
        const stream = new ReadableStream({
          start(controller) {
            pushEvent = (obj) => controller.enqueue(encoder.encode(`data: ${JSON.stringify(obj)}\n\n`));
            closeStream = () => controller.close();
          },
        });
        return new Response(stream, { status: 200, headers: { 'content-type': 'text/event-stream' } });
      }
      return new Response(JSON.stringify({ event: 'error', code: 'not_found', retry_after: null }), { status: 409 });
    },
    touch: async () => ({}), make: async () => ({}), uuid: () => 'u_stream', tab: () => 't1', now: () => Date.now(), later: () => () => {}, visible: () => true, opening: { take: () => false, still: () => false },
  };
  const tab = new NovieTab('u1', deps);
  d.w.IntersectionObserver = global.IntersectionObserver = class { observe() {} unobserve() {} disconnect() {} };
  await d.mount(d.React.createElement(NovieChat, { tab }));
  await d.waitFor(() => d.q('[data-novie-tab]')?.dataset.novieTab === 'open', { what: 'open chat' });
  let sending;
  await d.act(async () => { tab.type('Show chart'); sending = tab.send(); });
  await d.waitFor(() => typeof pushEvent === 'function', { what: 'stream started' });
  // Accepted run, then aside card before a tool call draws right inside .nt-aside.
  await d.act(async () => { pushEvent({ event: 'accepted', run: 'r_stream' }); pushEvent({ event: 'aside', text: fence(CARDS.keyvalue) }); await d.settle(20); });
  assert.ok(d.q('.nt-aside [data-novie-card="keyvalue"]'), 'aside renders valid card');
  // Streaming raw text with unfinished chart block shows quiet line, zero JSON.
  await d.act(async () => { pushEvent({ event: 'text', add: 'Working:\n```noevia-card\n{"v":1,"nodes":[{"type":"chart"' }); await d.settle(20); });
  assert.equal(d.q('[data-novie-live] [data-novie-card="drawing"]')?.textContent, 'Drawing a chart…');
  assert.ok(!d.q('[data-novie-live]').textContent.includes('{"v":1'));
  // Final reply with full chart draws the chart card cleanly (both before and after history refresh).
  historyMessages = [{ message: 'm_final', at: ago(0), who: 'novie', text: finalText, cut: false, pictures: 0 }];
  await d.act(async () => { pushEvent({ event: 'reply', run: 'r_stream', result: 'completed', text: finalText, cut: false, pictures: 0 }); await d.settle(20); });
  assert.ok(d.q('[data-line="reply-r_stream"] [data-novie-card="chart"] svg'), `final reply draws chart card: ${d.q('[data-novie-tab]')?.innerHTML?.slice(0, 600)}`);
  await d.act(async () => { closeStream(); await sending; await d.settle(30); });
  assert.ok(d.q('[data-novie-said="completed"] [data-novie-card="chart"] svg'), 'chart card stays after history refresh');
}));

test('chart width: <=8 points fit the card width without wide scroll; >8 points scroll with all bars intact and x-label centered outside', () => withDom(server, {}, async (d) => {
  const { NovieRichText } = await d.ssr('/src/v2/surfaces/NovieCards.tsx');
  await d.mount(d.React.createElement(NovieRichText, { text: fence(CARDS.chart), at: '2026-12-30T12:00:00Z' }));
  await d.settle(20);
  const shortSvg = d.q('[data-novie-card="chart"] svg');
  assert.equal(shortSvg.hasAttribute('data-chart-wide'), false, '<=8 points fit without wide scroll');
  const shortWrap = shortSvg.parentElement;
  assert.equal(shortWrap.getAttribute('role'), null, 'fitting chart does not announce scroll group');
  assert.equal(shortWrap.hasAttribute('tabindex'), false, 'fitting chart is not a wasted Tab stop');
  assert.equal(d.qa('[data-novie-card="chart"] rect').length, 3);
  const xLabel = d.q('[data-chart-xlabel]');
  assert.ok(xLabel && !xLabel.closest('[role="group"]'), 'x-axis label sits outside the scroll container');
  assert.equal(xLabel.textContent, 'Day');

  const wide = {
    v: 1,
    nodes: [{
      type: 'chart',
      kind: 'bar',
      title: 'Yearly rain',
      xLabel: 'Month',
      yLabel: 'mm',
      unit: 'mm',
      points: Array.from({ length: 12 }, (_, i) => ({ label: `Month-${i + 1}`, value: (i + 1) * 3 })),
      summary: 'Monthly totals.',
    }],
    fallback: 'Monthly totals.',
  };
  await d.mount(d.React.createElement(NovieRichText, { text: fence(wide), at: '2026-12-30T12:00:00Z' }));
  await d.settle(20);
  const wideSvg = d.q('[data-novie-card="chart"] svg');
  assert.equal(wideSvg.hasAttribute('data-chart-wide'), true, '>8 points scroll inside the card');
  assert.equal(d.qa('[data-novie-card="chart"] rect').length, 12, 'all 12 bars drawn, never cut');
  assert.equal(d.q('[data-chart-scroll]').hasAttribute('data-chart-scroll'), true);
}));

test('tasks: her task answer renders cards, his task line stays literal text, and cut:true renders plain words', () => withDom(server, {}, async (d) => {
  const { Talk } = await d.ssr('/src/v2/surfaces/NovieTasks.tsx');
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
  const ago = (m) => new Date(Date.now() - m * 60000).toISOString().replace(/\.\d+/, '');
  const tab = new NovieTab('u1', {
    fetch: async () => new Response('{}', { status: 404 }),
    touch: async () => ({}), make: async () => ({}), uuid: () => 'u_t', tab: () => 't1', now: () => Date.now(), later: () => () => {}, visible: () => true, opening: { take: () => false, still: () => false },
  });
  const task = {
    task: 't_1', title: 'Garden', state: 'ready', since: Date.now(), round: 1, older: false, result: '', cut: false,
    choices: [], question: null, why: null, allowed: null, stopping: false,
    can: { reply: true, stop: false, done: true, retry: false },
    talk: [
      { id: 'l1', who: 'him', at: ago(5), text: fence(CARDS.table), cut: false, made: [] },
      { id: 'l2', who: 'novie', at: ago(4), text: `Here:\n\n${fence(CARDS.progress)}`, cut: false, made: [] },
      { id: 'l3', who: 'novie', at: ago(2), text: fence(CARDS.keyvalue), cut: true, made: [] },
    ],
  };
  await d.mount(d.React.createElement(Talk, { task, store: tab.tasks, tab, older: false }));
  await d.settle(30);
  assert.equal(d.q('[data-entry="l1"] [data-genui]'), null, 'his task line never draws a card');
  assert.ok(d.q('[data-entry="l2"] [data-novie-card="progress"]'), `her task answer draws card (got: ${d.q('[data-entry="l2"]')?.outerHTML || 'MISSING'})`);
  assert.ok(d.q('[data-entry="l3"] [data-novie-card="plain"]'), `cut task line falls back to plain words (got: ${d.q('[data-entry="l3"]')?.outerHTML || 'MISSING'})`);
}));

