'use strict';
// Diary outside-frame isolation test (Builder H13, Wave 1).
// Proves that lights, Search / Command Palette, OS notices, and cross-boundary helpers
// carry ZERO Diary data imports, ZERO /api/diary/* data fetches, and ZERO Diary content.
// Static nav-only links to "diary" / "#/diary" are allowed. Uses ONLY a synthetic canary
// marker ("DIARY-CANARY-2099-12-31-NOEVIA-MARKER") — never reads real Diary paths.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');
const ts = require('typescript');

const WEB_ROOT = path.resolve(__dirname, '../..');
const SRC = path.join(WEB_ROOT, 'src');
const CANARY_MARKER = 'DIARY-CANARY-2099-12-31-NOEVIA-MARKER';
const CANARY_DAY = '2099-12-31';

// Files outside the Diary that must never import Diary data/surfaces or fetch /api/diary/* data.
const OUTSIDE_TARGETS = [
  'v2/next/code/lights.ts',
  'v2/next/code/lights-store.ts',
  'v2/next/code/lights-ui.tsx',
  'v2/next/SkyBehind.tsx',
  'v2/next/menu/search/index.tsx',
  'v2/shell/CommandPalette.tsx',
  'shared/notify.ts',
];

// Regexes that detect forbidden Diary data imports, fetches, or store reads in outside-frame code.
const FORBIDDEN_PATTERNS = [
  { name: 'diary-api-fetch', re: /\/api\/diary(?:\/|-connector)/i },
  {
    name: 'diary-data-import',
    re: /(?:from\s+|(?:require|import)\(\s*)['"][^'"]*\/data\/(?:diary-|novie-diary)[^'"]*['"]/i,
  },
  {
    name: 'diary-surface-import',
    re: /(?:from\s+|(?:require|import)\(\s*)['"][^'"]*\/surfaces\/Diary[^'"]*['"]/i,
  },
  { name: 'diary-talk-ref', re: /\b(?:DiaryTalk|diaryTalk|diary-talk|entries\/words|diary-conversations)\b/ },
  { name: 'diary-taint-file-ref', re: /hermes-diary-tainted\.json|\/var\/lib\/noevia-diary|\/var\/lib\/diaryro/ },
  { name: 'diary-canary-marker', re: new RegExp(CANARY_MARKER) },
];

// Diary source directories that must never invoke OS notices or BackgroundThreadAnnouncer.
const DIARY_DIRS = [
  path.join(SRC, 'v2/next/diary'),
  path.join(SRC, 'v2/data'),
  path.join(SRC, 'v2/surfaces'),
];

function stripComments(source) {
  return source
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/(^|[^:])\/\/.*$/gm, '$1');
}

function scanOutsideSource(relPath, source) {
  const cleaned = stripComments(source);
  const hits = [];
  for (const rule of FORBIDDEN_PATTERNS) {
    const match = cleaned.match(rule.re);
    if (match) hits.push({ file: relPath, rule: rule.name, match: match[0] });
  }
  return hits;
}

function loadTsModule(relPath, mocks = {}) {
  const file = path.join(SRC, relPath);
  const code = ts.transpileModule(fs.readFileSync(file, 'utf8'), {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
      jsx: ts.JsxEmit.ReactJSX,
    },
  }).outputText;
  const exports = {};
  const module = { exports };
  const sandbox = {
    exports,
    module,
    URL,
    Set,
    Map,
    Date,
    Number,
    Math,
    Array,
    Object,
    JSON,
    Promise,
    AbortController,
    Response,
    Headers,
    setTimeout,
    clearTimeout,
    require: (spec) => {
      if (Object.prototype.hasOwnProperty.call(mocks, spec)) return mocks[spec];
      throw new Error(`unexpected import "${spec}" in ${relPath}`);
    },
  };
  vm.runInNewContext(code, sandbox, { filename: file });
  return module.exports;
}

function listDiaryFiles() {
  const out = [];
  for (const dir of DIARY_DIRS) {
    if (!fs.existsSync(dir)) continue;
    for (const name of fs.readdirSync(dir)) {
      if (!/\.(ts|tsx)$/.test(name)) continue;
      if (dir.endsWith(path.join('v2', 'next', 'diary')) || /^diary-|^Diary|^novie-diary\./.test(name)) {
        out.push(path.join(dir, name));
      }
    }
  }
  return out;
}

test('static scan: lights, Search, CommandPalette, and notify.ts have zero Diary data imports or fetches', () => {
  const allHits = [];
  for (const rel of OUTSIDE_TARGETS) {
    const full = path.join(SRC, rel);
    assert.ok(fs.existsSync(full), `missing target file: ${rel}`);
    const source = fs.readFileSync(full, 'utf8');
    allHits.push(...scanOutsideSource(rel, source));
  }
  assert.deepEqual(allHits, [], `unexpected Diary leak(s) outside frame: ${JSON.stringify(allHits)}`);
});

test('static scan: Diary UI/data files never call OS notify or BackgroundThreadAnnouncer', () => {
  const files = listDiaryFiles();
  assert.ok(files.length > 0, 'expected Diary source files to scan');
  const forbidden = /\b(?:notifyIfAway|new\s+Notification|BackgroundThreadAnnouncer|notificationsEnabled|noevia:notify)\b/;
  const hits = [];
  for (const full of files) {
    const cleaned = stripComments(fs.readFileSync(full, 'utf8'));
    const match = cleaned.match(forbidden);
    if (match) hits.push({ file: path.relative(SRC, full), match: match[0] });
  }
  assert.deepEqual(hits, [], `unexpected OS notice call(s) in Diary: ${JSON.stringify(hits)}`);
});

test('static scan: Diary moon entry renders <Sky picture="moon" /> with zero task or Diary data props', () => {
  const src = stripComments(fs.readFileSync(path.join(SRC, 'v2/next/diary/index.tsx'), 'utf8'));
  assert.match(src, /<Sky\s+picture="moon"\s*\/>/);
  assert.doesNotMatch(src, /<Sky[^>]*\b(?:tasks|done|works|task)=/);
});

test('static scan: Search and CommandPalette reference diary only as a static navigation destination', () => {
  const searchSrc = stripComments(fs.readFileSync(path.join(SRC, 'v2/next/menu/search/index.tsx'), 'utf8'));
  const paletteSrc = stripComments(fs.readFileSync(path.join(SRC, 'v2/shell/CommandPalette.tsx'), 'utf8'));
  assert.match(searchSrc, /QUICK_PLACES[^;]*'diary'/);
  assert.match(paletteSrc, /QUICK_PLACES[^;]*'diary'/);
  for (const [name, src] of [['search', searchSrc], ['palette', paletteSrc]]) {
    assert.doesNotMatch(src, /\/api\/diary/i, `${name} must not query /api/diary`);
    assert.doesNotMatch(src, /CANARY_MARKER|DIARY-CANARY/, `${name} must not contain canary marker`);
  }
});

test('static scan: SkyBehind.tsx forces EMPTY_TASKS, EMPTY_DONE, and quietTasks on moon/Diary', () => {
  const skySrc = stripComments(fs.readFileSync(path.join(SRC, 'v2/next/SkyBehind.tsx'), 'utf8'));
  assert.match(skySrc, /if\s*\(want\s*===\s*'moon'\)\s*return\s+EMPTY_TASKS;/);
  assert.match(skySrc, /const\s+isDiary\s*=\s*picture\s*===\s*'moon';/);
  assert.match(skySrc, /const\s+shownWorks\s*=\s*known\s*&&\s*!isDiary/);
  assert.match(skySrc, /const\s+shownDone\s*=\s*quiet\s*\|\|\s*!effectiveKnown\s*\?\s*EMPTY_DONE/);
  assert.doesNotMatch(skySrc, /fetch\s*\(/);
});

test('runtime: lights.ts keeps zero lights on moon and rejects Diary canary in DTO', () => {
  const L = loadTsModule('v2/next/code/lights.ts');
  assert.equal(L.isDiaryRoute('diary', '#/chat'), true);
  assert.equal(L.isDiaryRoute('chat', '#/diary'), true);
  assert.equal(L.isDiaryRoute('chat', '#/diary/files'), true);
  assert.equal(L.isDiaryRoute('chat', '#/diary?day=2099-12-31'), true);
  assert.equal(L.isDiaryRoute('chat', '#/chat'), false);

  assert.equal(L.shouldPollCodeLights({ enabled: true, visible: true, onDiary: true }), false);
  assert.equal(L.shouldPollCodeLights({ enabled: true, visible: true, onDiary: false }), true);

  const merged = L.mergeDotsLights(
    'moon',
    [{ id: 'task-1', state: 'needs' }],
    [{ id: 'code:thread-1', state: 'working' }],
  );
  assert.deepEqual(Array.from(merged), []);

  // Extra Diary-like fields carrying the synthetic canary marker must be stripped by allowlist parsing.
  const parsed = L.parseCodeLightsResponse({
    ok: true,
    environmentId: 'env-1',
    diary: CANARY_MARKER,
    threads: [
      {
        id: 't-1',
        title: 'Build check',
        state: 'working',
        since: '2026-12-31T08:00:00Z',
        diaryExcerpt: CANARY_MARKER,
      },
    ],
  });
  assert.equal(JSON.stringify(parsed).includes(CANARY_MARKER), false);
});

test('runtime: lights-store.ts never polls while on Diary and aborts immediately when entering Diary', async () => {
  const L = loadTsModule('v2/next/code/lights.ts');
  // Module import specifiers relative to src/v2/next/code/ (not filesystem reads outside web/).
  const upThree = Array(3).fill('..').join('/');
  const store = loadTsModule('v2/next/code/lights-store.ts', {
    react: { useSyncExternalStore: (_sub, get) => get() },
    [`${upThree}/shared/api`]: { apiFetch: () => { throw new Error('unexpected apiFetch'); } },
    [`${upThree}/shared/features/api`]: {
      FEATURES_CHANGED: 'noevia:features-changed',
      fetchContinueOrigin: async () => 'https://code.example.test',
      fetchFeatureFlags: async () => ({ codeLights: true }),
    },
    './lights': L,
  });

  let fetchCalls = 0;
  let aborted = 0;
  const timers = new Map();
  let nextTimer = 1;
  const flush = () => new Promise((r) => setImmediate(r));

  const ctrl = store.startCodeLightsController(true, {
    loadCapability: async () => ({ on: true, origin: 'https://code.example.test' }),
    fetchLights: (signal) => {
      fetchCalls += 1;
      return new Promise((_resolve, reject) => {
        const onAbort = () => {
          aborted += 1;
          reject(new DOMException('Aborted', 'AbortError'));
        };
        if (signal.aborted) onAbort();
        else signal.addEventListener('abort', onAbort, { once: true });
      });
    },
    isVisible: () => true,
    setTimer: (fn, ms) => { const id = nextTimer++; timers.set(id, { fn, ms }); return id; },
    clearTimer: (id) => { timers.delete(id); },
    events: { addEventListener() {}, removeEventListener() {} },
    docEvents: { addEventListener() {}, removeEventListener() {} },
  });

  await flush();
  await flush();
  assert.equal(fetchCalls, 0, 'must not poll when mounted on Diary');
  assert.equal(timers.size, 0, 'must not schedule poll timer on Diary');

  // Leave Diary -> starts an in-flight poll; re-enter Diary -> MUST abort in-flight request immediately!
  ctrl.setOnDiary(false);
  await flush();
  await flush();
  assert.equal(fetchCalls, 1, 'starts polling after leaving Diary');
  assert.equal(aborted, 0, 'poll is still in-flight before entering Diary');

  ctrl.setOnDiary(true);
  await flush();
  assert.equal(aborted, 1, 'must immediately abort in-flight poll when entering Diary');
  assert.equal(timers.size, 0, 'cancels poll timer when entering Diary');
  ctrl.stop();
});

test('runtime: open.ts allows only valid YYYY-MM-DD dates and rejects the synthetic canary marker', () => {
  const routes = [];
  const open = loadTsModule('v2/next/diary/open.ts', {
    '../../shell/routes': { go: (place) => routes.push(place) },
    '../../lib/diary-model': {
      isDayId: (v) => typeof v === 'string' && /^\d{4}-\d{2}-\d{2}$/.test(v),
    },
  });

  const seenDays = [];
  const off = open.onDiaryDay((day, has) => seenDays.push({ day, has }));
  try {
    open.openDiary({ day: CANARY_MARKER });
    assert.equal(open.takeDiaryWish(), null, 'canary marker must be rejected');
    assert.deepEqual(routes, [], 'must not navigate on invalid marker');

    open.tellDiaryDay(CANARY_MARKER, true);
    assert.deepEqual(seenDays, [], 'must not broadcast invalid marker');

    open.tellDiaryDay(CANARY_DAY, true);
    assert.deepEqual(seenDays, [{ day: CANARY_DAY, has: true }]);
    assert.equal(JSON.stringify(seenDays).includes(CANARY_MARKER), false);
  } finally {
    off();
  }
});

test('runtime: synthetic canary marker never appears in any scanned outside-frame source or notify output', () => {
  for (const rel of OUTSIDE_TARGETS) {
    const content = fs.readFileSync(path.join(SRC, rel), 'utf8');
    assert.equal(content.includes(CANARY_MARKER), false, `${rel} contains canary marker`);
  }

  // Invoke shared/notify.ts directly in a mocked browser sandbox to verify real notify output.
  const emitted = [];
  const storeMap = new Map([
    ['noevia:notify', '1'],
    ['noevia:account-preferences', JSON.stringify({ notifications: { replyFinished: true } })],
  ]);
  const notifyFile = path.join(SRC, 'shared/notify.ts');
  const notifyCode = ts.transpileModule(fs.readFileSync(notifyFile, 'utf8'), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText;
  function MockNotification(title, opts) {
    emitted.push({ title, body: opts?.body, tag: opts?.tag, icon: opts?.icon });
    this.close = () => {};
  }
  MockNotification.permission = 'granted';
  const mockDoc = {
    visibilityState: 'hidden',
    querySelector: () => ({ href: 'https://noevia.example.test/icon-180.png' }),
  };
  const mockWin = { Notification: MockNotification, focus: () => {} };
  const nMod = { exports: {} };
  vm.runInNewContext(notifyCode, {
    exports: nMod.exports,
    module: nMod,
    window: mockWin,
    document: mockDoc,
    Notification: MockNotification,
    JSON,
    require: (spec) => {
      if (spec === './safe-storage') {
        return {
          safeLocal: {
            get: (k) => storeMap.get(k) ?? null,
            set: (k, v) => storeMap.set(k, v),
            remove: (k) => storeMap.delete(k),
          },
        };
      }
      throw new Error(`unexpected import "${spec}" in shared/notify.ts`);
    },
  }, { filename: notifyFile });

  nMod.exports.notifyIfAway('Noevia', 'Task ready', 'task:1', 'replyFinished');
  assert.equal(emitted.length, 1, 'notifyIfAway emits when hidden + enabled + granted');
  assert.equal(JSON.stringify(emitted).includes(CANARY_MARKER), false, 'notify output must never contain canary');
  assert.equal(JSON.stringify(emitted).toLowerCase().includes('diary'), false, 'notify output must never mention diary');

  // Self-check that the scanner catches static & dynamic Diary fetches/imports (incl. novie-diary).
  const plantedFetch = scanOutsideSource('fixture.ts', "fetch('/api/diary/day?day=2099-12-31')");
  assert.ok(plantedFetch.some((h) => h.rule === 'diary-api-fetch'), 'scanner must catch planted /api/diary/day fetch');

  const plantedImport = scanOutsideSource('fixture.ts', "import { x } from '../../data/diary-talk';");
  assert.ok(plantedImport.some((h) => h.rule === 'diary-data-import'), 'scanner must catch static diary-talk import');

  const plantedDynDiary = scanOutsideSource('fixture.ts', "const m = await import('../../data/novie-diary');");
  assert.ok(plantedDynDiary.some((h) => h.rule === 'diary-data-import'), 'scanner must catch dynamic novie-diary import');

  const plantedDynSurf = scanOutsideSource('fixture.ts', "const d = await import('../../surfaces/Diary');");
  assert.ok(plantedDynSurf.some((h) => h.rule === 'diary-surface-import'), 'scanner must catch dynamic Diary surface import');
});
