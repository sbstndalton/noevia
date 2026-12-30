// Phone notice ("Novie wrote") client controller, API calls, and pure state logic.
// Endpoints and push keys go only to the server (never logged, never stored in browser storage).
import { accountChangedElsewhere } from './account-session';
import { apiFetch } from './api';
import {
  SW_PATH,
  endPhoneNotice,
  findOurRegistration,
  markNoticeFor,
  noticeAccount,
  noticeMarkOwner,
  noticeMustEnd,
  onNoticeAccount,
} from './phone-notice-browser';

export { NOTICE_MARK_KEY, isOurWorkerMessage } from './phone-notice-browser';

export const NOTICE_KIND_NOVIE_WROTE = 'novie-wrote';
/** One switch for all of these, as far as the server offers them. The words are the worker's (public/sw.js). */
const NOTICE_KINDS = [NOTICE_KIND_NOVIE_WROTE, 'new-device', 'password-changed', 'wrong-tries'];
const offeredHere = (data: NoticesPayload): string[] => NOTICE_KINDS.filter((k) => data.kinds.includes(k));
/** This browser, when it gets everything that is offered. One that was switched on for less isn't "on": he would wait for an alarm that can't come. */
const thisWithAll = (data: NoticesPayload): NoticeDevice | null => data.devices.find((d) => d.this && offeredHere(data).every((k) => d.kinds.includes(k))) ?? null;
export const HERE_INTERVAL_MS = 30_000;

