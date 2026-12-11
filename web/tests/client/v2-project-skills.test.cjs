'use strict';
// D11: a project's instruction skills inside v2: see each one, read what it tells the assistant, enable or disable it, and recover when the file
// changed underneath. Open to anyone who can open the project (a member too), and it never reads an admin route. jsdom through Vite SSR against an
// in-memory server (not a real browser).
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer } = require('./v2-dom-harness.cjs');
const { openProject, count, json } = require('./v2-project-world.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const skill = (over = {}) => ({ file: 'weekly.md', hash: 'abcdef0123456789ffff', content: 'Read selected notes and draft a review.', name: 'Weekly review', description: 'Review decisions and next actions', version: '2', valid: true, error: '', status: 'review', missingTools: [], origin: { kind: 'project-file' }, scripts: [], ...over });

function skills(over = {}) {
  const k = { list: [skill()], puts: [], conflict: false, failList: false, failPut: false, ...over };
  k.routes = (rel, method, body, requests, world) => {
    if (rel === '/api/projects/p1/instruction-skills' && method === 'GET') return k.failList ? json({ error: 'boom' }, 500) : { skills: k.list };
    if (rel === '/api/projects/p1/instruction-skills' && method === 'PUT') {
      k.puts.push(body);
      if (k.conflict) { k.conflict = false; k.list = [skill({ hash: 'new0123456789', status: 'updated', content: 'Changed text.' })]; return json({ error: 'The file changed.' }, 409); }
      if (k.failPut) return json({ error: 'Stub: HTTP 500' }, 500);
      k.list = k.list.map((s) => (s.file === body.file ? { ...s, status: body.enabled ? 'enabled' : 'disabled' } : s));
      world.project.updatedAt += 1;
      return { skills: k.list };
    }
    return undefined;
  };
  return k;
}
const row = (d, file = 'weekly.md') => d.q(`[data-skill="${file}"]`);
const open = async (d, file) => { await d.click(row(d, file).querySelector('button')); await d.settle(40); };

test('the skills list shows each skill with its state; a skill that needs review is said so and the review note shows', async () => {
  const k = skills({ list: [skill(), skill({ file: 'b.md', name: 'On skill', status: 'enabled' }), skill({ file: 'c.md', name: 'Broken', status: 'invalid', valid: false, error: 'frontmatter missing' })] });
  await openProject(server, { role: 'member', routes: k.routes }, async (d) => {
    assert.match(d.q('[aria-label="Instruction skills"]').textContent, /Skills/);
    assert.match(row(d).textContent, /Weekly review/);
    assert.match(row(d).textContent, /Needs your review/);
    assert.match(row(d, 'b.md').textContent, /On/);
    assert.match(row(d, 'c.md').textContent, /Needs fixing/);
    assert.match(d.text(), /Some skills need your review\./);
    assert.equal(count(d.requests, /\/api\/admin\//), 0, 'a member reads no admin route');
  });
});

test('opening a skill shows what it tells the assistant, where it came from and its version; a bad file says what is wrong without server wording', async () => {
  const k = skills({ list: [skill({ origin: { kind: 'published', publisher: 'Acme', sourcePath: 'skills/weekly.md', retrievedAt: '2026-11-01T00:00:00Z' } }), skill({ file: 'c.md', name: 'Broken', status: 'invalid', valid: false, error: 'frontmatter missing' })] });
  await openProject(server, { routes: k.routes }, async (d) => {
    await open(d);
    assert.match(d.q('pre[aria-label="What weekly.md tells the assistant"]').textContent, /draft a review/);
    assert.match(row(d).textContent, /Version 2/);
    assert.match(row(d).textContent, /Fingerprint abcdef012345/);
    assert.match(row(d).textContent, /Published by Acme \(skills\/weekly\.md\), copied on 2026-11-01/);
    await open(d, 'c.md');
    assert.match(row(d, 'c.md').textContent, /not a usable skill yet/);
    assert.doesNotMatch(row(d, 'c.md').textContent, /frontmatter missing/);
    assert.equal([...row(d, 'c.md').querySelectorAll('button')].find((b) => /Enable/.test(b.textContent)).disabled, true, 'an invalid skill cannot be enabled');
  });
});

test('Enable sends the file and the version the person read, the list updates, and the project is re-read so the chat picker sees it; Disable turns it off', async () => {
  const k = skills();
  await openProject(server, { routes: k.routes }, async (d) => {
    await open(d);
    const before = count(d.requests, /\/api\/workspace$/);
    await d.click([...row(d).querySelectorAll('button')].find((b) => b.textContent === 'Enable this version'));
    await d.settle(150);
    assert.deepEqual(k.puts, [{ file: 'weekly.md', hash: 'abcdef0123456789ffff', enabled: true }]);
    assert.match(row(d).textContent, /On/);
    assert.ok(count(d.requests, /\/api\/workspace$/) > before, 'the workspace is read again');
    await d.click([...row(d).querySelectorAll('button')].find((b) => b.textContent === 'Disable'));
    await d.settle(150);
    assert.deepEqual(k.puts[1], { file: 'weekly.md', hash: 'abcdef0123456789ffff', enabled: false });
    assert.match(row(d).textContent, /Off/);
  });
});

test('a skill with scripts says chat never runs them and cannot be enabled', async () => {
  const k = skills({ list: [skill({ scripts: ['run.sh'] })] });
  await openProject(server, { routes: k.routes }, async (d) => {
    await open(d);
    assert.match(row(d).textContent, /Chat never runs a skill.s scripts/);
    assert.equal([...row(d).querySelectorAll('button')].find((b) => /Enable/.test(b.textContent)).disabled, true);
  });
});

test('a changed file (409): the new version is shown, a warning says to read it again, and nothing else can be switched until the list is back', async () => {
  const k = skills({ conflict: true });
  await openProject(server, { routes: k.routes }, async (d) => {
    await open(d);
    await d.click([...row(d).querySelectorAll('button')].find((b) => b.textContent === 'Enable this version'));
    await d.settle(150);
    assert.match(d.q('[aria-label="Instruction skills"] [role="alert"]').textContent, /file changed while you were looking/);
    assert.match(row(d).textContent, /Changed, needs your review/);
    assert.match(row(d).textContent, /Changed text\./, 'still open, now showing the new text');
    assert.equal(d.button('Reload the current version'), undefined, 'the list came back, so no reload is needed');
  });
});

test('a changed file whose re-read also fails asks for a reload and blocks switching until it works', async () => {
  const k = skills();
  await openProject(server, { routes: (rel, method, body, requests, world) => {
    if (rel === '/api/projects/p1/instruction-skills' && method === 'PUT') { k.puts.push(body); k.failList = true; return json({ error: 'x' }, 409); }
    return k.routes(rel, method, body, requests, world);
  } }, async (d) => {
    await open(d);
    await d.click([...row(d).querySelectorAll('button')].find((b) => b.textContent === 'Enable this version'));
    await d.settle(150);
    assert.match(d.text(), /current version could not be loaded/);
    assert.ok(d.button('Reload the current version'));
    assert.equal([...row(d).querySelectorAll('button')].find((b) => /Enable/.test(b.textContent)).disabled, true);
    k.failList = false;
    await d.click(d.button('Reload the current version'));
    await d.settle(150);
    assert.equal(d.button('Reload the current version'), undefined);
  });
});

test('failures are fixed sentences: a failed update, and a failed list that leaves the rest of the project usable', async () => {
  const k = skills({ failPut: true });
  await openProject(server, { routes: k.routes }, async (d) => {
    await open(d);
    await d.click([...row(d).querySelectorAll('button')].find((b) => b.textContent === 'Enable this version'));
    await d.settle(150);
    const said = d.q('[aria-label="Instruction skills"] [role="alert"]').textContent;
    assert.match(said, /Could not change that skill\. Nothing was changed/);
    assert.doesNotMatch(said, /HTTP|Stub|\/api\//);
  });
  const bad = skills({ failList: true });
  await openProject(server, { routes: bad.routes }, async (d) => {
    assert.match(d.q('[aria-label="Instruction skills"]').textContent, /Could not load the skills\. The rest of the project still works\./);
    assert.ok(d.q('textarea[aria-label="Project instructions"]'));
  });
});

test('with no skills, a short guide shows how to add one (the example header and the size limit)', async () => {
  const k = skills({ list: [] });
  await openProject(server, { routes: k.routes }, async (d) => {
    await d.click(d.byText('button', 'How to add a skill'));
    await d.settle(40);
    assert.match(d.q('[aria-label="Instruction skills"]').textContent, /name: Weekly review/);
    assert.match(d.q('[aria-label="Instruction skills"]').textContent, /up to 32 KB/);
  });
});

test('the file that holds a skill is marked as one in the Files card', async () => {
  const k = skills();
  await openProject(server, { routes: k.routes, project: { files: [{ name: 'weekly.md', chars: 90 }, { name: 'notes.md', chars: 10 }] } }, async (d) => {
    const items = d.qa('ul[aria-label="Project files"] li');
    assert.match(items.find((li) => li.textContent.includes('weekly.md')).textContent, /Instruction skill/);
    assert.doesNotMatch(items.find((li) => li.textContent.includes('notes.md')).textContent, /Instruction skill/);
  });
});
