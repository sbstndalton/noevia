'use strict';
// Controlled model and effort pickers with isolated screen catalogs (H15).
// Pure stateless display components under src/v2/components/model-selector/;
// compiled in-memory with esbuild and rendered in jsdom via node:test.
const test = require('node:test');
const assert = require('node:assert/strict');
const { readFileSync, readdirSync } = require('node:fs');
const path = require('node:path');
const ts = require('typescript');
const { buildSync } = require('esbuild');
const { JSDOM } = require('jsdom');
const React = require('react');

const SELECTOR_DIR = path.resolve(__dirname, '../../src/v2/components/model-selector');

function loadSelector() {
  const entry = path.join(SELECTOR_DIR, 'index.ts');
  const { outputFiles } = buildSync({
    entryPoints: [entry],
    bundle: true,
    write: false,
    packages: 'external',
    platform: 'node',
    format: 'cjs',
    jsx: 'automatic',
  });
  const mod = { exports: {} };
  const fn = new Function('require', 'module', 'exports', '__filename', '__dirname', outputFiles[0].text);
  fn(require, mod, mod.exports, entry, SELECTOR_DIR);
  return mod.exports;
}

const {
  createChatAdapter,
  createCodeAdapter,
  createDiaryLocalHomeAdapter,
  createNovieHelperAdapter,
  createTasksAdapter,
  ProviderModelPicker,
  TraitsPicker,
} = loadSelector();

const home = {
  id: 'local', label: 'Local', providerKind: 'home', source: 'home', available: true,
  status: 'ready', isResident: true, vision: true, reasoning: true,
  efforts: [{ id: 'low', label: 'Low', isDefault: true }, { id: 'high', label: 'High' }],
};
const local = { ...home, source: 'diary-local' };
const cloud = {
  id: 'remote', label: 'Remote', providerKind: 'cloud', source: 't3', available: true,
};
const owner = { isOwner: true, cloudEnabled: true };
const catalog = [cloud, home];

test('Diary accepts local home picks only and has no Auto route', () => {
  const diary = createDiaryLocalHomeAdapter([local]);
  assert.equal(diary.allowAuto, false);
  assert.deepEqual(diary.select('local'), {
    modelId: 'local', userOverridden: true, selectionScope: 'diary', allAtHome: true,
  });
  assert.throws(() => diary.select(null));
  assert.throws(() => diary.select('remote'));
});

test('Diary rejects a cloud row even in a local catalog', () => {
  assert.throws(
    () => createDiaryLocalHomeAdapter([local, { ...local, id: 'bad', providerKind: 'cloud' }]),
    /local home catalog/,
  );
});

test('Diary refuses T3 and shared home providers, including disguised instances', () => {
  for (const row of [
    cloud, home, { ...home, source: 't3' }, { ...local, instanceId: 'external' },
    { ...local, driverKind: 'acp' }, { ...home, source: undefined },
  ]) {
    assert.throws(() => createDiaryLocalHomeAdapter([row]), /local home catalog/);
  }
});

test('Novie refuses self selection', () => {
  assert.throws(
    () => createNovieHelperAdapter(catalog, { ...owner, target: 'novie_self' }),
    /task helper/,
  );
});

test('Novie manual and Auto picks apply to task helpers only', () => {
  const helper = createNovieHelperAdapter(catalog, { ...owner, target: 'task_helper' });
  assert.equal(helper.selectionScope, 'task_helper');
  assert.deepEqual(helper.select('remote'), {
    selectionScope: 'task_helper', modelId: 'remote', userOverridden: true, allAtHome: false,
  });
  assert.equal(helper.select(null).selectionScope, 'task_helper');
});

for (const [scope, create] of [
  ['chat', createChatAdapter],
  ['code', createCodeAdapter],
  ['tasks', createTasksAdapter],
  ['task_helper', createNovieHelperAdapter],
]) {
  test(`${scope} orders home first and explicit picks override Auto`, () => {
    const picker = create(catalog, owner);
    assert.deepEqual(picker.models.map((m) => m.id), ['local', 'remote']);
    assert.deepEqual(picker.select(null), {
      selectionScope: scope, modelId: null, allAtHome: false, userOverridden: false,
    });
    for (const id of ['local', 'remote']) {
      assert.deepEqual(picker.select(id), {
        selectionScope: scope, modelId: id, allAtHome: false, userOverridden: true,
      });
    }
  });

  test(`${scope} closes cloud for non-owners, closed gates and all-at-home tasks`, () => {
    for (const options of [
      undefined, { isOwner: true }, { cloudEnabled: true },
      { ...owner, isOwner: false }, { ...owner, cloudEnabled: false }, { ...owner, allAtHome: true },
    ]) {
      const picker = create(catalog, options);
      assert.deepEqual(picker.models.map((m) => m.id), ['local']);
      assert.throws(() => picker.select('remote'));
      assert.equal(picker.select(null).allAtHome, true);
      assert.equal(picker.select('local').userOverridden, true);
    }
  });
}