export const NOTICE_LOCALES = ['en-GB', 'en-US', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE'] as const;
export type NoticeLocale = (typeof NOTICE_LOCALES)[number];
const LOCALE_SET = new Set<string>(NOTICE_LOCALES);

export function normalizeNoticeLocale(locale: string | undefined | null): NoticeLocale {
  if (!locale) return 'en-GB';
  if (LOCALE_SET.has(locale)) return locale as NoticeLocale;
  const prefix = locale.slice(0, 2).toLowerCase();
  const match = NOTICE_LOCALES.find((l) => l.toLowerCase().startsWith(prefix));
  return match ?? 'en-GB';
}

/** `next`: a pressed notice opens the new page, not today's. */
export function swUrl(locale: string | undefined | null, next = false): string {
  return `${SW_PATH}?lang=${encodeURIComponent(normalizeNoticeLocale(locale))}${next ? '&page=next' : ''}`;
}

export interface NoticeDevice {
  id: string;
  name: string;
  added: string;
  this: boolean;
  kinds: string[];
  state: 'ok' | 'failing';
  since?: string;
}

export interface NoticesPayload {
  key: string;
  kinds: string[];
  devices: NoticeDevice[];
}

export type PushEnv = 'ready' | 'ios-tab' | 'unsupported' | 'denied';

export interface PushEnvInput {
  userAgent: string;
  platform: string;
  maxTouchPoints: number;
  standalone: boolean;
  hasServiceWorker: boolean;
  hasPushManager: boolean;
  hasNotification: boolean;
  permission: string;
}

/** Browsers allowed by the server's push-host allowlist (Apple and Google). Others return not_a_push_service. */
const BLOCKED_BROWSERS = /\b(?:Noevia|Edg|EdgA|EdgiOS|Edge|OPR|OPT|OPiOS|OPX|SamsungBrowser|Vivaldi|DuckDuckGo|Ddg|Firefox|FxiOS|Epiphany)\//i;
const ALLOWED_BROWSERS = /\b(?:Chrome|CriOS|Chromium)\/|\bVersion\/[\d.]+.*\bSafari\//;

function isIosDevice(userAgent: string, platform: string, maxTouchPoints: number): boolean {
  if (/\b(?:iPhone|iPad|iPod)\b/i.test(userAgent)) return true;
  if (platform === 'MacIntel' && maxTouchPoints > 1) return true;
  if (/\bMacintosh\b/i.test(userAgent) && maxTouchPoints > 1) return true;
  return false;
}

export function readPushEnvInput(): PushEnvInput {
  if (typeof window === 'undefined' || typeof navigator === 'undefined') {
    return { userAgent: '', platform: '', maxTouchPoints: 0, standalone: false, hasServiceWorker: false, hasPushManager: false, hasNotification: false, permission: 'default' };
  }
  const nav = navigator as Navigator & { standalone?: boolean };
  let standalone = nav.standalone === true;
  if (!standalone && typeof window.matchMedia === 'function') {
    try { standalone = window.matchMedia('(display-mode: standalone)').matches; } catch { /* ignore */ }
  }
  const hasNotification = 'Notification' in window && Boolean(window.Notification);
  return {
    userAgent: navigator.userAgent || '',
    platform: navigator.platform || '',
    maxTouchPoints: navigator.maxTouchPoints || 0,
    standalone,
    hasServiceWorker: 'serviceWorker' in navigator && Boolean(navigator.serviceWorker),
    hasPushManager: 'PushManager' in window && Boolean(window.PushManager),
    hasNotification,
    permission: hasNotification ? Notification.permission : 'default',
  };
}

export function detectPushEnv(input: PushEnvInput = readPushEnvInput()): PushEnv {
  const ios = isIosDevice(input.userAgent, input.platform, input.maxTouchPoints);
  if (ios && !input.standalone) return 'ios-tab';
  // Chrome on iOS (CriOS) does not support Web Push inside Chrome; Home Screen web apps run as WebKit without CriOS.
  if (ios && input.standalone && /\bCriOS\//i.test(input.userAgent)) return 'unsupported';
  if (!input.hasServiceWorker || !input.hasPushManager || !input.hasNotification) return 'unsupported';
  if (BLOCKED_BROWSERS.test(input.userAgent)) return 'unsupported';
  const iosStandaloneWebApp = ios && input.standalone && /\bAppleWebKit\b/i.test(input.userAgent);
  if (!iosStandaloneWebApp && !ALLOWED_BROWSERS.test(input.userAgent)) return 'unsupported';
  if (input.permission === 'denied') return 'denied';
  return 'ready';
}

/** Short plain device label sent to the server (no personal data). */
export function defaultDeviceLabel(
  userAgent: string = typeof navigator === 'undefined' ? '' : navigator.userAgent || '',
  platform: string = typeof navigator === 'undefined' ? '' : navigator.platform || '',
  maxTouchPoints: number = typeof navigator === 'undefined' ? 0 : navigator.maxTouchPoints || 0,
): string {
  if (/\biPhone\b/i.test(userAgent)) return 'iPhone';
  if (/\biPad\b/i.test(userAgent) || ((platform === 'MacIntel' || /\bMacintosh\b/i.test(userAgent)) && maxTouchPoints > 1)) return 'iPad';
  if (/\bAndroid\b/i.test(userAgent)) return 'Android';
  if (/\bMacintosh\b/i.test(userAgent)) return 'Mac';
  if (/\bWindows\b/i.test(userAgent)) return 'Windows';
  if (/\bCrOS\b/i.test(userAgent)) return 'ChromeOS';
  if (/\bLinux\b/i.test(userAgent)) return 'Linux';
  return 'Browser';
}

export function base64UrlToBytes(input: string): Uint8Array {
  const padded = input.replace(/-/g, '+').replace(/_/g, '/') + '='.repeat((4 - (input.length % 4)) % 4);
  const raw = atob(padded);
  const out = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i += 1) out[i] = raw.charCodeAt(i);
  return out;
}

export function bytesToBase64Url(input: ArrayBuffer | Uint8Array | null | undefined): string {
  if (!input) return '';
  const bytes = input instanceof Uint8Array ? input : new Uint8Array(input);
  let bin = '';
  for (let i = 0; i < bytes.length; i += 1) bin += String.fromCharCode(bytes[i]);
  return btoa(bin).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}

export function keysEqual(a: Uint8Array | null | undefined, b: Uint8Array | null | undefined): boolean {
  if (!a || !b || a.length === 0 || a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i += 1) diff |= a[i] ^ b[i];
  return diff === 0;
}

function asDevice(value: unknown): NoticeDevice | null {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return null;
  const v = value as Record<string, unknown>;
  if (typeof v.id !== 'string' || !v.id || typeof v.name !== 'string' || typeof v.added !== 'string') return null;
  if (typeof v.this !== 'boolean' || !Array.isArray(v.kinds) || !v.kinds.every((k) => typeof k === 'string')) return null;
  if (v.state !== 'ok' && v.state !== 'failing') return null;
  const out: NoticeDevice = { id: v.id, name: v.name, added: v.added, this: v.this, kinds: v.kinds as string[], state: v.state };
  if (typeof v.since === 'string' && v.since) out.since = v.since;
  return out;
}

export function parseNoticesPayload(value: unknown): NoticesPayload | null {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return null;
  const v = value as Record<string, unknown>;
  if (typeof v.key !== 'string' || !/^[A-Za-z0-9_-]{20,}$/.test(v.key)) return null;
  if (!Array.isArray(v.kinds) || !v.kinds.every((k) => typeof k === 'string')) return null;
  if (!Array.isArray(v.devices)) return null;
  const devices: NoticeDevice[] = [];
  for (const item of v.devices) {
    const d = asDevice(item);
    if (!d) return null;
    devices.push(d);
  }
  return { key: v.key, kinds: v.kinds as string[], devices };
}

export type NoticeViewState =
  | { kind: 'loading' }
  | { kind: 'hidden' }
  | { kind: 'error' }
  | { kind: 'pending-clear' }
  | { kind: 'ios-tab' }
  | { kind: 'unsupported'; serverRefused?: boolean }
  | { kind: 'denied' }
  | { kind: 'switching'; target: boolean }
  | { kind: 'failing'; device: NoticeDevice; since: string | null }
  | { kind: 'on'; device: NoticeDevice }
  | { kind: 'off' };

export function subscriptionMatchesKey(subscription: PushSubscription | null, serverKey: string): boolean {
  if (!subscription || !serverKey) return false;
  let serverBytes: Uint8Array;
  try { serverBytes = base64UrlToBytes(serverKey); } catch { return false; }
  const appKey = subscription.options?.applicationServerKey;
  if (!appKey) return false;
  return keysEqual(new Uint8Array(appKey), serverBytes);
}

/** The state on screen, only from the last full look at server and browser. */
export function derivePhoneNoticeState(args: {
  load: 'loading' | 'off' | 'error' | 'ok';
  data: NoticesPayload | null;
  env: PushEnv;
  serverRefusedPush?: boolean;
  switchingTo?: boolean | null;
  /** Something is still here that has to go, and the browser did not let it. */
  stuck?: boolean;
  /** Allowed, this account's mark, a worker and a subscription with the server's key. */
  alive: boolean;
}): NoticeViewState {
  if (args.load === 'loading') return { kind: 'loading' };
  if (args.load === 'off') return { kind: 'hidden' };
  if (args.load === 'error' || !args.data) return { kind: 'error' };
  if (!args.data.kinds.includes(NOTICE_KIND_NOVIE_WROTE)) return { kind: 'hidden' };
  if (args.stuck) return { kind: 'pending-clear' };
  if (args.env === 'ios-tab') return { kind: 'ios-tab' };
  if (args.serverRefusedPush) return { kind: 'unsupported', serverRefused: true };
  if (args.env === 'unsupported') return { kind: 'unsupported' };
  if (args.env === 'denied') return { kind: 'denied' };
  if (typeof args.switchingTo === 'boolean') return { kind: 'switching', target: args.switchingTo };
  const mine = thisWithAll(args.data);
  if (mine && args.alive) {
    if (mine.state === 'failing') return { kind: 'failing', device: mine, since: mine.since ?? null };
    return { kind: 'on', device: mine };
  }
  return { kind: 'off' };
}

export type FetchNoticesResult =
  | { status: 'off' }
  | { status: 'ok'; data: NoticesPayload }
  | { status: 'error' };

let cachedAvailable: boolean | null = null;
export function noticesAvailableCached(): boolean | null { return cachedAvailable; }

export async function fetchNotices(): Promise<FetchNoticesResult> {
  // An answer that comes after the account has changed says nothing about the new one.
  const asked = noticeAccount();
  const keep = (available: boolean) => { if (asked === noticeAccount()) cachedAvailable = available; };
  try {
    const res = await apiFetch('/api/notices');
    if (res.status === 404) { keep(false); return { status: 'off' }; }
    if (!res.ok) return { status: 'error' };
    const data = parseNoticesPayload(await res.json());
    if (!data) return { status: 'error' };
    keep(data.kinds.includes(NOTICE_KIND_NOVIE_WROTE));
    return { status: 'ok', data };
  } catch {
    return { status: 'error' };
  }
}

export type RegisterNoticeResult =
  | { ok: true; id: string }
  | { ok: false; code: 'not_a_push_service' | 'too_many' | 'off' | 'error' };

async function readErrorCode(res: Response): Promise<string> {
  try {
    const body = await res.json();
    if (body && typeof body === 'object') {
      if (typeof body.code === 'string') return body.code;
      if (typeof body.error === 'string') return body.error;
    }
  } catch { /* ignore */ }
  return '';
}

export async function registerNoticeDevice(body: {
  endpoint: string;
  p256dh: string;
  auth: string;
  name: string;
  kinds: string[];
}): Promise<RegisterNoticeResult> {
  try {
    const res = await apiFetch('/api/notices/devices', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    });
    if (res.status === 404) { cachedAvailable = false; return { ok: false, code: 'off' }; }
    if (res.status === 400) {
      const code = await readErrorCode(res);
      return { ok: false, code: code === 'not_a_push_service' ? 'not_a_push_service' : 'error' };
    }
    if (res.status === 409) {
      const code = await readErrorCode(res);
      return { ok: false, code: code === 'too_many' ? 'too_many' : 'error' };
    }
    if (!res.ok) return { ok: false, code: 'error' };
    const json = await res.json().catch(() => null);
    if (!json || typeof json.id !== 'string' || !json.id) return { ok: false, code: 'error' };
    return { ok: true, id: json.id };
  } catch {
    return { ok: false, code: 'error' };
  }
}

