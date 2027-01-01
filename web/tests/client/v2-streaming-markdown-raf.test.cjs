'use strict';
// Verification & benchmark suite for pure-web streaming markdown zero-remount,
// incremental closed-block memoization, MathSpan sync cache, rAF coalescing,
// and settled-row CSS containment.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { performance } = require('node:perf_hooks');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

const ROOT = path.resolve(__dirname, '../..');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

test('DOM_REMOUNTS: streaming code block (20 lines), GFM table (15 rows), and blockquote (8 lines) keep exact DOM identity (0 remounts)', async () => {
  await withDom(server, { handler: () => undefined }, async (d) => {
    const { React, ssr, mount, q } = d;
    const { MarkdownPreview } = await ssr('/src/shared/markdown-preview.tsx');

    const codeLines = ['```ts', ...Array.from({ length: 20 }, (_, i) => `const x${i} = ${i};`)];
    const tableLines = ['| Col A | Col B | Col C |', '| --- | --- | --- |', ...Array.from({ length: 15 }, (_, i) => `| r${i}a | r${i}b | r${i}c |`)];
    const quoteLines = Array.from({ length: 8 }, (_, i) => `> Quoted line ${i + 1}`);

    await mount(React.createElement(MarkdownPreview, { text: codeLines[0], autolink: true }));
    const pre0 = q('pre');
    assert.ok(pre0, 'initial <pre> exists');
    let codeRemounts = 0;
    let text = codeLines[0];
    for (let i = 1; i < codeLines.length; i += 1) {
      text += '\n' + codeLines[i];
      await mount(React.createElement(MarkdownPreview, { text, autolink: true }));
      if (q('pre') !== pre0) codeRemounts += 1;
    }
    assert.equal(codeRemounts, 0, `expected 0 <CodeBlock> remounts across 20 streamed lines, got ${codeRemounts}`);

    text += '\n```\n\n' + tableLines[0] + '\n' + tableLines[1];
    await mount(React.createElement(MarkdownPreview, { text, autolink: true }));
    const table0 = q('.md-table-wrap');
    assert.ok(table0, 'initial .md-table-wrap exists');
    let tableRemounts = 0;
    for (let i = 2; i < tableLines.length; i += 1) {
      text += '\n' + tableLines[i];
      await mount(React.createElement(MarkdownPreview, { text, autolink: true }));
      if (q('.md-table-wrap') !== table0) tableRemounts += 1;
    }
    assert.equal(tableRemounts, 0, `expected 0 <ScrollTable> remounts across 15 streamed rows, got ${tableRemounts}`);

    text += '\n\n' + quoteLines[0];
    await mount(React.createElement(MarkdownPreview, { text, autolink: true }));
    const quote0 = q('blockquote');
    assert.ok(quote0, 'initial <blockquote> exists');
    let quoteRemounts = 0;
    for (let i = 1; i < quoteLines.length; i += 1) {
      text += '\n' + quoteLines[i];
      await mount(React.createElement(MarkdownPreview, { text, autolink: true }));
      if (q('blockquote') !== quote0) quoteRemounts += 1;
    }
    assert.equal(quoteRemounts, 0, `expected 0 <blockquote> remounts across 8 streamed lines, got ${quoteRemounts}`);
    console.log('DOM_REMOUNTS: code=0/20 table=0/15 blockquote=0/8 total=0 (was 43)');
    await mount(null);
  });
});

