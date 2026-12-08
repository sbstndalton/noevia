// The composer's "Enter to send" hint with the key names printed on this language's keyboards (Strg, Maj, Intro...); Apple keyboards use symbols.
import type { Translate } from './index';

export function sendHint(t: Translate, sendKey: 'enter' | 'mod-enter', apple: boolean): string {
  const enter = t('chat.key.enter');
  const mod = apple ? '⌘' : `${t('chat.key.ctrl')}+`;
  const newline = apple ? `⇧${enter}` : `${t('chat.key.shift')}+${enter}`;
  return sendKey === 'enter' ? t('chat.composer.hintEnter', { newline }) : t('chat.composer.hintMod', { mod });
}

export function steerHint(t: Translate, apple: boolean): string {
  const enter = t('chat.key.enter');
  const key = apple ? `⌥ ${enter}` : `Alt+${enter}`;
  return t('chat.steer.hint', { key });
}