export async function deleteNoticeDevice(id: string): Promise<{ ok: true } | { ok: false; status: number }> {
  try {
    const res = await apiFetch(`/api/notices/devices/${encodeURIComponent(id)}`, { method: 'DELETE' });
    if (res.status === 204 || res.ok) return { ok: true };
    return { ok: false, status: res.status };
  } catch {
    return { ok: false, status: 0 };
  }
}

export async function sendTestNotice(id: string): Promise<{ ok: true } | { ok: false; code: 'rate_limited' | 'not_found' | 'error' }> {
  try {
    const res = await apiFetch(`/api/notices/devices/${encodeURIComponent(id)}/test`, { method: 'POST' });
    if (res.status === 202 || res.ok) return { ok: true };
    if (res.status === 429) return { ok: false, code: 'rate_limited' };
    if (res.status === 404) return { ok: false, code: 'not_found' };
    return { ok: false, code: 'error' };
  } catch {
    return { ok: false, code: 'error' };
  }
}

export async function pingNoticesHere(kind: string = NOTICE_KIND_NOVIE_WROTE): Promise<'ok' | 'off' | 'error'> {
  try {
    const res = await apiFetch('/api/notices/here', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ kind }),
    });
    if (res.status === 404) { cachedAvailable = false; return 'off'; }
    if (res.status === 204 || res.ok) return 'ok';
    return 'error';
  } catch {
    return 'error';
  }
}