test('EQUIVALENCE: rendered HTML covers headings, escaped Diary markers, code, math, tables with <br>, lists, autolink, wikiLink, internalLink, comments', async () => {
  await withDom(server, { handler: () => undefined }, async (d) => {
    const { React, ssr } = d;
    const { renderToStaticMarkup } = require('react-dom/server');
    const { MarkdownPreview } = await ssr('/src/shared/markdown-preview.tsx');

    const sample = [
      '# H1',
      '## H2',
      '### H3',
      '#### H4',
      '##### H5',
      '###### H6',
      '\\### literal heading',
      'Escaped \\*\\*bold\\*\\* and <\\!-- comment',
      '<!-- real hidden comment -->',
      'Visit https://example.com/path_(1).',
      'Read [[Daily Note|Today]] and [Internal](note:123) and [Safe](https://example.org)',
      '```js',
      'console.log("hi");',
      '```',
      '$$',
      'E = mc^2',
      '$$',
      'Inline math $a+b$ here.',
      '| A | B |',
      '| --- | --- |',
      '| line1<br>line2 | `code<br>span` |',
      '- bullet',
      '  - nested',
      '- [x] done',
      '- [ ] todo',
      '1. ordered',
      '> quoted line 1',
      '>',
      '> quoted line 2',
      '---',
    ].join('\n');

    const html = renderToStaticMarkup(React.createElement(MarkdownPreview, {
      text: sample,
      autolink: true,
      wikiLink: ({ target, alias }) => ({ href: `#/note/${encodeURIComponent(target)}`, onClick: () => undefined }),
      internalLink: (href) => (href.startsWith('note:') ? () => undefined : undefined),
    }));

    assert.match(html, /<h2>H1<\/h2>/);
    assert.match(html, /<h3>H2<\/h3>/);
    assert.match(html, /<h4>H3<\/h4>/);
    assert.match(html, /<h5>H4<\/h5>/);
    assert.match(html, /<h6>H5<\/h6>/);
    assert.match(html, /<h6 class="md-h6-2">H6<\/h6>/);
    assert.match(html, /<p>### literal heading<\/p>/);
    assert.match(html, /Escaped \*\*bold\*\* and &lt;!-- comment/);
    assert.doesNotMatch(html, /real hidden comment/);
    assert.match(html, /<a href="https:\/\/example\.com\/path_\(1\)"[^>]*>https:\/\/example\.com\/path_\(1\)<\/a>\./);
    assert.match(html, /<a href="#\/note\/Daily%20Note" class="diary-markdown-link">Today<\/a>/);
    assert.match(html, /<button class="diary-markdown-link">Internal<\/button>/);
    assert.match(html, /<a href="https:\/\/example\.org"[^>]*>Safe<\/a>/);
    assert.match(html, /<div class="md-code">.*console\.log\(&quot;hi&quot;\);/s);
    assert.match(html, /md-math-display/);
    assert.match(html, /\$a\+b\$/);
    assert.match(html, /<td>line1<br\/>line2<\/td>/);
    assert.match(html, /<td><code>code&lt;br&gt;span<\/code><\/td>/);
    assert.match(html, /<ul class="md-list">/);
    assert.match(html, /<ol class="md-list" start="1">/);
    assert.match(html, /type="checkbox"[^>]*checked=""/);
    assert.match(html, /<blockquote>quoted line 1<br\/><br\/>quoted line 2<\/blockquote>/);
    assert.match(html, /<hr\/>/);
  });
});

test('BLOCK_MEMO_AND_SPEED: 250-chunk / ~20k-char streaming reply skips >= 80% completed-block re-renders and beats full-reparse baseline', async () => {
  await withDom(server, { handler: () => undefined }, async (d) => {
    const { React, ssr, mount, w } = d;
    const {
      MarkdownPreview,
      splitMarkdownBlocks,
      resetMarkdownBlockRenderCount,
      getMarkdownBlockRenderCount,
    } = await ssr('/src/shared/markdown-preview.tsx');

    // Build a realistic ~20k-char reply: paragraphs + 3 code blocks + 2 GFM tables + nested lists.
    const sections = [];
    for (let s = 0; s < 12; s += 1) {
      sections.push(`## Section ${s + 1}`);
      sections.push(`This is paragraph ${s + 1} with **bold text**, inline \`code_${s}()\`, a link https://example.com/item/${s}, and explanatory prose that simulates a real streaming model response. `.repeat(7));
      if (s === 2 || s === 6 || s === 10) {
        sections.push('```ts\n' + Array.from({ length: 18 }, (_, k) => `export function fn_${s}_${k}(v: number) { return v * ${k + 1} + ${s}; }`).join('\n') + '\n```');
      }
      if (s === 4 || s === 8) {
        sections.push('| Key | Value | Notes |\n| --- | --- | --- |\n' + Array.from({ length: 10 }, (_, k) => `| k_${s}_${k} | val_${k * 7} | cell<br>line_${k} |`).join('\n'));
      }
      if (s % 3 === 0) {
        sections.push('- Item one with **emphasis**\n  - Nested sub-item\n- [x] Completed task\n- [ ] Open task');
      }
      sections.push('');
    }
    const fullText = sections.join('\n');
    assert.ok(fullText.length >= 18000, `expected >= 18k chars, got ${fullText.length}`);

    const chunkCount = 250;
    const chunks = [];
    for (let i = 1; i <= chunkCount; i += 1) {
      chunks.push(fullText.slice(0, Math.round((fullText.length * i) / chunkCount)));
    }

    const finalBlocks = splitMarkdownBlocks(fullText).length;
    const naiveBlockRenders = chunks.reduce((sum, c) => sum + splitMarkdownBlocks(c).length, 0);

    // Measure incremental memoized render (3 repeats)
    const memoTimes = [];
    let actualBlockRenders = 0;
    for (let rep = 0; rep < 3; rep += 1) {
      resetMarkdownBlockRenderCount();
      await mount(React.createElement(MarkdownPreview, { text: chunks[0], autolink: true }));
      const t0 = performance.now();
      for (let i = 1; i < chunks.length; i += 1) {
        await mount(React.createElement(MarkdownPreview, { text: chunks[i], autolink: true }));
      }
      const t1 = performance.now();
      actualBlockRenders = getMarkdownBlockRenderCount();
      memoTimes.push(t1 - t0);
      assert.ok(w.document.getElementById('root').textContent.length > 1000, 'rendered root has content');
      await mount(null);
    }

    // Measure full-reparse baseline (remount each chunk via changing key, forcing every block to re-render)
    const baseTimes = [];
    for (let rep = 0; rep < 3; rep += 1) {
      await mount(React.createElement(MarkdownPreview, { key: `b-${rep}-0`, text: chunks[0], autolink: true }));
      const t0 = performance.now();
      for (let i = 1; i < chunks.length; i += 1) {
        await mount(React.createElement(MarkdownPreview, { key: `b-${rep}-${i}`, text: chunks[i], autolink: true }));
      }
      const t1 = performance.now();
      baseTimes.push(t1 - t0);
      assert.ok(w.document.getElementById('root').textContent.length > 1000, 'baseline root has content');
      await mount(null);
    }

    const skipPct = ((naiveBlockRenders - actualBlockRenders) / naiveBlockRenders) * 100;
    const median = (arr) => [...arr].sort((a, b) => a - b)[Math.floor(arr.length / 2)];
    const memoMed = memoTimes.length ? median(memoTimes) : 0;
    const baseMed = baseTimes.length ? median(baseTimes) : 0;
    const speedup = baseMed / memoMed;

    console.log(
      `BENCHMARK_250_CHUNKS chars=${fullText.length} finalBlocks=${finalBlocks} `
      + `naiveBlockRenders=${naiveBlockRenders} actualBlockRenders=${actualBlockRenders} skipPct=${skipPct.toFixed(1)}% `
      + `baselineMs=[${baseTimes.map((x) => x.toFixed(1)).join(',')}] memoMs=[${memoTimes.map((x) => x.toFixed(1)).join(',')}] `
      + `speedup=${speedup.toFixed(2)}x`
    );
    assert.ok(skipPct >= 80, `expected >= 80% completed-block re-render skip, got ${skipPct.toFixed(1)}%`);
    assert.ok(speedup >= 3.0, `expected >= 3.0x speedup over full-reparse baseline, got ${speedup.toFixed(2)}x`);
  });
});

test('MATHSPAN_CACHE: repeated/remounted MathSpan renders synchronously with 0 extra katex.renderToString calls', async () => {
  await withDom(server, { handler: () => undefined }, async (d) => {
    const { React, ssr, act, mount, q } = d;
    const katex = (await ssr('katex')).default;
    const origRender = katex.renderToString;
    let calls = 0;
    katex.renderToString = function wrapped(...args) {
      calls += 1;
      return origRender.apply(this, args);
    };
    try {
      const { MathSpan } = await ssr('/src/shared/MathSpan.tsx');
      await mount(React.createElement(MathSpan, { tex: 'x^2 + y^2 = z^2', display: true }));
      const deadline = Date.now() + 2000;
      while (q('[data-math="rendered"]') === null && Date.now() < deadline) {
        await act(async () => { await new Promise((r) => setTimeout(r, 10)); });
      }
      assert.equal(q('[data-math="rendered"]') !== null, true, 'first mount renders KaTeX');
      assert.equal(calls, 1, `expected 1 renderToString call on first render, got ${calls}`);
      await mount(null);

      // Remount the exact same formula: must render synchronously on first paint with 0 extra renderToString calls.
      await mount(React.createElement(MathSpan, { tex: 'x^2 + y^2 = z^2', display: true }));
      assert.equal(q('[data-math="rendered"]') !== null, true, 'remount renders synchronously from cache');
      assert.equal(calls, 1, `expected 0 extra renderToString calls on cached remount, got ${calls}`);
      await mount(null);
    } finally {
      katex.renderToString = origRender;
    }
  });
});

test('RAF_COALESCING: 80-token burst flushes Token #1 immediately, coalesces burst to <= 2 notifications, and done flushes all text', async () => {
  await withDom(server, { handler: () => undefined }, async (d) => {
    const { ssr } = d;
    const flush = () => new Promise((r) => setImmediate(r));
    const {
      startChatStream,
      subscribeChatStream,
      getChatStreamSnapshot,
      resetChatStreams,
    } = await ssr('/src/v2/data/chat-streams.ts');

    const prevFetch = global.fetch;
    const prevRaf = global.requestAnimationFrame;
    const prevCaf = global.cancelAnimationFrame;

    const rafQueue = [];
    let nextRafId = 1;
    global.requestAnimationFrame = (cb) => {
      const id = nextRafId++;
      rafQueue.push({ id, cb });
      return id;
    };
    global.cancelAnimationFrame = (id) => {
      const idx = rafQueue.findIndex((r) => r.id === id);
      if (idx >= 0) rafQueue.splice(idx, 1);
    };

    const encoder = new TextEncoder();
    let controller;
    global.fetch = async (url) => {
      if (String(url).includes('/chat')) {
        const stream = new ReadableStream({
          start(c) { controller = c; },
        });
        return new Response(stream, { status: 200, headers: { 'content-type': 'text/event-stream' } });
      }
      return json({ ok: true, revision: 'rev-1' });
    };

    try {
      resetChatStreams();
      const chatId = 'raf-test-chat';
      let notifyCount = 0;
      let token1Text = null;
      const unsub = subscribeChatStream(chatId, () => {
        const snap = getChatStreamSnapshot(chatId);
        const last = snap?.messages[snap.messages.length - 1];
        if (last?.role === 'assistant' && last.content) {
          notifyCount += 1;
          if (token1Text === null) token1Text = last.content;
        }
      });

      const runPromise = startChatStream({
        chatId,
        home: null,
        getChat: () => ({ id: chatId, title: 'RAF', updatedAt: 1 }),
        modelChoice: null,
        text: 'hi',
        fallbackMessages: [],
        initialRevision: 'rev-0',
        initialSaveQueue: Promise.resolve(),
        upsertChat: async () => undefined,
        patchChat: async () => undefined,
      });

      await flush();
      assert.ok(controller, 'SSE stream controller initialized');

      // Push 80 delta tokens in one frame burst
      let expected = '';
      for (let i = 0; i < 80; i += 1) {
        const tok = `t${i} `;
        expected += tok;
        controller.enqueue(encoder.encode(`data: ${JSON.stringify({ type: 'delta', text: tok })}\n\n`));
      }
      await flush();
      await flush();

      assert.equal(token1Text, 't0 ', 'Token #1 flushed immediately (0 ms TTFT)');
      assert.ok(notifyCount <= 2, `expected <= 2 notifications during 80-token burst before rAF, got ${notifyCount}`);

      // Fire `done` before rAF runs: must flush exact complete text synchronously with zero lost chars
      controller.enqueue(encoder.encode(`data: ${JSON.stringify({ type: 'done' })}\n\n`));
      controller.close();
      await runPromise;
      await flush();

      const finalSnap = getChatStreamSnapshot(chatId);
      const finalMsg = finalSnap?.messages[finalSnap.messages.length - 1];
      assert.equal(finalMsg?.content, expected, 'zero characters dropped on done flush');
      console.log(`RAF_COALESCING: token1="${token1Text}" burstNotifications=${notifyCount} finalLen=${finalMsg?.content.length}`);
      unsub();
      resetChatStreams();
    } finally {
      global.fetch = prevFetch;
      global.requestAnimationFrame = prevRaf;
      global.cancelAnimationFrame = prevCaf;
    }
  });
});

test('RAF_TTFT_ZERO_MS: Token #1 flushes immediately even at 0ms elapsed after placeholder and on a reused entry', async () => {
  await withDom(server, { handler: () => undefined }, async (d) => {
    const { ssr } = d;
    const flush = () => new Promise((r) => setImmediate(r));
    const {
      startChatStream,
      subscribeChatStream,
      getChatStreamSnapshot,
      retainChatViewer,
      releaseChatViewer,
      resetChatStreams,
    } = await ssr('/src/v2/data/chat-streams.ts');

    const prevFetch = global.fetch;
    const prevRaf = global.requestAnimationFrame;
    const prevCaf = global.cancelAnimationFrame;
    const prevPerfNow = performance.now.bind(performance);
    const fixedNow = prevPerfNow();
    const rafQueue = [];
    let nextRafId = 1;
    global.requestAnimationFrame = (cb) => { const id = nextRafId++; rafQueue.push({ id, cb }); return id; };
    global.cancelAnimationFrame = (id) => { const idx = rafQueue.findIndex((r) => r.id === id); if (idx >= 0) rafQueue.splice(idx, 1); };
    performance.now = () => fixedNow;

    const encoder = new TextEncoder();
    let controller;
    global.fetch = async (url) => {
      if (String(url).includes('/chat')) {
        const stream = new ReadableStream({ start(c) { controller = c; } });
        return new Response(stream, { status: 200, headers: { 'content-type': 'text/event-stream' } });
      }
      return json({ ok: true, revision: 'rev-1' });
    };

    try {
      resetChatStreams();
      const chatId = 'raf-zero-ms-chat';
      retainChatViewer(chatId);
      for (const turn of [1, 2]) {
        controller = undefined;
        rafQueue.length = 0;
        let contentNotifies = 0;
        let firstToken = null;
        const unsub = subscribeChatStream(chatId, () => {
          const last = getChatStreamSnapshot(chatId)?.messages.at(-1);
          if (last?.role === 'assistant' && last.content) {
            contentNotifies += 1;
            if (firstToken === null) firstToken = last.content;
          }
        });
        const runPromise = startChatStream({
          chatId,
          home: null,
          getChat: () => ({ id: chatId, title: 'RAF0', updatedAt: turn }),
          modelChoice: null,
          text: `turn ${turn}`,
          fallbackMessages: [],
          initialRevision: 'rev-0',
          initialSaveQueue: Promise.resolve(),
          upsertChat: async () => undefined,
          patchChat: async () => undefined,
        });
        await flush();
        assert.ok(controller, `turn ${turn}: stream controller ready`);
        let expected = '';
        for (let i = 0; i < 10; i += 1) {
          const tok = `w${turn}_${i} `;
          expected += tok;
          controller.enqueue(encoder.encode(`data: ${JSON.stringify({ type: 'delta', text: tok })}\n\n`));
        }
        await flush();
        await flush();
        assert.equal(firstToken, `w${turn}_0 `, `turn ${turn}: Token #1 must flush at 0ms elapsed after placeholder`);
        assert.equal(contentNotifies, 1, `turn ${turn}: subsequent tokens must coalesce behind rAF`);
        controller.enqueue(encoder.encode(`data: ${JSON.stringify({ type: 'done' })}\n\n`));
        controller.close();
        await runPromise;
        await flush();
        assert.equal(getChatStreamSnapshot(chatId)?.messages.at(-1)?.content, expected, `turn ${turn}: done flushes all text`);
        unsub();
      }
      releaseChatViewer(chatId);
      resetChatStreams();
    } finally {
      performance.now = prevPerfNow;
      global.fetch = prevFetch;
      global.requestAnimationFrame = prevRaf;
      global.cancelAnimationFrame = prevCaf;
    }
  });
});

test('CSS_CONTAINMENT: settled non-last chat rows carry .nv-chat-row-settled with content-visibility: auto; active last row does not', () => {
  const css = fs.readFileSync(path.join(ROOT, 'src/v2/markdown.css'), 'utf8');
  assert.match(css, /\.nv-chat-row-settled\s*\{\s*content-visibility:\s*auto;\s*contain-intrinsic-size:\s*auto 120px;\s*\}/);

  const chatSrc = fs.readFileSync(path.join(ROOT, 'src/v2/surfaces/Chat.tsx'), 'utf8');
  assert.match(chatSrc, /last \? undefined : 'nv-chat-row-settled'/, 'AssistantMessage applies containment only when !last');
  assert.match(chatSrc, /isLast \? undefined : 'nv-chat-row-settled'/, 'User row wrapper applies containment only when !isLast');
});
