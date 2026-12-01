// The v2 translation store: no React, no DOM, so node tests load it directly.
//
// Strings live in AREAS (auth, shell, chat, settings, ...), each a folder src/v2/i18n/<area>/ holding en-GB.ts (the source and the
// fallback), one file per other locale, and an index.ts that registers them. An area's English is imported statically by the screens
// that use it, so English is always there on the first render; every other locale's part is its own build chunk, requested only once the
// area's code has loaded, never on the first paint. A key a locale lacks, or whose chunk failed, shows English: never the key.
//
// Interface locale rules (saved choice, browser language, en-GB) are the shared ones (shared/i18n/core.ts), already in the first-load bundle.
import { BASE_LOCALE, SUPPORTED, interpolate } from '../../shared/i18n/core';
import type { Params } from '../../shared/i18n/core';

export { BASE_LOCALE, SUPPORTED };
export type { Params };
export type Table = Readonly<Record<string, string>>;
export type Loader = () => Promise<Table>;
/** One area's non-English parts: a fixed map of build-time chunks, never a path built from a value. */
export type Loaders = Readonly<Partial<Record<string, Loader>>>;

const tables = new Map<string, Record<string, string>>();
const areaLoaders = new Map<string, Loaders>();
const settled = new Set<string>(); // `${area}|${locale}` loaded, failed or nothing to load
const inFlight = new Set<string>();
const listeners = new Set<() => void>();
let version = 0;
let wanted = BASE_LOCALE;

const bump = () => { version += 1; for (const fn of [...listeners]) fn(); };

/** Subscribe to "something loaded or changed" (useSyncExternalStore's subscribe). */
export function subscribe(fn: () => void): () => void { listeners.add(fn); return () => { listeners.delete(fn); }; }
export function getVersion(): number { return version; }

function merge(locale: string, table: Table): void {
  const have = tables.get(locale) ?? {};
  tables.set(locale, Object.assign(have, table));
}

function load(area: string, locale: string): void {
  const id = `${area}|${locale}`;
  if (locale === BASE_LOCALE || settled.has(id) || inFlight.has(id)) return;
  const loader = areaLoaders.get(area)?.[locale];
  if (!loader) { settled.add(id); return; }
  inFlight.add(id);
  loader().then((table) => { merge(locale, table); }, (error: unknown) => {
    // Once per area and locale, and not retried in this page: the interface stays English for that area.
    console.warn(`Interface translation ${id} could not be loaded; showing English.`, error);
  }).finally(() => { inFlight.delete(id); settled.add(id); bump(); });
}

/** Registers an area: its English now, its other locales as loaders. Safe to call more than once (a second call is ignored). */
export function defineArea(area: string, english: Table, loaders: Loaders): void {
  if (areaLoaders.has(area)) return;
  areaLoaders.set(area, loaders);
  merge(BASE_LOCALE, english);
  load(area, wanted);
  bump();
}

/** The locale the interface is being shown in: loads every registered area's part for it (and for areas that register later). */
export function wantLocale(locale: string): void {
  const next = SUPPORTED.includes(locale) ? locale : BASE_LOCALE;
  if (next === wanted) return;
  wanted = next;
  for (const area of areaLoaders.keys()) load(area, next);
  bump();
}

/** True when everything registered so far has its part of the locale in memory, or has already failed for good. English is always ready. */
export function isReady(locale: string): boolean {
  if (locale === BASE_LOCALE) return true;
  for (const area of areaLoaders.keys()) { if (!settled.has(`${area}|${locale}`)) return false; }
  return true;
}

/** Resolves once isReady(locale) (used by tests and by start-up). */
export function whenReady(locale: string, timeoutMs = 4000): Promise<boolean> {
  wantLocale(locale);
  if (isReady(locale)) return Promise.resolve(true);
  return new Promise((resolve) => {
    const timer = setTimeout(() => { off(); resolve(isReady(locale)); }, timeoutMs);
    const off = subscribe(() => { if (isReady(locale)) { clearTimeout(timer); off(); resolve(true); } });
  });
}

const own = (locale: string, key: string): string | undefined => {
  const text = tables.get(locale)?.[key];
  return typeof text === 'string' && text ? text : undefined;
};

/** A key's text for a locale: that locale, then British English (the only fallback), else undefined. */
export function lookup(locale: string, key: string): string | undefined {
  return own(locale, key) ?? own(BASE_LOCALE, key);
}

/** A message with {name} placeholders filled. A key nobody registered returns '' (and warns once): a raw key is never shown. */
export function translate(locale: string, key: string, params?: Params): string {
  const text = lookup(locale, key);
  if (text === undefined) { warnMissing(key); return ''; }
  return interpolate(text, params);
}

/** `${key}.one` or `${key}.other`, chosen by the locale's own plural rules; {count} is always available. */
export function translatePlural(locale: string, key: string, count: number, params?: Params): string {
  let form = 'other';
  try { form = new Intl.PluralRules(locale).select(count) === 'one' ? 'one' : 'other'; } catch { form = count === 1 ? 'one' : 'other'; }
  return translate(locale, `${key}.${form}`, { count, ...params });
}

const warned = new Set<string>();
function warnMissing(key: string): void {
  if (warned.has(key)) return;
  warned.add(key);
  console.warn(`Interface string "${key}" is not registered in any v2 area (its area module was not imported).`);
}

/** Test hook: forget everything (registered areas included). */
export function resetRegistryForTests(): void {
  tables.clear(); areaLoaders.clear(); settled.clear(); inFlight.clear(); warned.clear(); wanted = BASE_LOCALE; version += 1;
}
/** Test hook: forget what has been loaded for locales other than English, keeping the registered areas (a test can then watch a chunk arrive again). */
export function forgetLoadedForTests(): void {
  for (const locale of [...tables.keys()]) if (locale !== BASE_LOCALE) tables.delete(locale);
  settled.clear(); inFlight.clear(); warned.clear(); wanted = BASE_LOCALE; version += 1;
}
/** Test hook: replace one chunk's loader (a slow or failing one). */
export function overrideLoaderForTests(area: string, locale: string, loader: Loader): void {
  areaLoaders.set(area, { ...(areaLoaders.get(area) ?? {}), [locale]: loader });
}