/** Keeps the persisted ?lang= on this account's worker in step with the chosen locale.
 *  Checks waiting/installing before active so en-GB -> de-DE -> en-GB never skips switching back. Without this account's mark nothing is asked. */
export async function syncNoticeLanguage(locale: string | undefined | null): Promise<void> {
  const mine = noticeAccount();
  if (!mine || noticeMarkOwner() !== mine) return;
  try {
    const reg = await findOurRegistration();
    if (!reg || noticeMarkOwner() !== mine) return;
    const u = new URL(reg.waiting?.scriptURL || reg.installing?.scriptURL || reg.active?.scriptURL || '', window.location.origin);
    // The page stays the one he switched it on from, whichever he looks at now.
    const next = swUrl(locale, u.searchParams.get('page') === 'next');
    if (`${u.pathname}${u.search}` === next) return;
    await navigator.serviceWorker.register(next, { scope: '/' });
    // Signed out or switched off meanwhile: the worker must not come back by this.
    if (noticeMarkOwner() === null) await endPhoneNotice();
  } catch { /* the words stay in the language before */ }
}

export function extractSubscriptionPayload(sub: PushSubscription, name: string, kinds: string[]): { endpoint: string; p256dh: string; auth: string; name: string; kinds: string[] } | null {
  const endpoint = sub.endpoint;
  const p256dh = bytesToBase64Url(sub.getKey('p256dh'));
  const auth = bytesToBase64Url(sub.getKey('auth'));
  if (!endpoint || !p256dh || !auth) return null;
  return { endpoint, p256dh, auth, name, kinds };
}

