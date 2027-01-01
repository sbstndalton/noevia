'use strict';
// Focused client tests for Working-Before-Pretty Step 3/4 functional fixes:
// - UI-B08: Settings sub-routes (#/settings/models, /ai, /schedules, /notices) route to real distinct pages + Coding agents row unclipped.
// - UI-B10: NovieComputer always renders a single real <h1> (NextHead heading={false}) + bottom clearance & desktop height cap above HerFoot.
// - UI-B13: Her screen live dot (.nx-side-live-dot) & channel dot (.nx-ch-dot) beat frame.css .nx-line > span so they never stretch full width.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer } = require('./v2-dom-harness.cjs');

const WEB_ROOT = path.resolve(__dirname, '..', '..');
const read = (...parts) => fs.readFileSync(path.join(WEB_ROOT, ...parts), 'utf8');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });
const load = (p) => server.ssrLoadModule(p);

test('UI-B08: Settings sub-routes models, ai, schedules, and notices map to real distinct pages (never silent Providers fallback)', async () => {
  const { resolveSettingsPage, resolveSettingsRoute } = await load('/src/v2/lib/settings-search.ts');

  const models = resolveSettingsPage('models', true);
  assert.equal(models.page, 'Engine');
  assert.equal(models.sectionId, 'models');
  assert.equal(models.canonical, '#/settings/engine#models');

  const ai = resolveSettingsPage('ai', true);
  assert.equal(ai.page, 'Engine');
  assert.equal(ai.sectionId, 'ai');
  assert.equal(ai.canonical, '#/settings/engine#ai');

  const schedAdmin = resolveSettingsPage('schedules', true);
  assert.equal(schedAdmin.page, 'Agent');
  assert.equal(schedAdmin.canonical, '#/settings/agent');

  const schedMember = resolveSettingsPage('schedules', false);
  assert.equal(schedMember.page, 'Environments');
  assert.equal(schedMember.canonical, '#/settings/environments');

  const notices = resolveSettingsPage('notices', true);
  assert.equal(notices.page, 'About');
  assert.equal(notices.canonical, '#/settings/about');

  // Phone route resolution also stays distinct and redirected.
  assert.deepEqual(resolveSettingsRoute('models', true), { groupId: 'accounts-ai', sectionId: 'engine', redirected: true });
  assert.deepEqual(resolveSettingsRoute('ai', true), { groupId: 'accounts-ai', sectionId: 'engine', redirected: true });
  assert.deepEqual(resolveSettingsRoute('schedules', true), { groupId: 'agents-automation', sectionId: 'agent', redirected: true });
  assert.deepEqual(resolveSettingsRoute('schedules', false), { groupId: 'agents-automation', sectionId: null, redirected: true });
  assert.deepEqual(resolveSettingsRoute('notices', true), { groupId: 'system', sectionId: 'about', redirected: true });
});

test('UI-B08: settings.css lets Providers grid fit Coding agents cleanly without clipping under Add provider', () => {
  const css = read('src', 'v2', 'next', 'rooms', 'settings.css');
  assert.match(css, /html\[data-front="next"\]\s+\[data-settings-page\]\s+\.ai-providers-grid\s*\{[^}]*height:\s*auto/s);
  assert.match(css, /html\[data-front="next"\]\s+\[data-settings-page\]\s+\.ai-providers-list\s*>\s*\.ai-providers-scroll\s*\[role="group"\]\s*\{[^}]*padding-bottom:/s);
});

test('UI-B10: NovieComputer renders a real <h1> while NextScreen avoids duplicate level-1 heading, and hers.css reserves HerFoot clearance', () => {
  const computer = read('src', 'v2', 'surfaces', 'NovieComputer.tsx');
  assert.match(computer, /<h1\s+id="her-screen-title"\s+className=\{framed\s*\?\s*'sr-only'\s*:\s*'truncate'\}>/);
  assert.doesNotMatch(computer, /<h2\s+id="her-screen-title"/);

  const screen = read('src', 'v2', 'next', 'menu', 'screen', 'index.tsx');
  assert.match(screen, /<NextHead\s+title=\{t\('next\.menu\.screen'\)\}\s+heading=\{false\}\s*\/>/);

  const css = read('src', 'v2', 'next', 'menu', 'hers.css');
  assert.match(css, /\.nx-screen-scroll\s*\{[^}]*padding-bottom:/s);
  assert.match(css, /\.nx-screen-scroll\s*>\s*\[data-sky-stage\]\s*\{\s*max-height:/s);
  assert.match(css, /\.her-screen\[data-framed\]\[data-novie-computer="live"\]:not\(\[data-full\],\s*\[data-has-it="mine"\]\)\s+\.her-screen-room\s*\{\s*max-height:/s);
});

test('UI-B13: look.css locks .nx-side-live-dot (8x8) and .nx-ch-dot (7x7) so frame.css .nx-line > span never stretches them', () => {
  const css = read('src', 'v2', 'next', 'look.css');
  assert.match(
    css,
    /html\[data-front="next"\]\s+\.nx-line\s*>\s*span\.nx-side-live-dot\s*\{[^}]*flex:\s*0\s+0\s+8px;[^}]*width:\s*8px;[^}]*min-width:\s*8px;[^}]*height:\s*8px;[^}]*border-radius:\s*var\(--radius-full\);/s,
  );
  assert.match(
    css,
    /html\[data-front="next"\]\s+\.nx-line\s*>\s*span\.nx-ch-dot\s*\{[^}]*flex:\s*0\s+0\s+7px;[^}]*width:\s*7px;[^}]*min-width:\s*7px;[^}]*height:\s*7px;[^}]*border-radius:\s*var\(--radius-full\);/s,
  );
});
