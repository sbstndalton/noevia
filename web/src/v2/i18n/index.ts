// The v2 interface language: the account preference (shared/user-preferences.ts, `locale`) decides, then the browser's languages,
// then British English. useT() is the hook screens use; t() is the same outside React (an event handler, a toast, a model function that
// builds a sentence when it is called). Both read the language at call time, so a sentence built after a language switch is in the new one.
import { useEffect, useMemo, useSyncExternalStore } from 'react';
import { PREFERENCES_CHANGED, currentPreferences } from '../../shared/user-preferences';
import { resolveInterfaceLocale } from '../../shared/i18n/core';
import { startInterfaceLanguage } from '../../shared/i18n';
import { BASE_LOCALE, getVersion, isReady, subscribe, translate, translatePlural, wantLocale, whenReady } from './registry';
import type { Params } from './registry';
import type { V2Key, V2PluralKey } from './keys';

export type { Params, V2Key, V2PluralKey };
export type Translate = {
  (key: V2Key, params?: Params): string;
  /** A message with a `.one` and an `.other` form, chosen by the language's own rules; {count} is filled in. */
  plural: (key: V2PluralKey, count: number, params?: Params) => string;
  /** The interface locale in force (en-GB, de-DE, ...), for Intl formatting. */
  locale: string;
  /** False while this locale's translations are still arriving (a screen can wait instead of flashing English). */
  ready: boolean;
};

const browserLanguages = (): readonly string[] => (typeof navigator === 'undefined' ? [] : navigator.languages?.length ? navigator.languages : [navigator.language]);

/** The locale the interface is shown in right now. */
export function activeLocale(preference: string = currentPreferences().locale): string {
  return resolveInterfaceLocale(preference, browserLanguages());
}

function bind(locale: string, ready: boolean): Translate {
  const fn = ((key: V2Key, params?: Params) => translate(locale, key, params)) as Translate;
  fn.plural = (key, count, params) => translatePlural(locale, key, count, params);
  fn.locale = locale;
  fn.ready = ready;
  return fn;
}

/** Outside React: the current language, read when called. */
export function t(key: V2Key, params?: Params): string { return translate(activeLocale(), key, params); }
export function tPlural(key: V2PluralKey, count: number, params?: Params): string { return translatePlural(activeLocale(), key, count, params); }

// The saved choice and the browser's languages are outside React: one store, re-read on a preference change or a `languagechange`.
let languageTick = 0;
const languageListeners = new Set<() => void>();
function subscribeLanguage(fn: () => void): () => void {
  languageListeners.add(fn);
  if (languageListeners.size === 1 && typeof window !== 'undefined') {
    window.addEventListener(PREFERENCES_CHANGED, notifyLanguage);
    window.addEventListener('languagechange', notifyLanguage);
  }
  return () => {
    languageListeners.delete(fn);
    if (languageListeners.size === 0 && typeof window !== 'undefined') {
      window.removeEventListener(PREFERENCES_CHANGED, notifyLanguage);
      window.removeEventListener('languagechange', notifyLanguage);
    }
  };
}
function notifyLanguage(): void { languageTick += 1; for (const fn of [...languageListeners]) fn(); }
const languageSnapshot = () => languageTick;

/** Inside React: a translator that changes when the language does or when its translations arrive. It never fetches the account's
 *  preferences itself (the sign-in page has no account): the signed-in shell loads them once (SignedInApp). */
export function useT(): Translate {
  useSyncExternalStore(subscribeLanguage, languageSnapshot, languageSnapshot);
  useSyncExternalStore(subscribe, getVersion, getVersion);
  const locale = activeLocale();
  const ready = isReady(locale);
  useEffect(() => { wantLocale(locale); }, [locale]);
  return useMemo(() => bind(locale, ready), [locale, ready, getVersion()]); // eslint-disable-line react-hooks/exhaustive-deps
}

/** Start-up: ask for the current language's translations at once (before the first screen needs them), keep <html lang> in step, and
 *  follow later changes. Called once from main.tsx. */
export function startLanguage(): void {
  if (typeof document === 'undefined') return;
  // The shared helpers v2 still calls (failure sentences, tool box names, the continue prompt) read the shared catalogues: start those on the same language too.
  startInterfaceLanguage();
  const apply = () => { const locale = activeLocale(); document.documentElement.lang = locale; wantLocale(locale); };
  apply();
  window.addEventListener(PREFERENCES_CHANGED, apply);
  window.addEventListener('languagechange', apply);
}

/** Resolves when the current language's translations are in memory (or have failed), within a timeout. */
export function languageReady(timeoutMs?: number): Promise<boolean> { return whenReady(activeLocale(), timeoutMs); }

export { BASE_LOCALE };