export type NoticeFeedbackKey =
  | 'settings.phoneNotice.testSent'
  | 'settings.phoneNotice.removed'
  | 'settings.phoneNotice.tooMany'
  | 'settings.phoneNotice.turnOnFailed'
  | 'settings.phoneNotice.turnOffFailed'
  | 'settings.phoneNotice.turnOffBrowserFailed'
  | 'settings.phoneNotice.rollbackFailed'
  | 'settings.phoneNotice.pendingClearFailed'
  | 'settings.phoneNotice.removeFailed'
  | 'settings.phoneNotice.testWait'
  | 'settings.phoneNotice.testFailed';

export interface NoticeFeedback {
  tone: 'status' | 'alert';
  key: NoticeFeedbackKey;
}

export interface NoticeSnapshot {
  view: NoticeViewState;
  data: NoticesPayload | null;
  /** True only when the last server look succeeded and included `novie-wrote`. Drives Settings search words. */
  offered: boolean;
  busyDeviceId: string | null;
  testing: boolean;
  feedback: NoticeFeedback | null;
}

export interface NoticeControllerDeps {
  getEnv: () => PushEnvInput;
  getLocale: () => string;
  /** The account this tab is signed in as, '' for nobody. */
  getUserId: () => string;
  getDeviceLabel: () => string;
  fetchNotices: () => Promise<FetchNoticesResult>;
  findRegistration: () => Promise<ServiceWorkerRegistration | null>;
  registerWorker: (url: string) => Promise<ServiceWorkerRegistration>;
  getSubscription: (reg: ServiceWorkerRegistration) => Promise<PushSubscription | null>;
  subscribe: (reg: ServiceWorkerRegistration, keyBytes: ArrayBuffer) => Promise<PushSubscription>;
  requestPermission: () => Promise<string>;
  extractPayload: (sub: PushSubscription, name: string, kinds: string[]) => { endpoint: string; p256dh: string; auth: string; name: string; kinds: string[] } | null;
  registerDevice: (body: { endpoint: string; p256dh: string; auth: string; name: string; kinds: string[] }) => Promise<RegisterNoticeResult>;
  deleteDevice: (id: string) => Promise<{ ok: true } | { ok: false; status: number }>;
  sendTest: (id: string) => Promise<{ ok: true } | { ok: false; code: 'rate_limited' | 'not_found' | 'error' }>;
  /** The mark in this browser (phone-notice-browser.ts): written before anything is made, gone when all of it is. */
  mark: (userId: string) => boolean;
  markOwner: () => string | null;
  mustEnd: () => boolean;
  end: () => Promise<boolean>;
}

type Press = 'turnOn' | 'turnOff' | 'remove' | 'test';

/** What the settings card shows and does. One press at a time; a press makes every look before it worthless; each state on screen comes from the last full look
 *  at server and browser. Which account a subscription here belongs to is told by the mark, and what is here and does not belong goes. */
