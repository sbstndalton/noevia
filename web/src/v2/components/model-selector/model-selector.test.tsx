// @vitest-environment jsdom
// Run with vitest run --globals. The app itself has no Vitest dependency.
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { dirname, join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';
import ts from 'typescript';
import { flushSync } from 'react-dom';
import { createRoot } from 'react-dom/client';
import {
  createChatAdapter, createCodeAdapter, createDiaryLocalHomeAdapter,
  createNovieHelperAdapter, createTasksAdapter, ProviderModelPicker, TraitsPicker,
  type CatalogModel, type DiaryLocalModel, type PickerModel,
} from './index';

declare function test(name: string, run: () => void): void;

const home = {
  id: 'local', label: 'Local', providerKind: 'home', source: 'home', available: true,
  status: 'ready', isResident: true, vision: true, reasoning: true,
  efforts: [{ id: 'low', label: 'Low', isDefault: true }, { id: 'high', label: 'High' }],
} as const satisfies CatalogModel;
const local = { ...home, source: 'diary-local' } as const satisfies DiaryLocalModel;
const cloud = {
  id: 'remote', label: 'Remote', providerKind: 'cloud', source: 't3', available: true,
} as const satisfies CatalogModel;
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
  // @ts-expect-error Simulate an untyped catalog trying to smuggle in a cloud row.
  assert.throws(() => createDiaryLocalHomeAdapter([local, { ...local, id: 'bad', providerKind: 'cloud' }]),
    /local home catalog/);
});

test('Diary refuses T3 and shared home providers, including disguised instances', () => {
  for (const row of [cloud, home, { ...home, source: 't3' }, { ...local, instanceId: 'external' },
    { ...local, driverKind: 'acp' }, { ...home, source: undefined }]) {
    assert.throws(() => createDiaryLocalHomeAdapter([row as unknown as DiaryLocalModel]), /local home catalog/);
  }
});

test('Novie refuses self selection', () => {
  // @ts-expect-error Check the runtime wall even for an untyped caller.
  assert.throws(() => createNovieHelperAdapter(catalog, { ...owner, target: 'novie_self' }),
    /task helper/);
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
  ['chat', createChatAdapter], ['code', createCodeAdapter], ['tasks', createTasksAdapter],
  ['task_helper', createNovieHelperAdapter],
] as const) {
  test(`${scope} orders home first and explicit picks override Auto`, () => {
    const picker = create(catalog, owner);
    assert.deepEqual(picker.models.map(m => m.id), ['local', 'remote']);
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
    for (const options of [undefined, { isOwner: true }, { cloudEnabled: true },
      { ...owner, isOwner: false }, { ...owner, cloudEnabled: false }, { ...owner, allAtHome: true }]) {
      const picker = create(catalog, options);
      assert.deepEqual(picker.models.map(m => m.id), ['local']);
      assert.throws(() => picker.select('remote'));
      assert.equal(picker.select(null).allAtHome, true);
      assert.equal(picker.select('local').userOverridden, true);
    }
  });
}

test('picks use the original catalog even when the input changes', () => {
  const entry: CatalogModel = { ...home };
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

function render(element: React.ReactNode, inspect: (host: HTMLElement) => void) {
  const host = document.createElement('div');
  document.body.append(host);
  const root = createRoot(host);
  try {
    flushSync(() => root.render(element));
    inspect(host);
  } finally {
    flushSync(() => root.unmount());
    host.remove();
  }
}

test('model trigger and effort column reflect props and emit controlled choices', () => {
  const picker = createChatAdapter([...catalog, { ...home, id: 'off', available: false }], owner);
  const picks: (string | null)[] = [];
  const efforts: string[] = [];
  render(<ProviderModelPicker {...picker} selectedModelId="local" onSelect={id => picks.push(id)}
    effort="low" onEffortChange={id => efforts.push(id)} />, host => {
    const trigger = host.querySelector('[data-chat-provider-model-picker]')!;
    assert.equal(trigger.getAttribute('aria-label'), 'Model: Local, Low');
    const buttons = host.querySelectorAll<HTMLButtonElement>('[data-model-picker-content] button');
    assert.equal(buttons.length, 4);
    assert.equal(buttons[0].getAttribute('aria-pressed'), 'true');
    assert.equal(buttons[1].disabled, true);
    assert.equal(buttons[2].textContent, 'Auto');
    assert.match(buttons[3].textContent!, /Remote/);
    buttons[1].click();
    buttons[3].click();
    buttons[2].click();
    assert.deepEqual(picks, ['remote', null]);
    assert.ok(host.querySelector('[data-composer-effort-glyph]'));
    assert.ok(host.querySelector('[data-trait="vision"]'));
    assert.ok(host.querySelector('[data-trait="reasoning"]'));
    host.querySelector<HTMLInputElement>('input[value="high"]')!.click();
    assert.deepEqual(efforts, ['high']);
    assert.equal(trigger.getAttribute('aria-label'), 'Model: Local, Low');
  });
});

test('stale selection cannot leak a cloud label or options into Diary', () => {
  render(<ProviderModelPicker {...createDiaryLocalHomeAdapter([local])} selectedModelId="remote"
    onSelect={() => assert.fail()} />, host => {
    assert.doesNotMatch(host.textContent!, /Remote|Auto|Cloud/);
    assert.match(host.textContent!, /Model unavailable/);
    assert.equal(host.querySelectorAll('[aria-pressed="true"]').length, 0);
  });
});

test('residency requires positive evidence even with a stale resident flag', () => {
  function badge(model: PickerModel, expected: boolean) {
    render(<TraitsPicker model={model} effort={null} onEffortChange={() => assert.fail()} />, host => {
      const status = host.querySelector('[data-resident]')!;
      assert.equal(status.getAttribute('data-resident'), String(expected));
      assert.equal(status.textContent?.trim() === 'In memory', expected);
    });
  }
  badge(home, true);
  for (const status of ['sleeping', 'unknown', 'loading', 'offline', undefined] as const) {
    badge({ ...home, status }, false);
  }
  badge({ ...home, isResident: undefined }, false);
  badge({ ...home, isResident: false }, false);
  badge({ ...home, available: false }, false);
});

// A closed dependency list also catches new aliases, barrel re-exports,
// type-only imports and dynamically constructed module names.
function forbiddenImports(file: string, source: string, isTest = false) {
  const allowed = new Set(['react', './adapters', './TraitsPicker', './ProviderModelPicker', './index']);
  if (isTest) {
    for (const name of ['node:assert/strict', 'node:fs', 'node:path', 'node:url',
      'react-dom', 'react-dom/client', 'typescript']) allowed.add(name);
  }
  const failures: string[] = [];
  function check(specifier: ts.Node | undefined) {
    if (!specifier || !ts.isStringLiteral(specifier) || !allowed.has(specifier.text)) {
      failures.push(`${file}: ${specifier?.getText() ?? 'dynamic import'}`);
    }
  }
  function visit(node: ts.Node) {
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
  const current = fileURLToPath(import.meta.url);
  const root = dirname(current);
  const failures: string[] = [];
  function scan(dir: string) {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const file = join(dir, entry.name);
      if (entry.isDirectory()) scan(file);
      else failures.push(...forbiddenImports(relative(root, file), readFileSync(file, 'utf8'), file === current));
    }
  }
  scan(root);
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