test('picks use the original catalog even when the input changes', () => {
  const entry = { ...home };
  const picker = createChatAdapter([entry]);
  Object.assign(entry, { id: 'changed', providerKind: 'cloud' });
  assert.equal(picker.models[0].providerKind, 'home');
  assert.throws(() => picker.select('changed'));
  assert.equal(picker.select('local').userOverridden, true);
});

test('unknown, disabled and ambiguous picks fail closed', () => {
  const picker = createCodeAdapter([{ ...home, available: false }]);
  assert.throws(() => picker.select('local'));
  assert.throws(() => picker.select('other'));
  assert.throws(() => createChatAdapter([home, { ...cloud, id: home.id }], owner));
  assert.throws(() => createTasksAdapter([{ ...home, id: ' ' }]));
});

const DOM_KEYS = ['window', 'document', 'HTMLElement', 'SVGElement', 'Element', 'Node', 'Event', 'MouseEvent'];
let sharedDom = null;
let savedDomDescriptors = null;
let savedActEnv = undefined;

function ensureDom() {
  if (sharedDom) return sharedDom;
  sharedDom = new JSDOM('<!doctype html><body></body>');
  savedDomDescriptors = Object.fromEntries(
    DOM_KEYS.map((k) => [k, Object.getOwnPropertyDescriptor(globalThis, k)]),
  );
  savedActEnv = Object.getOwnPropertyDescriptor(globalThis, 'IS_REACT_ACT_ENVIRONMENT');
  for (const k of DOM_KEYS) {
    Object.defineProperty(globalThis, k, {
      value: sharedDom.window[k],
      configurable: true,
      writable: true,
    });
  }
  Object.defineProperty(globalThis, 'IS_REACT_ACT_ENVIRONMENT', {
    value: true,
    configurable: true,
    writable: true,
  });
  return sharedDom;
}

test.after(async () => {
  if (!sharedDom) return;
  // Let any remaining React 19 scheduler/MessageChannel callbacks flush before tearing down jsdom.
  await new Promise((resolve) => {
    const ch = new MessageChannel();
    ch.port1.onmessage = () => { ch.port1.close(); resolve(); };
    ch.port2.postMessage(null);
  });
  await new Promise((resolve) => setTimeout(resolve, 50));
  const dom = sharedDom;
  sharedDom = null;
  for (const k of DOM_KEYS) {
    if (savedDomDescriptors && savedDomDescriptors[k]) {
      Object.defineProperty(globalThis, k, savedDomDescriptors[k]);
    } else {
      delete globalThis[k];
    }
  }
  if (savedActEnv) {
    Object.defineProperty(globalThis, 'IS_REACT_ACT_ENVIRONMENT', savedActEnv);
  } else {
    delete globalThis.IS_REACT_ACT_ENVIRONMENT;
  }
  savedDomDescriptors = null;
  savedActEnv = undefined;
  dom.window.close();
});

function render(element, inspect) {
  const { window } = ensureDom();
  const { flushSync } = require('react-dom');
  const { createRoot } = require('react-dom/client');
  const host = window.document.createElement('div');
  window.document.body.append(host);
  const root = createRoot(host);
  try {
    React.act(() => { flushSync(() => root.render(element)); });
    React.act(() => { inspect(host); });
  } finally {
    try {
      React.act(() => { flushSync(() => root.unmount()); });
    } finally {
      host.remove();
    }
  }
}

test('model trigger and effort column reflect props and emit controlled choices', () => {
  const picker = createChatAdapter([...catalog, { ...home, id: 'off', available: false }], owner);
  const picks = [];
  const efforts = [];
  render(
    React.createElement(ProviderModelPicker, {
      ...picker,
      selectedModelId: 'local',
      onSelect: (id) => picks.push(id),
      effort: 'low',
      onEffortChange: (id) => efforts.push(id),
    }),
    (host) => {
      const trigger = host.querySelector('[data-chat-provider-model-picker]');
      assert.equal(trigger.getAttribute('aria-label'), 'Model: Local, Low');
      const buttons = host.querySelectorAll('[data-model-picker-content] button');
      assert.equal(buttons.length, 4);
      assert.equal(buttons[0].getAttribute('aria-pressed'), 'true');
      assert.equal(buttons[1].disabled, true);
      assert.equal(buttons[2].textContent, 'Auto');
      assert.match(buttons[3].textContent, /Remote/);
      buttons[1].click();
      buttons[3].click();
      buttons[2].click();
      assert.deepEqual(picks, ['remote', null]);
      assert.ok(host.querySelector('[data-composer-effort-glyph]'));
      assert.ok(host.querySelector('[data-trait="vision"]'));
      assert.ok(host.querySelector('[data-trait="reasoning"]'));
      host.querySelector('input[value="high"]').click();
      assert.deepEqual(efforts, ['high']);
      assert.equal(trigger.getAttribute('aria-label'), 'Model: Local, Low');
    },
  );
});