export function createPhoneNoticeController(deps: NoticeControllerDeps) {
  let seq = 0;
  let op: 'idle' | 'look' | Press = 'idle';
  let load: 'loading' | 'off' | 'error' | 'ok' = 'loading';
  let data: NoticesPayload | null = null;
  let env: PushEnv = 'unsupported';
  let alive = false;
  let stuck = false;
  let serverRefusedPush = false;
  let switchingTo: boolean | null = null;
  let busyDeviceId: string | null = null;
  let feedback: NoticeFeedback | null = null;
  const listeners = new Set<() => void>();
  const say = (tone: NoticeFeedback['tone'], key: NoticeFeedbackKey) => { feedback = { tone, key }; };

  const buildSnapshot = (): NoticeSnapshot => ({
    view: derivePhoneNoticeState({ load, data, env, serverRefusedPush, switchingTo, stuck, alive }),
    data,
    offered: load === 'ok' && data !== null && data.kinds.includes(NOTICE_KIND_NOVIE_WROTE),
    busyDeviceId,
    testing: op === 'test',
    feedback,
  });
  let snapshot = buildSnapshot();
  const emit = () => {
    snapshot = buildSnapshot();
    for (const fn of [...listeners]) { try { fn(); } catch { /* the others still hear it */ } }
  };

  /** True when this account's notices really arrive here: allowed, its mark, a worker, and a subscription with the server's key. */
  const isAlive = async (key: string): Promise<boolean> => {
    if (deps.getEnv().permission !== 'granted' || deps.markOwner() !== deps.getUserId()) return false;
    const reg = await deps.findRegistration();
    const sub = reg ? await deps.getSubscription(reg) : null;
    return subscriptionMatchesKey(sub, key);
  };

  const fullLook = async (mine: number): Promise<void> => {
    // What has to go goes before anything else.
    const owner = deps.markOwner();
    if (deps.mustEnd() || (owner !== null && owner !== deps.getUserId())) await deps.end();
    if (mine !== seq) return;
    const answer = await deps.fetchNotices();
    if (mine !== seq) return;
    const offered = answer.status === 'ok' && answer.data.kinds.includes(NOTICE_KIND_NOVIE_WROTE);
    let on = false;
    if (offered) {
      on = !!thisWithAll(answer.data) && await isAlive(answer.data.key);
      if (mine !== seq) return;
      // Half switched on, or left behind without a mark: "off" is only said once it is off.
      if (!on && (deps.markOwner() !== null || await deps.findRegistration().catch(() => null))) {
        if (mine !== seq) return;
        await deps.end();
      }
    } else if (answer.status !== 'error' && (deps.markOwner() !== null || deps.mustEnd())) {
      // Not offered (any more). An answer that failed or came damaged is not that: nothing is changed then.
      await deps.end();
    }
    if (mine !== seq) return;
    env = detectPushEnv(deps.getEnv());
    alive = on;
    stuck = deps.mustEnd();
    data = offered ? answer.data : null;
    load = offered ? 'ok' : answer.status === 'error' ? 'error' : 'off';
  };

  /** A look that breaks for any reason is one that could not be checked; it never keeps the card waiting. */
  const lookOrError = async (mine: number): Promise<void> => {
    try { await fullLook(mine); } catch { if (mine === seq) { load = 'error'; data = null; alive = false; } }
  };

  /** Looks again at both the server and the browser. A press that runs looks by itself at its end. */
  const look = async (): Promise<void> => {
    if ((op !== 'idle' && op !== 'look') || !deps.getUserId()) return;
    const mine = ++seq;
    op = 'look';
    await lookOrError(mine);
    if (mine === seq) { op = 'idle'; emit(); }
  };

  const press = async (kind: Press, work: () => Promise<void>, failed: NoticeFeedbackKey): Promise<void> => {
    if (op !== 'idle' && op !== 'look') return;
    const mine = ++seq;
    op = kind;
    feedback = null;
    if (kind === 'turnOn' || kind === 'turnOff') switchingTo = kind === 'turnOn';
    emit();
    try { await work(); } catch { if (mine === seq) say('alert', failed); }
    // The account may be another one by now: then nothing of this is shown any more.
    if (mine !== seq) return;
    if (kind !== 'test' || (feedback as NoticeFeedback | null)?.key === 'settings.phoneNotice.testFailed') await lookOrError(mine);
    if (mine !== seq) return;
    if (kind === 'turnOn' && !feedback && load === 'ok' && !alive && env === 'ready' && !serverRefusedPush && deps.getEnv().permission === 'granted') say('alert', failed);
    op = 'idle';
    switchingTo = null;
    busyDeviceId = null;
    emit();
  };

  const turnOn = (): Promise<void> => {
    const key = data?.key;
    const kinds = data ? offeredHere(data) : [];
    const userId = deps.getUserId();
    if (!key || !userId) return Promise.resolve();
    const mine = () => deps.getUserId() === userId && deps.markOwner() === userId;
    const undo = async () => {
      const owner = deps.markOwner();
      // Somebody else has switched on here meanwhile: that is theirs.
      if (owner !== null && owner !== userId) return true;
      return deps.end();
    };
    return press('turnOn', async () => {
      // The browser's question comes only here, inside the tap.
      if (deps.getEnv().permission !== 'granted' && await deps.requestPermission() !== 'granted') return;
      if (deps.getUserId() !== userId) return;
      // Something that is not this account's (or has lost its mark) must be gone first: its address is known to the server under another name.
      if (deps.markOwner() !== userId && !(await deps.end())) { say('alert', 'settings.phoneNotice.turnOnFailed'); return; }
      if (deps.getUserId() !== userId) return;
      if (!deps.mark(userId)) { say('alert', 'settings.phoneNotice.turnOnFailed'); return; }
      let saved: RegisterNoticeResult = { ok: false, code: 'error' };
      try {
        const reg = await deps.registerWorker(swUrl(deps.getLocale(), onNextPage));
        const existing = mine() ? await deps.getSubscription(reg).catch(() => null) : null;
        let sub = subscriptionMatchesKey(existing, key) ? existing : null;
        if (!sub && mine()) {
          if (existing) await existing.unsubscribe();
          const bytes = base64UrlToBytes(key);
          const buffer = new ArrayBuffer(bytes.byteLength);
          new Uint8Array(buffer).set(bytes);
          sub = await deps.subscribe(reg, buffer);
        }
        const payload = sub && mine() ? deps.extractPayload(sub, deps.getDeviceLabel(), kinds) : null;
        if (payload) saved = await deps.registerDevice(payload);
      } catch { saved = { ok: false, code: 'error' }; }
      if (saved.ok && mine()) return;
      const undone = await undo();
      if (saved.ok) { if (deps.getUserId() === userId) await deps.deleteDevice(saved.id); }
      else if (saved.code === 'not_a_push_service' && deps.getUserId() === userId) serverRefusedPush = true;
      if (deps.getUserId() !== userId) return;
      if (!undone) say('alert', 'settings.phoneNotice.rollbackFailed');
      else if (!serverRefusedPush) say('alert', !saved.ok && saved.code === 'too_many' ? 'settings.phoneNotice.tooMany' : 'settings.phoneNotice.turnOnFailed');
    }, 'settings.phoneNotice.turnOnFailed');
  };

  /** Browser and server side by side: the browser ends without any server, and the mark says so before either has answered. */
  const stopHere = async (id: string | undefined, done?: NoticeFeedbackKey): Promise<void> => {
    const [ended, gone] = await Promise.all([deps.end(), id ? deps.deleteDevice(id).then((r) => r.ok || r.status === 404) : true]);
    if (!ended) say('alert', gone ? 'settings.phoneNotice.turnOffBrowserFailed' : 'settings.phoneNotice.turnOffFailed');
    else if (!gone) say('alert', 'settings.phoneNotice.removeFailed');
    else if (done) say('status', done);
  };

  const turnOff = (): Promise<void> => {
    const id = data?.devices.find((d) => d.this)?.id;
    return press('turnOff', () => stopHere(id), 'settings.phoneNotice.turnOffFailed');
  };

  const remove = (device: NoticeDevice): Promise<void> => {
    if (op === 'idle' || op === 'look') busyDeviceId = device.id;
    return press('remove', async () => {
      if (device.this) return stopHere(device.id, 'settings.phoneNotice.removed');
      const res = await deps.deleteDevice(device.id);
      if (res.ok || res.status === 404) say('status', 'settings.phoneNotice.removed');
      else say('alert', 'settings.phoneNotice.removeFailed');
    }, 'settings.phoneNotice.removeFailed');
  };

  const sendTest = (device: NoticeDevice): Promise<void> => press('test', async () => {
    const res = await deps.sendTest(device.id);
    if (res.ok) say('status', 'settings.phoneNotice.testSent');
    else say('alert', res.code === 'rate_limited' ? 'settings.phoneNotice.testWait' : 'settings.phoneNotice.testFailed');
  }, 'settings.phoneNotice.testFailed');

  /** Another account, or nobody: nothing of the one before stays on screen or decides anything. */
  const reset = (): void => {
    seq += 1;
    op = 'idle';
    load = 'loading';
    data = null;
    alive = false;
    stuck = false;
    serverRefusedPush = false;
    switchingTo = null;
    busyDeviceId = null;
    feedback = null;
    emit();
  };

  return {
    getSnapshot: () => snapshot,
    subscribe: (fn: () => void) => { listeners.add(fn); return () => { listeners.delete(fn); }; },
    look, turnOn, turnOff, remove, sendTest, reset,
  };
}

