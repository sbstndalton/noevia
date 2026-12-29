'use strict';
// Files of this server are fetched by the page and saved from there (src/v2/lib/save-file.ts), never by a link with `download`: WebKit, every browser on an iPhone, sends such a press without
// `Origin` and `Sec-Fetch-Site`, and the server refuses it (Dec 29, 2026: four buttons that saved nothing there). jsdom with a made-up server; no real browser, nothing is really saved.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const ts = require('typescript');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

/** The links in one file that an iPhone's browser would send without saying where they come from. */
function badLinks(name, text) {
  const file = ts.createSourceFile(name, text, ts.ScriptTarget.Latest, true, name.endsWith('x') ? ts.ScriptKind.TSX : ts.ScriptKind.TS), found = [];
  const say = (node, what) => found.push(`${name}:${file.getLineAndCharacterOfPosition(node.getStart()).line + 1} ${what}`);
  // An address made for bytes that are here already is no request to the server.
  const here = /createObjectURL\(/.test(text);
  const walk = (node) => {
    if (ts.isJsxAttribute(node) && node.name.getText() === 'download') say(node, 'a link with `download`');
    if (ts.isPropertyAssignment(node) && /^['"]?download['"]?$/.test(node.name.getText()) && /createElement|jsx/.test(node.parent.parent?.getText().slice(0, 40) ?? '')) say(node, 'a link with `download`');
    if (ts.isBinaryExpression(node) && node.operatorToken.kind === ts.SyntaxKind.EqualsToken && /\.download$/.test(node.left.getText()) && !here) say(node, '`download` on a link that a script makes');
    if (ts.isCallExpression(node) && /\.setAttribute$/.test(node.expression.getText()) && /^['"`]download['"`]$/.test(node.arguments[0]?.getText() ?? '')) say(node, '`download` on a link that a script makes');
    ts.forEachChild(node, walk);
  };
  walk(file);
  return found;
}
/** Plain links into /api/ that may stay, each with its reason: a page that he goes to by a link is asked for by his browser, not by this page. None today. */
const MAY = [/* { file: 'v2/…', why: '…' } */];
/** Every name in these files that stands for an address under /api/: a constant, what a function gives back, a field. One that is not exported counts only in its own file. */
function addresses(parsed) {
  const wide = new Set(), near = new Map(parsed.map(({ name }) => [name, new Set()]));
  const is = (node, names) => {
    if (!node) return false;
    if (ts.isParenthesizedExpression(node) || ts.isAsExpression(node) || ts.isNonNullExpression(node)) return is(node.expression, names);
    if (ts.isConditionalExpression(node)) return is(node.whenTrue, names) || is(node.whenFalse, names);
    if (ts.isBinaryExpression(node)) return is(node.left, names) || (node.operatorToken.kind !== ts.SyntaxKind.PlusToken && is(node.right, names));
    if (ts.isStringLiteralLike(node)) return node.text.startsWith('/api/');
    if (ts.isTemplateExpression(node)) return node.head.text.startsWith('/api/') || (node.head.text === '' && is(node.templateSpans[0].expression, names));
    if (ts.isIdentifier(node)) return names.has(node.text);
    if (ts.isPropertyAccessExpression(node)) return names.has(`.${node.name.text}`);
    if (ts.isCallExpression(node)) return is(node.expression, names);
    if (ts.isArrowFunction(node) || ts.isFunctionExpression(node) || ts.isFunctionDeclaration(node)) {
      if (!node.body) return false;
      if (!ts.isBlock(node.body)) return is(node.body, names);
      return node.body.statements.some((x) => ts.isReturnStatement(x) && is(x.expression, names));
    }
    return false;
  };
  const known = (name) => ({ has: (n) => near.get(name).has(n) || wide.has(n) });
  // Until nothing new is found: an address is built from a constant, that from another.
  for (let before = -1, now = 0; now !== before;) {
    before = now;
    for (const { name, file } of parsed) {
      const add = (node, id) => { ((ts.getCombinedModifierFlags(node) & ts.ModifierFlags.Export) ? wide : near.get(name)).add(id); };
      const walk = (node) => {
        if (ts.isVariableDeclaration(node) && ts.isIdentifier(node.name) && is(node.initializer, known(name))) add(node, node.name.text);
        if (ts.isFunctionDeclaration(node) && node.name && is(node, known(name))) add(node, node.name.text);
        // A field is known by its name everywhere, unless the name is one that every link has.
        if (ts.isPropertyAssignment(node) && /href|url|link|address/i.test(node.name.getText()) && !/^(href|url|link|address|src)$/i.test(node.name.getText()) && is(node.initializer, known(name))) wide.add(`.${node.name.getText()}`);
        ts.forEachChild(node, walk);
      };
      walk(file);
    }
    now = wide.size + [...near.values()].reduce((n, x) => n + x.size, 0);
  }
  return (name, node) => is(node, known(name));
}
/** Links and calls that open an address under /api/ as a page: `href`, `window.open`, `location`. */
function apiLinks(files) {
  const parsed = files.map(({ name, text }) => ({ name, file: ts.createSourceFile(name, text, ts.ScriptTarget.Latest, true, name.endsWith('x') ? ts.ScriptKind.TSX : ts.ScriptKind.TS) }));
  const isAddress = addresses(parsed), found = [];
  for (const { name, file } of parsed) {
    const say = (node) => found.push(`${name}:${file.getLineAndCharacterOfPosition(node.getStart()).line + 1} a link into /api/`);
    const walk = (node) => {
      if (ts.isJsxAttribute(node) && /^(href|action|formAction)$/.test(node.name.getText()) && node.initializer && isAddress(name, ts.isJsxExpression(node.initializer) ? node.initializer.expression : node.initializer)) say(node);
      if (ts.isBinaryExpression(node) && node.operatorToken.kind === ts.SyntaxKind.EqualsToken && /(\.href|\blocation)$/.test(node.left.getText()) && isAddress(name, node.right)) say(node);
      if (ts.isCallExpression(node) && /(^|\.)(open|assign|replace)$/.test(node.expression.getText()) && /^(window\.)?(open|location\.(assign|replace))$|\.location\.(assign|replace)$/.test(node.expression.getText()) && isAddress(name, node.arguments[0])) say(node);
      ts.forEachChild(node, walk);
    };
    walk(file);
  }
  return found.filter((f) => !MAY.some((m) => f.startsWith(`${m.file}:`)));
}
function* sources(dir) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) yield* sources(p); else if (/\.tsx?$/.test(e.name)) yield p;
  }
}

test('no link of the app saves a file of the server by itself: use useSaveFile (src/v2/components/SaveFile.tsx)', () => {
  const src = path.join(__dirname, '..', '..', 'src'), files = [...sources(src)];
  assert.ok(files.length > 300, `${files.length} files were read`);
  assert.deepEqual(files.flatMap((f) => badLinks(path.relative(src, f), fs.readFileSync(f, 'utf8'))), []);
});

test('the rule sees such a link however it is written, and leaves the rest alone', () => {
  const bad = [
    'const a = <a href="/api/x" download>x</a>;', 'const a = <a href={url} download={name}>x</a>;', 'const a = <a\n  href={`/api/${id}`}\n  download\n  className="b"\n>x</a>;', 'const a = <Button asChild><a download href={url} /></Button>;',
    "const a = document.createElement('a'); a.href = '/api/x'; a.download = 'x'; a.click();", "a.setAttribute('download', '');", "createElement('a', { href: url, download: name });"];
  for (const text of bad) assert.equal(badLinks('x.tsx', text).length, 1, text);
  const good = ['const a = <a href={url} target="_blank">x</a>;', '// <a href="/api/x" download>', 'const a = <button onClick={() => void download()}>Download</button>;', 'const state = { download: true }; save(state.download);',
    "const a = document.createElement('a'); a.href = URL.createObjectURL(blob); a.download = 'x';"];
  for (const text of good) assert.deepEqual(badLinks('x.tsx', text), [], text);
});

test('and no plain link opens an address under /api/ either; what may is written down in MAY', () => {
  const src = path.join(__dirname, '..', '..', 'src'), files = [...sources(src)].map((f) => ({ name: path.relative(src, f), text: fs.readFileSync(f, 'utf8') }));
  assert.deepEqual(apiLinks(files), []);
  // The four of Dec 29, as they were, beside the files their addresses came from.
  const was = [['a.tsx', "const x = <a href={RECOVERY_KEY_URL}>x</a>;"], ['b.tsx', "const x = <a href={row.originalHref}>x</a>;"], ['c.tsx', "const x = <a href={runOutputDownloadUrl(id, out.name)}>x</a>;"],
    ['d.tsx', "const from = (p: string) => `/api/novie-tab/picture?picture=${p}`; const x = <a href={from(open.picture)}>x</a>;"]];
  assert.deepEqual(apiLinks([...files, ...was.map(([name, text]) => ({ name, text }))]), was.map(([name]) => `${name}:1 a link into /api/`));
  for (const text of ['const x = <a href="/api/x">x</a>;', "window.open('/api/x', '_blank');", 'window.location.assign(`/api/x/${id}`);', "tab.location.href = '/api/x';", "const B = '/api/x'; const U = `${B}/y`; const x = <a href={ok ? U : undefined}>x</a>;"]) assert.equal(apiLinks([{ name: 'e.tsx', text }]).length, 1, text);
  for (const text of ['const x = <a href="#/api/x">x</a>;', "const x = <img src='/api/x' />;", "void apiFetch('/api/x');", "const url = '/api/x'; void apiFetch(url); const x = <a href={r.url}>x</a>;", "text.replace('/api/', '');", "xs.open('/api/x');"]) assert.deepEqual(apiLinks([{ name: 'f.tsx', text }]), [], text);
});

/** What the browser was given to save: the name, and the bytes behind the address. */
function saves(d) {
  const made = new Map(), ended = [], saved = [], was = [URL.createObjectURL, URL.revokeObjectURL];
  URL.createObjectURL = (blob) => { const at = `blob:made-up-${made.size + 1}`; made.set(at, blob); return at; };
  URL.revokeObjectURL = (at) => { ended.push(at); };
  d.w.HTMLAnchorElement.prototype.click = function () { saved.push({ name: this.download, at: this.href, blob: made.get(this.href) }); };
  return { saved, ended, back: () => { [URL.createObjectURL, URL.revokeObjectURL] = was; } };
}
const file = (body, headers = {}, status = 200) => new Response(body, { status, headers });

test('the name and the type are the server\'s; what could open as a page is only bytes', async () => {
  await withDom(server, {}, async (d) => {
    const { nameIn, fetchFile, LARGEST } = await d.ssr('/src/v2/lib/save-file.ts');
    assert.equal(nameIn("attachment; filename*=UTF-8''Plan%20f%C3%BCr%20M%C3%A4rz%20(2).pdf"), 'Plan für März (2).pdf');
    assert.equal(nameIn('attachment; filename="noevia-backup-recovery-key.txt"'), 'noevia-backup-recovery-key.txt');
    assert.equal(nameIn("attachment; filename=\"plain.txt\"; filename*=UTF-8''b%C3%A9.txt"), 'bé.txt');
    assert.equal(nameIn("attachment; filename=\"plain.txt\"; filename*=UTF-8''%E0%A4%A"), 'plain.txt', 'a broken one is not used');
    assert.equal(nameIn("attachment; filename*=UTF-8''..%2F..%2Fa%E2%80%AEfdp.exe"), 'afdp.exe', 'no folders, and nothing that turns the letters around');
    assert.deepEqual([nameIn(null), nameIn('attachment'), nameIn("attachment; filename*=UTF-8''%2F")], [null, null, null]);
    const got = async (headers) => { global.fetch = async () => file(new Uint8Array([120]), headers); return fetchFile('/api/x', 'mine.bin'); };
    assert.deepEqual([(await got({ 'content-type': 'image/webp' })).blob.type, (await got({})).name], ['image/webp', 'mine.bin']);
    for (const type of ['text/html', 'image/svg+xml', 'text/javascript', 'application/xhtml+xml', '', 'image/pngx']) assert.equal((await got(type ? { 'content-type': type } : {})).blob.type, 'application/octet-stream', type);
    assert.equal((await got({ 'content-type': 'text/plain; charset=utf-8' })).blob.type, 'text/plain; charset=utf-8');
    await assert.rejects(got({ 'content-length': String(LARGEST + 1) }), (e) => e.why === 'large' && e.size === LARGEST + 1);
    assert.equal((await got({ 'content-length': String(LARGEST) })).name, 'mine.bin', 'the limit itself is allowed');
    // Without a size it is read piece by piece, and never further than the limit.
    const piece = new Uint8Array(1024 * 1024); let given = 0, ended = false;
    const flows = (n) => { given = 0; ended = false; return new Response(new ReadableStream({ pull(c) { if (given === n) c.close(); else { given += 1; c.enqueue(piece); } }, cancel() { ended = true; } }), { status: 200 }); };
    global.fetch = async () => flows(3); assert.equal((await fetchFile('/api/x', 'x')).blob.size, 3 * 1024 * 1024);
    global.fetch = async () => flows(1000); await assert.rejects(fetchFile('/api/x', 'x'), (e) => e.why === 'large' && e.size === 0); assert.ok(ended && given <= 131, `it stopped after ${given} MB`);
    global.fetch = async () => json({ error: 'origin not allowed' }, 403);
    await assert.rejects(fetchFile('/api/x', 'x'), (e) => e.why === 'lost');
  });
});

const KEY = 'QA-RECOVERY-KEY-0123456789', KEY_AT = '/api/admin/offsite-backup/recovery-key';
const keyFile = () => file(`noevia backup recovery key\n\n${KEY}\n`, { 'content-type': 'text/plain; charset=utf-8', 'content-disposition': 'attachment; filename="noevia-backup-recovery-key.txt"' });

test('the recovery key as a file: it says that it is fetched, a second press fetches nothing, and nothing of it stays on the page', async () => {
  let answer = null, asked = 0;
  await withDom(server, { role: 'admin', handler: (rel) => (rel === KEY_AT ? (asked += 1, new Promise((r) => { answer = r; })) : undefined) }, async (d) => {
    const s = saves(d);
    try {
      const { RecoveryKey } = await d.ssr('/src/v2/shell/BackupsPane.tsx');
      await d.mount(d.React.createElement(RecoveryKey));
      const button = d.q('[data-save-key]'), says = () => d.q('[data-save-says] [role=status]').textContent;
      assert.deepEqual([button.tagName, d.qa('a[download]').length, says()], ['BUTTON', 0, '']);
      const line = d.q('[data-save-says] [role=status]');
      await d.click(button);
      assert.deepEqual([says(), button.getAttribute('aria-disabled'), asked], ['Fetching the file…', 'true', 1]);
      assert.ok(line === d.q('[data-save-says] [role=status]'), 'the line was there before it filled: a screen reader hears it');
      await d.click(button); await d.click(button);
      assert.equal(asked, 1, 'one download, however often he presses');
      await d.act(async () => { answer(keyFile()); }); await d.waitFor(() => s.saved.length > 0, { what: 'the file' }); await d.settle();
      assert.deepEqual([s.saved.length, s.saved[0].name, s.saved[0].blob.type, says(), button.getAttribute('aria-disabled')], [1, 'noevia-backup-recovery-key.txt', 'text/plain; charset=utf-8', '', null]);
      assert.match(await s.saved[0].blob.text(), new RegExp(KEY));
      assert.ok(!d.w.document.documentElement.outerHTML.includes(KEY) && !JSON.stringify([{ ...d.w.localStorage }, { ...d.w.sessionStorage }]).includes(KEY), 'not on the page, not in the browser\'s storage');
      assert.deepEqual(s.ended, [], 'an iPhone may still be asking him');
      await d.mount(null);
      assert.deepEqual(s.ended, [s.saved[0].at], 'gone with the page');
    } finally { s.back(); }
  });
});

test('one that is on its way when he leaves is dropped: nothing is saved behind his back', async () => {
  let answer = null;
  await withDom(server, { role: 'admin', handler: (rel) => (rel === KEY_AT ? new Promise((r) => { answer = r; }) : undefined) }, async (d) => {
    const s = saves(d);
    try {
      const { RecoveryKey } = await d.ssr('/src/v2/shell/BackupsPane.tsx');
      await d.mount(d.React.createElement(RecoveryKey));
      await d.click(d.q('[data-save-key]')); await d.mount(null);
      await d.act(async () => { answer(keyFile()); }); await d.settle();
      assert.deepEqual(s.saved, []);
    } finally { s.back(); }
  });
});

test('it did not arrive: that is said, and "Try again" fetches it; one that is too large says so and is not fetched again', async () => {
  let how = 403, asked = 0, held = null;
  await withDom(server, { role: 'admin', handler: (rel) => { if (rel !== KEY_AT) return undefined; asked += 1; if (how === 'wait') return held; if (how === 'cut') throw new TypeError('Load failed'); return how === 200 ? keyFile() : how === 'large' ? file('x', { 'content-length': String(200 * 1024 * 1024) }) : json({ error: 'origin not allowed' }, how); } }, async (d) => {
    const s = saves(d);
    try {
      const { RecoveryKey } = await d.ssr('/src/v2/shell/BackupsPane.tsx');
      await d.mount(d.React.createElement(RecoveryKey));
      const says = () => d.q('[data-save-says]').textContent;
      await d.click(d.q('[data-save-key]')); await d.settle();
      assert.equal(says(), 'The file didn’t arrive, so nothing was saved.Try again');
      // "Try again" stays while it fetches, and the focus with it.
      const small = d.q('[data-save-again]'); d.q('[data-save-key]').focus(); small.focus();
      let go; how = 'wait'; held = new Promise((r) => { go = r; }); await d.click(small);
      assert.deepEqual([says(), small.getAttribute('aria-disabled'), d.w.document.activeElement === small && small.isConnected], ['Fetching the file…Try again', 'true', true]);
      await d.click(small); assert.equal(asked, 2, 'one at a time');
      await d.act(async () => { go(json({}, 502)); }); await d.settle(); assert.ok(d.w.document.activeElement === small && small.getAttribute('aria-disabled') === null); asked -= 1;
      how = 'cut'; await d.click(d.q('[data-save-again]')); await d.settle();
      assert.deepEqual([says(), asked, s.saved.length], ['The file didn’t arrive, so nothing was saved.Try again', 2, 0]);
      how = 200; await d.click(d.q('[data-save-again]')); await d.waitFor(() => s.saved.length === 1, { what: 'the file' }); await d.settle();
      assert.equal(says(), '');
      how = 'large'; await d.click(d.q('[data-save-key]')); await d.settle();
      assert.match(says(), /^This file is too large to save from here \(2\d\d MB\)\. Get it where it is stored\.$/);
      assert.deepEqual([d.q('[data-save-again]'), s.saved.length], [null, 1]);
    } finally { s.back(); }
  });
});

test('after a long fetch it is saved, and the page says that it is here, with "Save" for a press of now', async () => {
  await withDom(server, { role: 'admin', handler: (rel) => (rel === KEY_AT ? keyFile() : undefined) }, async (d) => {
    const s = saves(d), { LATE } = await d.ssr('/src/v2/components/SaveFile.tsx'), was = LATE.ms;
    try {
      const { RecoveryKey } = await d.ssr('/src/v2/shell/BackupsPane.tsx');
      await d.mount(d.React.createElement(RecoveryKey));
      assert.equal(was, 4000); LATE.ms = -1; // whatever he fetches now took too long
      const button = d.q('[data-save-key]'); button.focus(); await d.click(button); await d.waitFor(() => d.q('[data-save-says=ready]'), { what: 'that it is here' });
      assert.deepEqual([d.q('[data-save-says]').textContent, s.saved.length], ['The file is here. If it wasn’t saved, press Save.Save', 1]);
      const small = d.q('[data-save-again]'); small.focus(); await d.click(small);
      assert.deepEqual([s.saved.map((x) => x.name), s.saved[1].blob === s.saved[0].blob, d.requests.filter((r) => r.url === KEY_AT).length], [Array(2).fill('noevia-backup-recovery-key.txt'), true, 1], 'the same file, not fetched again');
      assert.deepEqual([d.q('[data-save-says]').textContent, d.w.document.activeElement === button, s.ended], ['', true, [s.saved[0].at]], 'the focus is back, and the first copy is gone');
    } finally { LATE.ms = was; s.back(); }
  });
});

test('a sign-out drops a file that is on its way, also when its page is long gone; without one it still arrives', async () => {
  let answer = null;
  await withDom(server, { handler: (rel) => (rel === '/api/projects/p1/uploads/original' ? new Promise((r) => { answer = r; }) : undefined) }, async (d) => {
    const s = saves(d);
    try {
      const { useSaveFile, SaveSays } = await d.ssr('/src/v2/components/SaveFile.tsx'), { clearChatStreams } = await d.ssr('/src/v2/data/streaming-state.ts'), h = d.React.createElement;
      const One = () => { const saving = useSaveFile(); return h('div', null, h('button', { id: 'one', onClick: () => void saving.save('/api/projects/p1/uploads/original', 'a.bin') }), h(SaveSays, { saving })); };
      for (const [out, gone] of [[false, true], [true, true], [true, false]]) {
        const before = s.saved.length;
        await d.mount(h(One, { key: `${out}${gone}` })); await d.click(d.q('#one')); if (gone) await d.mount(null);
        if (out) await d.act(async () => clearChatStreams());
        await d.act(async () => { answer(file('x')); }); await d.settle();
        assert.equal(s.saved.length - before, out ? 0 : 1, `signed out: ${out}, the page gone: ${gone}`);
        if (!gone) assert.equal(d.q('[data-save-says]').dataset.saveSays, 'idle');
      }
    } finally { s.back(); }
  });
});

test('a sign-out also drops a file that is here and waits for a second press: the copy, its address and the button', async () => {
  await withDom(server, { handler: (rel) => (rel === '/api/projects/p1/uploads/original' ? file('x') : undefined) }, async (d) => {
    const s = saves(d), { useSaveFile, SaveSays, LATE } = await d.ssr('/src/v2/components/SaveFile.tsx'), { clearChatStreams } = await d.ssr('/src/v2/data/streaming-state.ts'), { untilSignOut } = await d.ssr('/src/v2/lib/save-file.ts'), h = d.React.createElement, was = LATE.ms;
    try {
      LATE.ms = -1; let one;
      const One = () => { one = useSaveFile(); return h('div', null, h('button', { id: 'one', onClick: () => void one.save('/api/projects/p1/uploads/original', 'a.bin') }), h(SaveSays, { saving: one })); };
      await d.mount(h(One)); const ready = () => d.waitFor(() => d.q('[data-save-says=ready]'), { what: 'that it is here' });
      await d.click(d.q('#one')); await ready();
      assert.deepEqual([s.saved.length, s.ended, untilSignOut.size], [1, [], 1]);
      // The page is still there in this moment, as it may be on the real one.
      await d.act(async () => clearChatStreams());
      assert.deepEqual([d.q('[data-save-says]').dataset.saveSays, d.q('[data-save-again]'), s.ended, untilSignOut.size], ['idle', null, [s.saved[0].at], 0]);
      // What the button did before now has nothing to give: it could only ask the server anew.
      const asked = d.requests.length; await d.act(async () => one.again()); await d.settle();
      assert.ok(d.requests.length > asked, 'the copy is gone');
      // Pressed, or left: nothing stays on the list.
      await ready(); assert.equal(untilSignOut.size, 1); await d.click(d.q('[data-save-again]')); assert.equal(untilSignOut.size, 0);
      await d.click(d.q('#one')); await ready(); await d.mount(null); assert.equal(untilSignOut.size, 0);
    } finally { LATE.ms = was; s.back(); }
  });
});

test('one button for several files: a press for another one while one is fetched says so', async () => {
  let answer = null;
  await withDom(server, { handler: (rel) => (rel.startsWith('/api/x/') ? new Promise((r) => { answer = r; }) : undefined) }, async (d) => {
    const s = saves(d);
    try {
      const { useSaveFile, SaveSays } = await d.ssr('/src/v2/components/SaveFile.tsx'), h = d.React.createElement;
      const Two = () => { const saving = useSaveFile(); return ['a', 'b'].map((n) => h('div', { key: n, id: n }, h('button', { onClick: () => void saving.save(`/api/x/${n}`, n) }), h(SaveSays, { saving, url: `/api/x/${n}` }))); };
      await d.mount(h(Two)); const says = (n) => d.q(`#${n} [data-save-says]`).textContent;
      await d.click(d.q('#a button')); assert.deepEqual([says('a'), says('b')], ['Fetching the file…', '']);
      await d.click(d.q('#b button')); assert.deepEqual([says('a'), says('b'), d.requests.filter((r) => r.url.startsWith('/api/x/')).length], ['Fetching the file…', 'Another file is still being fetched. Press again when it’s done.', 1]);
      await d.act(async () => { answer(file('x')); }); await d.settle();
      assert.deepEqual([says('a'), says('b'), s.saved.map((x) => x.name)], ['', '', ['a']]);
    } finally { s.back(); }
  });
});
