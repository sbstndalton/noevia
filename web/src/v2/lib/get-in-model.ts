// "Get in" rules for the v2 sign-in screen: pure, no React and no network, so they are unit-tested.
// Classic does the same in AuthGate.tsx (invite and recovery links, passkey sign-in); this keeps its rules.
import { isIpAddressHost } from '../../shared/browser-support';
import { plainError } from './errors';
import '../i18n/auth';
import { t } from '../i18n';

/** What the page address asks the sign-in screen to do. */
export type EntryLink = { kind: 'invite' | 'recovery'; token: string } | null;

/** `?recovery=<token>` and `?invite=<token>`. Classic checks recovery first, so a link carrying both resets the password. */
export function readEntryLink(search: string): EntryLink {
  let params: URLSearchParams;
  try { params = new URLSearchParams(search); } catch { return null; }
  const recovery = params.get('recovery')?.trim();
  if (recovery) return { kind: 'recovery', token: recovery };
  const invite = params.get('invite')?.trim();
  if (invite) return { kind: 'invite', token: invite };
  return null;
}

/** The address without the invite and recovery tokens (the token is kept only in memory). Other parts of the address stay. */
export function addressWithoutEntryParams(loc: { pathname: string; search: string; hash: string }): string {
  const params = new URLSearchParams(loc.search);
  params.delete('invite');
  params.delete('recovery');
  const rest = params.toString();
  return `${loc.pathname}${rest ? `?${rest}` : ''}${loc.hash}`;
}

/** True when the address carries a token that has to be taken off it. */
export function hasEntryParams(search: string): boolean {
  const params = new URLSearchParams(search);
  return params.has('invite') || params.has('recovery');
}

export type PasskeySupport = 'ok' | 'no-browser' | 'ip-address';

/** Whether this browser and address can run a passkey prompt. A bare IP address cannot (WebAuthn needs a host name). */
export function passkeySupport(env: { hostname: string; hasCredentialApi: boolean }): PasskeySupport {
  if (!env.hasCredentialApi) return 'no-browser';
  if (isIpAddressHost(env.hostname)) return 'ip-address';
  return 'ok';
}

export function currentPasskeySupport(): PasskeySupport {
  if (typeof window === 'undefined') return 'no-browser';
  return passkeySupport({ hostname: window.location.hostname, hasCredentialApi: typeof window.PublicKeyCredential === 'function' });
}

/** Said when passkeys cannot work on a bare IP address. A function, not a constant: it is read when shown, in the language in force then. */
export const passkeyIpNote = (): string => t('auth.passkeyIpNote');

// Same limits as the classic sign-up and reset form (minLength 12, maxLength 128).
export const MIN_PASSWORD_LENGTH = 12;
export const MAX_PASSWORD_LENGTH = 128;

/** Plain-words problem with a new password, or null when it is acceptable. */
export function newPasswordProblem(password: string): string | null {
  if (password.length < MIN_PASSWORD_LENGTH) return t('auth.password.tooShort', { min: MIN_PASSWORD_LENGTH });
  if (password.length > MAX_PASSWORD_LENGTH) return t('auth.password.tooLong', { max: MAX_PASSWORD_LENGTH });
  return null;
}

export type PasskeyStep = 'options' | 'prompt' | 'verify' | 'register';
export type PasskeyPurpose = 'sign-in' | 'add';

const CANCELLED_NAMES = new Set(['NotAllowedError', 'AbortError']);

/**
 * Plain-words explanation for a failed passkey step. `step` says where it failed: asking the server for a challenge,
 * the browser or device prompt, or the server checking the result. Raw browser and server text is never shown.
 */
export function passkeyErrorMessage(e: unknown, step: PasskeyStep, purpose: PasskeyPurpose): string {
  const name = e instanceof Error ? e.name : '';
  if (step === 'prompt') {
    if (CANCELLED_NAMES.has(name)) {
      return purpose === 'sign-in' ? t('auth.passkey.closedSignIn') : t('auth.passkey.closedAdd');
    }
    if (name === 'InvalidStateError') return t('auth.passkey.alreadySaved');
    if (name === 'NotSupportedError' || name === 'SecurityError') return t('auth.passkey.unsupported');
    return purpose === 'sign-in' ? t('auth.passkey.cantUse') : t('auth.passkey.cantCreate');
  }
  if (step === 'options') {
    return purpose === 'sign-in'
      ? plainError(e, t('auth.passkey.noneForUser'))
      : plainError(e, t('auth.passkey.startFailed'));
  }
  return purpose === 'sign-in'
    ? plainError(e, t('auth.passkey.checkFailed'))
    : plainError(e, t('auth.passkey.saveFailed'));
}

/** Name offered for a new passkey: the next free number, as classic does ("Passkey 2"). */
export function defaultPasskeyName(existing: number): string {
  return `Passkey ${Math.max(0, Math.floor(existing)) + 1}`;
}

export const PASSKEY_NAME_MAX = 60;

/** The name to save: trimmed, never empty, never longer than the box allows. */
export function cleanPasskeyName(raw: string, existing: number): string {
  const name = raw.trim().slice(0, PASSKEY_NAME_MAX).trim();
  return name || defaultPasskeyName(existing);
}

/** Why an invitation or recovery link failed, in words for a person. */
export function entryLinkErrorMessage(e: unknown, kind: 'invite' | 'recovery'): string {
  return plainError(e, kind === 'invite' ? t('auth.link.inviteFailed') : t('auth.link.resetFailed'));
}