/** Whether this is the new page. */
let onNextPage = false;
export function setPhoneNoticePage(next: boolean): void { onNextPage = next; }

let currentLocale = 'en-GB';
export function setPhoneNoticeLocale(locale: string): void { if (locale) currentLocale = locale; }

/** A step of the browser's that never answers counts as failed. */
export const NOTICE_STEP_MS = 20_000;
function inTime<T>(step: Promise<T>): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  return Promise.race([step, new Promise<never>((_, reject) => { timer = setTimeout(() => reject(new Error('no answer')), NOTICE_STEP_MS); })]).finally(() => clearTimeout(timer));
}

export const phoneNoticeController = createPhoneNoticeController({
  getEnv: readPushEnvInput,
  getLocale: () => currentLocale,
  // A tab whose account another tab has replaced decides nothing any more: what is here may be the other one's.
  getUserId: () => (accountChangedElsewhere() ? '' : noticeAccount()),
  getDeviceLabel: () => defaultDeviceLabel(),
  fetchNotices,
  findRegistration: () => inTime(findOurRegistration()),
  registerWorker: (url) => inTime(navigator.serviceWorker.register(url, { scope: '/' }).then((reg) => navigator.serviceWorker.ready ?? reg)),
  getSubscription: async (reg) => (reg.pushManager ? inTime(reg.pushManager.getSubscription()) : null),
  subscribe: (reg, keyBuffer) => inTime(reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: keyBuffer })),
  requestPermission: async () => Notification.requestPermission(),
  extractPayload: extractSubscriptionPayload,
  registerDevice: registerNoticeDevice,
  deleteDevice: deleteNoticeDevice,
  sendTest: sendTestNotice,
  mark: markNoticeFor,
  markOwner: noticeMarkOwner,
  mustEnd: noticeMustEnd,
  end: endPhoneNotice,
});

