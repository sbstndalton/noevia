'use strict';
// Reads the source of every Settings page and lists the words its controls are called by: section titles, rows, switches, fields, choices and buttons. The list the
// search uses (src/v2/lib/settings-labels.ts) is held against this one, so a new control that the search can't find turns a test red.
// Plain text reading, no compiler: a page's controls are written as `label={t('key')}` or as `<Button>{t('key')}</Button>`.
//   node tests/client/settings-label-scan.cjs --write     writes src/v2/lib/settings-labels.ts anew
const fs = require('node:fs');
const path = require('node:path');
const V2 = path.join(__dirname, '../../src/v2');

/** Where each page is written. `File#Name` is one component of a file. */
const SOURCES = {
  Appearance: ['shell/AppearancePage', 'shell/ThemePicker', 'shell/LogoPicker', 'shell/SettingsPage#ResetUiButton'],
  Layout: ['shell/SettingsPage#LayoutPane', 'shell/SettingsPage#ScreenLayout', 'shell/LayoutEditor'],
  Mods: ['shell/ModsPane', 'shell/DescribeChange'],
  Account: ['shell/SettingsPanes#AccountPane', 'shell/SettingsPanes#PasskeysSection', 'shell/MfaSection', 'shell/SignedInDevices', 'shell/NovieDiarySwitch'],
  Devices: ['shell/DevicesPane', 'shell/HermesAppCard'],
  Assistant: ['shell/AssistantPane'],
  Memory: ['shell/MemoryPane', 'shell/BrainMemorySection'],
  Integrations: ['shell/StorageSection', 'shell/ConnectorsSection', 'surfaces/DiaryStorage'],
  Privacy: ['shell/SettingsPanes#PrivacyPane'],
  Constitution: ['shell/ConstitutionPane'],
  'Your data': ['shell/DataPane#ExportImport', 'shell/DataPane#RetentionSection'],
  Providers: ['shell/ProvidersModelsPane', 'shell/ProvidersSection', 'shell/AgentProvidersCard', 'shell/PlanUsage', 'surfaces/CliProviders'],
  Engine: ['shell/SettingsPanes#EnginePane'],
  Environments: ['shell/EnvironmentsPane', 'shell/SettingsPage#WorkspacesJumpSection'],
  Members: ['shell/AdminPanes#Members'],
  Backups: ['shell/BackupsPane'],
  'Web address': ['shell/WebAddressPane'],
  'Service tokens': ['shell/ServiceTokensPane', 'shell/DiaryTaintStatus'],
  General: ['shell/MorePanes#GeneralPane', 'shell/SettingsPanes#PreferencesSection', 'shell/SettingsPanes#LanguageSection'],
  Keybindings: ['shell/MorePanes#KeybindingsPane'],
  About: ['shell/MorePanes#AboutPane'],
  Archive: ['shell/DataPane#ArchivedSection'],
  Agent: ['shell/AgentPane'],
};
/** The rest of the Models page: mostly for administrators, so only they find it by these words. */
const ADMIN_SOURCES = { Engine: ['shell/AutoRolesEditor', 'surfaces/Engine', 'surfaces/EngineAdmin', 'surfaces/EngineGet', 'surfaces/EngineConnections', 'surfaces/EngineLive', 'surfaces/EngineCalibration', 'surfaces/EngineDevices', 'surfaces/EngineSlots'] };
const TAGS = 'h1|h2|h3|h4|h5|button|Button|label|legend|summary|AlertDialogTrigger';
/** Said on buttons everywhere: they name what to do next, not a setting. */
const EVERYWHERE = /^(try again|retry|cancel|save|close|done|back|next|continue|refresh|reload|undo|yes|no|ok|show|hide|copy|copied|add|remove|delete|edit|change|open|stop|more|less|show more|show less|not now|got it|saving…|loading…)$/i;

