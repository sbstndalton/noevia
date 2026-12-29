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
    const got = async (headers) => { global.fetch = async () => file('x', headers); return fetchFile('/api/x', 'mine.bin'); };
    assert.deepEqual([(await got({ 'content-type': 'image/webp' })).blob.type, (await got({})).name], ['image/webp', 'mine.bin']);
    for (const type of ['text/html', 'image/svg+xml', 'text/javascript', 'application/xhtml+xml', '', 'image/pngx']) assert.equal((await got(type ? { 'content-type': type } : {})).blob.type, 'application/octet-stream', type);
    assert.equal((await got({ 'content-type': 'text/plain; charset=utf-8' })).blob.type, 'text/plain; charset=utf-8');
    await assert.rejects(got({ 'content-length': String(LARGEST + 1) }), (e) => e.why === 'large' && e.size === LARGEST + 1);
    assert.equal((await got({ 'content-length': String(LARGEST) })).name, 'mine.bin', 'the limit itself is allowed');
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
  let how = 403, asked = 0;
  await withDom(server, { role: 'admin', handler: (rel) => { if (rel !== KEY_AT) return undefined; asked += 1; if (how === 'cut') throw new TypeError('Load failed'); return how === 200 ? keyFile() : how === 'large' ? file('x', { 'content-length': String(200 * 1024 * 1024) }) : json({ error: 'origin not allowed' }, how); } }, async (d) => {
    const s = saves(d);
    try {
      const { RecoveryKey } = await d.ssr('/src/v2/shell/BackupsPane.tsx');
      await d.mount(d.React.createElement(RecoveryKey));
      const says = () => d.q('[data-save-says]').textContent;
      await d.click(d.q('[data-save-key]')); await d.settle();
      assert.equal(says(), 'The file didn’t arrive, so nothing was saved.Try again');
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