test('stale selection cannot leak a cloud label or options into Diary', () => {
  render(
    React.createElement(ProviderModelPicker, {
      ...createDiaryLocalHomeAdapter([local]),
      selectedModelId: 'remote',
      onSelect: () => assert.fail(),
    }),
    (host) => {
      assert.doesNotMatch(host.textContent, /Remote|Auto|Cloud/);
      assert.match(host.textContent, /Model unavailable/);
      assert.equal(host.querySelectorAll('[aria-pressed="true"]').length, 0);
    },
  );
});

test('residency requires positive evidence even with a stale resident flag', () => {
  function badge(model, expected) {
    render(
      React.createElement(TraitsPicker, {
        model,
        effort: null,
        onEffortChange: () => assert.fail(),
      }),
      (host) => {
        const status = host.querySelector('[data-resident]');
        assert.equal(status.getAttribute('data-resident'), String(expected));
        assert.equal(status.textContent?.trim() === 'In memory', expected);
      },
    );
  }
  badge(home, true);
  for (const status of ['sleeping', 'unknown', 'loading', 'offline', undefined]) {
    badge({ ...home, status }, false);
  }
  badge({ ...home, isResident: undefined }, false);
  badge({ ...home, isResident: false }, false);
  badge({ ...home, available: false }, false);
});

// A closed dependency list also catches new aliases, barrel re-exports,
// type-only imports and dynamically constructed module names.
function forbiddenImports(file, source) {
  const allowed = new Set(['react', './adapters', './TraitsPicker', './ProviderModelPicker', './index']);
  const failures = [];
  function check(specifier) {
    if (!specifier || !ts.isStringLiteral(specifier) || !allowed.has(specifier.text)) {
      failures.push(`${file}: ${specifier ? specifier.getText() : 'dynamic import'}`);
    }
  }
  function visit(node) {
    if (ts.isImportDeclaration(node)) check(node.moduleSpecifier);
    if (ts.isExportDeclaration(node) && node.moduleSpecifier) check(node.moduleSpecifier);
    if (ts.isImportEqualsDeclaration(node) && ts.isExternalModuleReference(node.moduleReference)) {
      check(node.moduleReference.expression);
    }
    if (ts.isImportTypeNode(node) && ts.isLiteralTypeNode(node.argument)) check(node.argument.literal);
    if (ts.isCallExpression(node) && (node.expression.kind === ts.SyntaxKind.ImportKeyword ||
      (ts.isIdentifier(node.expression) && node.expression.text === 'require'))) check(node.arguments[0]);
    if (ts.isIdentifier(node) && ['WebSocket', 'XMLHttpRequest', 'fetch', 'EventSource'].includes(node.text)) {
      failures.push(`${file}: ${node.text}`);
    }
    ts.forEachChild(node, visit);
  }
  visit(ts.createSourceFile(file, source, ts.ScriptTarget.Latest, true));
  return failures;
}

test('selector has zero runtime, Effect, store or transport imports', () => {
  const failures = [];
  const scanned = [];
  function scan(dir) {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const file = path.join(dir, entry.name);
      if (entry.isDirectory()) scan(file);
      else {
        const rel = path.relative(SELECTOR_DIR, file);
        scanned.push(rel);
        failures.push(...forbiddenImports(rel, readFileSync(file, 'utf8')));
      }
    }
  }
  scan(SELECTOR_DIR);
  assert.deepEqual(
    scanned.sort(),
    ['ProviderModelPicker.tsx', 'TraitsPicker.tsx', 'adapters.ts', 'index.ts'],
  );
  assert.deepEqual(failures, []);
});

test('import lint detects planted imports and socket calls', () => {
  for (const code of [
    "import type { Driver } from '@t3tools/client-runtime'",
    "import 'effect'", "export * from '../state/providers'", "require('ws')",
    "import('~/rpc/client')", "import(name)", "new WebSocket(url)",
    "type Entry = import('./providerStore').Entry",
  ]) assert.ok(forbiddenImports('probe.ts', code).length > 0, code);
});