function balanced(src, at) { // the text of `{...}` that opens at `at`
  let depth = 0;
  for (let i = at; i < src.length; i++) { if (src[i] === '{') depth++; else if (src[i] === '}' && --depth === 0) return src.slice(at, i + 1); }
  return src.slice(at);
}
function read(source) {
  const [file, name] = source.split('#');
  const src = fs.readFileSync(path.join(V2, `${file}.tsx`), 'utf8');
  if (!name) return src;
  const start = src.search(new RegExp(`^(export )?function ${name}\\b`, 'm'));
  if (start < 0) throw new Error(`${source}: no such component; update SOURCES`);
  return src.slice(start, src.indexOf('\n}\n', start) + 3);
}
/** Every key and every put-together key (`settings.prefs.*`) in a piece of code. */
const keysIn = (code) => [...code.matchAll(/\bt\(\s*(?:[^'"`()]*\?\s*)?'([\w.]+)'(?:\s*:\s*'([\w.]+)')?/g)].flatMap((m) => [m[1], m[2]].filter(Boolean))
  .concat([...code.matchAll(/\bt\(\s*`([\w.]+)\$\{/g)].map((m) => `${m[1]}*`));
function labelKeys(src) {
  const out = [];
  for (const m of src.matchAll(/\b(?:label|title|aria-label|addLabel|heading)=\{/g)) {
    const before = src.slice(Math.max(0, src.lastIndexOf('<', m.index)), m.index);
    if (/^<(AlertDialog|Dialog|Confirm|Tooltip|StatusDot)/.test(before)) continue; // a question that opens later, not a control
    out.push(...keysIn(balanced(src, m.index + m[0].length - 1)));
  }
  for (const m of src.matchAll(new RegExp(`<(${TAGS})\\b[^]*?</\\1>`, 'g'))) {
    let body = m[0]; // only what stands between the tags: the attributes were read above
    let depth = 0, i = 0;
    for (; i < body.length; i++) { const c = body[i]; if (c === '{') depth++; else if (c === '}') depth--; else if (c === '>' && depth === 0 && body[i - 1] !== '=') break; }
    out.push(...keysIn(body.slice(i + 1)));
  }
  for (const m of src.matchAll(/\b(?:label|title): t\(/g)) out.push(...keysIn(src.slice(m.index, m.index + 90).split('\n')[0]));
  for (const m of src.matchAll(/\bconst TITLE\b[^\n]*/g)) out.push(...keysIn(m[0]));
  for (const m of src.matchAll(/^\s*\[t\('([\w.]+)'\),/gm)) out.push(m[1]);
  return out;
}
let english;
function catalogue() {
  if (english) return english;
  english = {};
  for (const area of fs.readdirSync(path.join(V2, 'i18n'), { withFileTypes: true })) {
    if (!area.isDirectory()) continue;
    for (const m of fs.readFileSync(path.join(V2, 'i18n', area.name, 'en-GB.ts'), 'utf8').matchAll(/^\s*"([\w.]+)": ("(?:[^"\\]|\\.)*")/gm)) english[m[1]] = { area: area.name, text: JSON.parse(m[2]) };
  }
  return english;
}
function scan(from = SOURCES) {
  const words = catalogue();
  return Object.fromEntries(Object.entries(from).map(([page, sources]) => {
    const found = sources.flatMap((s) => labelKeys(read(s))).flatMap((k) => (k.endsWith('*') ? Object.keys(words).filter((w) => w.startsWith(k.slice(0, -1)) && !w.slice(k.length - 1).includes('.')) : words[`${k}.one`] ? [] : [k]));
    return [page, [...new Set(found)].filter((k) => {
      if (!words[k]) throw new Error(`${page}: ${k} is no known text`);
      const text = words[k].text;
      return !/\{\w+\}/.test(text) && !EVERYWHERE.test(text) && !/[.?!…]$/.test(text) && text.length <= 60;
    }).sort()];
  }));
}
const FILE = path.join(V2, 'lib/settings-labels.ts');
function render() {
  const mine = scan(), admin = scan(ADMIN_SOURCES);
  const areas = [...new Set([...Object.values(mine), ...Object.values(admin)].flat().map((k) => catalogue()[k].area))].sort();
  const list = (all) => Object.entries(all).map(([page, keys]) => `  ${/ /.test(page) ? `'${page}'` : page}: [\n${keys.map((k) => `    '${k}',\n`).join('')}  ],\n`).join('');
  return `// Written by tests/client/settings-label-scan.cjs --write from the source of the Settings pages; not by hand.
// What every control on a Settings page is called, so that the Settings search finds it by its own label in every language. Fetched when the search is first
// used: it brings the words of all these pages with it.
import type { V2Key } from '../i18n/keys';
${areas.map((a) => `import '../i18n/${a}';\n`).join('')}
export const SETTINGS_LABELS: Readonly<Record<string, readonly V2Key[]>> = {
${list(mine)}};

/** Found by an administrator only. */
export const SETTINGS_ADMIN_LABELS: Readonly<Record<string, readonly V2Key[]>> = {
${list(admin)}};
`;
}
module.exports = { scan, catalogue, render, FILE, SOURCES, ADMIN_SOURCES };
if (require.main === module) {
  if (process.argv.includes('--write')) fs.writeFileSync(FILE, render());
  for (const [page, keys] of [...Object.entries(scan()), ...Object.entries(scan(ADMIN_SOURCES))]) console.log(`${page} (${keys.length}): ${keys.map((k) => catalogue()[k].text).join(' | ')}`);
}
