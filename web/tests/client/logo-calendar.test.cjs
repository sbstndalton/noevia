'use strict';
const srcPath = require('./src-path.cjs');
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');
function load(file, extra = {}, deps = {}) {
  const exports = {};
  vm.runInNewContext(ts.transpileModule(fs.readFileSync(srcPath(file), 'utf8'), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText, { exports, require: m => deps[m] ?? deps[m.replace('./shared/', './')] ?? require(m), ...extra });
  return exports;
}
const calendar = load('logo-calendar.ts');
const hemi = load('hemisphere.ts');
// All data is synthetic. No real settings, network or inference.

test('seasons per month in both hemispheres (meteorological, local month)', () => {
  const north = ['winter','winter','spring','spring','spring','summer','summer','summer','autumn','autumn','autumn','winter'];
  const south = ['summer','summer','autumn','autumn','autumn','winter','winter','winter','spring','spring','spring','summer'];
  for (let month = 0; month < 12; month++) {
    for (const day of [1, 28]) {
      const date = new Date(2026, month, day);
      assert.equal(calendar.calendarLogo('north', date), north[month], `north ${month}`);
      assert.equal(calendar.calendarLogo('south', date), south[month], `south ${month}`);
    }
  }
  assert.equal(calendar.calendarLogo('south', new Date('invalid')), 'default');
});
test('the monthly occasion palettes are gone from the palette list', () => {
  assert.deepEqual(Array.from(calendar.LOGO_PALETTES), ['default', 'spring', 'summer', 'autumn', 'winter']);
  let current = 'default'; const seen = [];
  for (let i = 0; i < calendar.LOGO_PALETTES.length; i++) { current = calendar.nextLogoPalette(current); seen.push(current); }
  assert.deepEqual(Array.from(seen), ['spring', 'summer', 'autumn', 'winter', 'default']);
});
test('time zone to hemisphere, including edge zones', () => {
  const south = ['Australia/Sydney', 'Australia/Perth', 'Australia/Darwin', 'Australia/Lord_Howe', 'Pacific/Auckland', 'Pacific/Chatham',
    'Pacific/Fiji', 'America/Sao_Paulo', 'America/Argentina/Buenos_Aires', 'America/Argentina/Ushuaia', 'America/Santiago', 'America/Lima',
    'America/Montevideo', 'America/Asuncion', 'Africa/Johannesburg', 'Africa/Windhoek', 'Africa/Maputo', 'Indian/Mauritius',
    'Atlantic/Stanley', 'Antarctica/McMurdo', 'Antarctica/Troll', 'Brazil/East', 'Chile/Continental'];
  for (const zone of south) assert.equal(hemi.hemisphereForTimeZone(zone), 'south', zone);
  const north = ['Europe/Oslo', 'Europe/London', 'America/New_York', 'America/Mexico_City', 'Asia/Tokyo', 'Asia/Kolkata', 'Africa/Cairo', 'Africa/Lagos',
    'Pacific/Honolulu', 'UTC', 'Etc/UTC', 'America/Bogota'];
  for (const zone of north) assert.equal(hemi.hemisphereForTimeZone(zone), 'north', zone);
});
test('equatorial and unknown zones default to north', () => {
  // Documented choice: near the equator either answer is acceptable, so Jakarta, Nairobi, Manaus stay north.
  for (const zone of ['Asia/Jakarta', 'Africa/Nairobi', 'America/Manaus', 'America/Guayaquil', 'Pacific/Galapagos', 'Asia/Singapore']) {
    assert.equal(hemi.hemisphereForTimeZone(zone), 'north', zone);
  }
  for (const bad of [undefined, null, '', '   ', 'Not/AZone', 42, {}]) assert.equal(hemi.hemisphereForTimeZone(bad), 'north');
  assert.equal(hemi.hemisphereForTimeZone(' Australia/Perth '), 'south');
});
test('detectHemisphere reads the browser time zone and never throws', () => {
  const withZone = tz => load('hemisphere.ts', { Intl: { DateTimeFormat: () => ({ resolvedOptions: () => ({ timeZone: tz }) }) } }, { './logo-calendar': calendar });
  assert.equal(withZone('Pacific/Auckland').detectHemisphere(), 'south');
  assert.equal(withZone('Europe/Oslo').detectHemisphere(), 'north');
  assert.equal(load('hemisphere.ts', { Intl: { DateTimeFormat: () => { throw new Error('no intl'); } } }).detectHemisphere(), 'north');
});