onNoticeAccount((what) => {
  if (what === 'account') { cachedAvailable = null; phoneNoticeController.reset(); return; }
  // Ended from outside while the card may be on screen (a sign-out that did not go through): it looks again.
  if (phoneNoticeController.getSnapshot().view.kind !== 'loading') void phoneNoticeController.look();
});

/** Creates the presence ping controller used on Novie's page (POST /api/notices/here every 30 s while visible, unlocked, unoccluded, and feature is on). */
export function createHerePinger(deps: {
  isActive: () => boolean;
  ensureAvailable: () => Promise<boolean>;
  ping: () => Promise<'ok' | 'off' | 'error'>;
  setIntervalFn?: (fn: () => void, ms: number) => ReturnType<typeof setInterval>;
  clearIntervalFn?: (id: ReturnType<typeof setInterval>) => void;
  intervalMs?: number;
}) {
  const setInt = deps.setIntervalFn ?? ((fn, ms) => setInterval(fn, ms));
  const clearInt = deps.clearIntervalFn ?? ((id) => clearInterval(id));
  const intervalMs = deps.intervalMs ?? HERE_INTERVAL_MS;
  let timer: ReturnType<typeof setInterval> | null = null;
  let disposed = false;
  let generation = 0;

  const stop = () => {
    generation += 1;
    if (timer !== null) {
      clearInt(timer);
      timer = null;
    }
  };

  const sync = async () => {
    if (disposed || !deps.isActive()) { stop(); return; }
    if (timer !== null) return;
    const gen = ++generation;
    const ok = await deps.ensureAvailable();
    if (disposed || gen !== generation || !ok || !deps.isActive()) return;
    const first = await deps.ping();
    if (disposed || gen !== generation || first === 'off' || !deps.isActive()) return;
    timer = setInt(() => {
      if (disposed || !deps.isActive()) { stop(); return; }
      void deps.ping().then((r) => { if (r === 'off') stop(); });
    }, intervalMs);
  };

  return {
    sync,
    stop,
    dispose() { disposed = true; stop(); },
  };
}
