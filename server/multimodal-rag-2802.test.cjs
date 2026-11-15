// noevia#2802 items 1 and 2 (only reached with NOEVIA_MULTIMODAL_RAG on): a retrieved image's asset id that is
// not a plain file name is never read from the asset directory, and image names are quoted with quoteName in
// answerImages' notes. The Rust port (noevia-rs crates/project-retrieval images.rs Bytes::Refused, images/answer.rs
// quote_name) answers the same. Synthetic QA data only; no file is read or written.
const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const multimodal = require('./multimodal-rag.cjs');

const HASH = 'a'.repeat(64);
const ws = { assetDir: (id) => path.join('/qa-synthetic', 'assets', id) };

function resolved(assetId) {
  const project = { id: 'qa-proj', files: [{ name: 'QA-photo.png', content: '', attachment: { id: HASH } }],
    assets: [{ id: assetId, name: 'QA-photo.png', mime: 'image/png' }] };
  const reads = [];
  const fsImpl = { readFileSync: (p) => { reads.push(p); return Buffer.from('qa-bytes'); } };
  const hit = { file: 'QA-photo.png', hash: `img:${HASH}`, score: 0.9, meta: { assetId } };
  return { r: multimodal.resolveHit(ws, project, hit, { fsImpl }), reads };
}

test('a plain asset id is read from the asset directory', () => {
  const { r, reads } = resolved('img-aaa');
  assert.equal(r.assetId, 'img-aaa');
  assert.equal(String(r.bytes()), 'qa-bytes');
  assert.deepEqual(reads, [path.join('/qa-synthetic', 'assets', 'qa-proj', 'img-aaa')]);
});

test('an asset id that is not a plain file name is never read (#2802 item 1)', () => {
  for (const id of ['../outside', '..', '.', 'img/../../x', 'img\\x', 'img\0x', '\ud800img', 7]) {
    const { r, reads } = resolved(id);
    assert.ok(r, `${JSON.stringify(id)} still resolves (its text and name stay usable)`);
    assert.throws(() => r.bytes(), /not a file name/);
    assert.deepEqual(reads, [], JSON.stringify(id));
  }
});

test('a refused id answers as a missing file: name only, never sent', async () => {
  const { r } = resolved('../outside');
  const out = await multimodal.answerImages({ images: [r], external: false, canSee: async () => true,
    caption: async () => null, hasVisionRole: false, frame: (kind, name, text) => `${kind}|${name}|${text}` });
  assert.deepEqual(out.parts, []);
  assert.deepEqual(out.sent, []);
  assert.equal(out.notes.length, 1);
  assert.match(out.notes[0], /\("QA-photo\.png"\), but only their file names are known/);
});

test('image names are quoted with quoteName in both notes (#2802 item 2)', async () => {
  const name = 'QA\u2028line\u202Eevil\u0085.png';
  const quoted = '"QA\\u2028line\\u202eevil\\u0085.png"';
  const image = { name, mime: 'image/png', text: '', bytes: () => { throw new Error('gone'); } };
  const external = await multimodal.answerImages({ images: [image], external: true, canSee: async () => true,
    caption: async () => null, hasVisionRole: false, frame: () => '' });
  assert.ok(external.notes[0].includes(`(${quoted})`), external.notes[0]);
  const local = await multimodal.answerImages({ images: [image, { ...image, name: 'QA-b.png' }], external: false,
    canSee: async () => false, caption: async () => null, hasVisionRole: true, frame: () => '' });
  assert.ok(local.notes[0].includes(`(${quoted}, "QA-b.png")`), local.notes[0]);
  for (const note of [...external.notes, ...local.notes]) assert.doesNotMatch(note, /[\u0085\u2028\u202E]/);
});
