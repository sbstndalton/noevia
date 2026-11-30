// #272: the web composer pins one exact reviewed Skill version through the same portable manifest
// API a native client reads. Loads SkillPinPicker.tsx and InstructionSkills.tsx through Vite's SSR
// pipeline (as message-actions-render.test.cjs does) and renders them to static markup.
const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const fs = require('node:fs');

async function withSsr(run) {
  const { createServer } = require('./vite-ssr-server.cjs');
  const server = await createServer({
    configFile: false, root: path.resolve(__dirname, '../..'), server: { middlewareMode: true }, appType: 'custom',
    plugins: [(await import('@vitejs/plugin-react')).default()],
  });
  global.window = { matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }), addEventListener() {}, removeEventListener() {} };
  global.document = { documentElement: { dataset: {} } };
  global.localStorage = { getItem: () => null, setItem() {}, removeItem() {} };
  global.navigator = { language: 'en-GB', languages: ['en-GB'] };
  try { await run(server); } finally {
    delete global.window; delete global.document; delete global.localStorage; delete global.navigator;
    await server.close();
  }
}

const sha = (c) => c.repeat(64);
const manifest = (over = {}) => ({
  schemaVersion: 1, id: `skill_${'a'.repeat(32)}`, file: 'synthetic/SKILL.md', name: 'Synthetic helper', description: 'Fixture',
  versionLabel: '1.0.0', version: sha('b'), status: 'enabled', valid: true, error: '', origin: { kind: 'project-file' },
  compatibility: '', license: '', requirements: { toolboxes: [], allowedTools: [], unsupportedToolboxes: [], unselectedToolboxes: [], scripts: [] },
  assets: [], resolvable: true, ...over,
});

test('only enabled, resolvable skills become options, each naming one exact version', async () => {
  await withSsr(async (server) => {
    const { skillPinOptions } = await server.ssrLoadModule('/src/shared/skill-pin-options.ts');
    const options = skillPinOptions([
      manifest(),
      manifest({ id: `skill_${'c'.repeat(32)}`, status: 'disabled', resolvable: false }),
      manifest({ id: `skill_${'d'.repeat(32)}`, status: 'updated', resolvable: false }),
      manifest({ id: `skill_${'e'.repeat(32)}`, resolvable: false, requirements: { toolboxes: [], allowedTools: [], unsupportedToolboxes: [], unselectedToolboxes: [], scripts: ['synthetic/scripts/x.py'] } }),
      manifest({ id: `skill_${'f'.repeat(32)}`, versionLabel: '', name: 'Unlabelled', version: sha('9') }),
      manifest({ id: 'not-a-skill-id' }),
      manifest({ id: `skill_${'1'.repeat(32)}`, version: 'not-a-hash' }),
      null,
    ]);
    assert.deepEqual(JSON.parse(JSON.stringify(options)), [
      { value: `skill_${'a'.repeat(32)}@${sha('b')}`, label: 'Synthetic helper · v1.0.0', title: `synthetic/SKILL.md · SHA-256 ${'b'.repeat(12)}` },
      { value: `skill_${'f'.repeat(32)}@${sha('9')}`, label: 'Unlabelled', title: `synthetic/SKILL.md · SHA-256 ${'9'.repeat(12)}` },
    ]);
    assert.deepEqual(skillPinOptions(undefined), []);
  });
});
