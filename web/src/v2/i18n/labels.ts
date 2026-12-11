// Names that code keeps as stable English ids (a surface, a Settings page) shown in the interface language. The ids stay English: they are
// addresses, storage keys and test hooks. Only what a person reads goes through here.
import type { Translate, V2Key } from './index';

const camel = (id: string) => id.charAt(0).toLowerCase() + id.slice(1).replace(/ (\w)/g, (_, c: string) => c.toUpperCase());

/** "Appearance", "Your data": a Settings page id as its name in the interface language. */
export function settingsPageLabel(t: Translate, id: string): string {
  return t(`settingsPage.${camel(id)}` as V2Key);
}

/** "chat", "engine": a surface id as its name in the interface language. */
export function surfaceLabel(t: Translate, surface: string): string {
  return t(`shell.nav.${surface}` as V2Key);
}
