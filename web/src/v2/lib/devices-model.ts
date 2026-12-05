// Rules for the v2 Devices page (app passwords, Connect a device, signed-in apps): pure, no React and no network, so they are unit-tested.
import { plainError } from './errors';
import type { Scope, Sharing } from '../data/devices-api';
import '../i18n/account';
import { t } from '../i18n';

export const NAME_MAX = 80;

/** The two reaches a password can have, in words a person can choose between. */
export const scopeChoices = (): readonly (readonly [Scope, string])[] => [['lan', t('account.devices.scopeLanChoice')], ['public', t('account.devices.scopePublicChoice')]];

export function scopeWords(scope: Scope): string {
  return scope === 'lan' ? t('account.devices.scopeLan') : t('account.devices.scopePublic');
}

export type ConnectState = 'loading' | 'not-offered' | 'not-eligible' | 'ready';

/** What "Connect a device" can do right now. It needs an address the server shares files at, and a Diary kept on this server. */
export function connectState(s: Sharing | null): ConnectState {
  if (!s) return 'loading';
  if (!s.available) return 'not-offered';
  if (!s.eligible || !s.endpointScope) return 'not-eligible';
  return 'ready';
}

/** Connecting turns sharing on first when it is off (or at another reach than the server's own). */
export const willTurnOnSharing = (s: Sharing): boolean => !!s.endpointScope && s.scope !== s.endpointScope;
/** Plain-HTTP sharing needs the person to say they understand the password is not encrypted on the way. */
export const needsCleartextOk = (s: Sharing): boolean => willTurnOnSharing(s) && s.cleartext;

export const connectFailed = () => t('account.devices.connectFailed');
export const createFailed = () => t('account.devices.createFailed');
export const revokeFailed = () => t('account.devices.revokeFailed');
export const listFailed = () => t('account.devices.listFailed');
export const sharingFailed = () => t('account.devices.sharingFailed');
export const appsFailed = () => t('account.devices.appsFailed');
export const appRevokeFailed = () => t('account.devices.appRevokeFailed');

/** A server refusal in words: only a short sentence meant for a person gets through (see plainError); never a route or a status. */
export const sentence = (e: unknown, fallback: string): string => plainError(e, fallback);

/** One-line description of an app password, e.g. "Works on your own network · made 3 Nov · never used". */
export function passwordFacts(p: { scope: Scope; createdAt: number; lastUsedAt: number | null }, fmt: (ms: number) => string): string {
  return t('account.devices.facts', { scope: scopeWords(p.scope), made: fmt(p.createdAt), used: p.lastUsedAt ? t('account.devices.lastUsed', { when: fmt(p.lastUsedAt) }) : t('account.devices.neverUsed') });
}

/** What to do on the device itself, in classic's own wording. */
export const deviceHints = (): readonly string[] => [t('account.devices.hintMac'), t('account.devices.hintWindows'), t('account.devices.hintIphone')];
