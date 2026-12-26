// Phone notice ("Novie wrote") client controller, API calls, and pure state logic.
// Endpoints and push keys go only to the server (never logged, never stored in browser storage).
import { apiFetch } from './api';
import {
  SW_PATH,
  clearNoticeOwner,
  clearPhoneNoticeBrowser,
  findOurRegistration,
  hasPendingNoticeClear,
  onNoticeBrowserCleared,
  readNoticeOwner,
  writeNoticeOwner,
  type ClearBrowserResult,
} from './phone-notice-browser';

export {
  NOTICE_CLEANUP_TIMEOUT_MS,
  NOTICE_OWNER_KEY,
  NOTICE_PENDING_CLEAR_KEY,
  SW_PATH,
  clearPhoneNoticeBrowser,
  clearPhoneNoticeBrowserWithin,
  findOurRegistration,
  hasPendingNoticeClear,
  isOurScriptUrl,
  isOurWorkerMessage,
  readNoticeOwner,
} from './phone-notice-browser';

export const NOTICE_KIND_NOVIE_WROTE = 'novie-wrote';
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

export function swUrl(locale: string | undefined | null): string {
  return `${SW_PATH}?lang=${encodeURIComponent(normalizeNoticeLocale(locale))}`;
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

/** True state derived strictly from the last full look (permission, worker, subscription key, server device+kind, and owner). */
export function derivePhoneNoticeState(args: {
  load: 'loading' | 'off' | 'error' | 'ok';
  data: NoticesPayload | null;
  env: PushEnv;
  permission?: string;
  hasWorker?: boolean;
  serverRefusedPush?: boolean;
  switchingTo?: boolean | null;
  pendingClearFailed?: boolean;
  browserSubscribedKeyMatches: boolean;
  ownerMatches?: boolean;
}): NoticeViewState {
  if (args.pendingClearFailed) return { kind: 'pending-clear' };
  if (args.load === 'loading') return { kind: 'loading' };
  if (args.load === 'off') return { kind: 'hidden' };
  if (args.load === 'error' || !args.data) return { kind: 'error' };
  if (!args.data.kinds.includes(NOTICE_KIND_NOVIE_WROTE)) return { kind: 'hidden' };
  if (args.env === 'ios-tab') return { kind: 'ios-tab' };
  if (args.serverRefusedPush) return { kind: 'unsupported', serverRefused: true };
  if (args.env === 'unsupported') return { kind: 'unsupported' };
  if (args.env === 'denied') return { kind: 'denied' };
  if (typeof args.switchingTo === 'boolean') return { kind: 'switching', target: args.switchingTo };
  const permOk = args.permission === undefined ? true : args.permission === 'granted';
  const workerOk = args.hasWorker === undefined ? true : args.hasWorker;
  const ownerOk = args.ownerMatches === undefined ? true : args.ownerMatches;
  const mine = args.data.devices.find((d) => d.this && d.kinds.includes(NOTICE_KIND_NOVIE_WROTE)) ?? null;
  if (mine && permOk && workerOk && ownerOk && args.browserSubscribedKeyMatches) {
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
export function resetNoticesAvailability(): void { cachedAvailable = null; }
export function noticesAvailableCached(): boolean | null { return cachedAvailable; }

export async function fetchNotices(): Promise<FetchNoticesResult> {
  try {
    const res = await apiFetch('/api/notices');
    if (res.status === 404) { cachedAvailable = false; return { status: 'off' }; }
    if (!res.ok) return { status: 'error' };
    const data = parseNoticesPayload(await res.json());
    if (!data) return { status: 'error' };
    cachedAvailable = data.kinds.includes(NOTICE_KIND_NOVIE_WROTE);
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

export async function currentBrowserSubscription(): Promise<PushSubscription | null> {
  const reg = await findOurRegistration();
  if (!reg || !reg.pushManager) return null;
  try { return await reg.pushManager.getSubscription(); } catch { return null; }
}

/** Keeps the persisted ?lang= on an already-registered service worker in step with the chosen locale.
 *  Checks waiting/installing before active so en-GB -> de-DE -> en-GB never skips switching back.
 *  Never registers when the feature is off or no worker is already registered. */
export async function syncNoticeLanguage(locale: string | undefined | null): Promise<void> {
  if (cachedAvailable === false || hasPendingNoticeClear()) return;
  const reg = await findOurRegistration();
  if (!reg) return;
  const next = swUrl(locale);
  const current = reg.waiting?.scriptURL || reg.installing?.scriptURL || reg.active?.scriptURL || '';
  try {
    const origin = typeof window !== 'undefined' ? window.location.origin : 'https://localhost';
    const u = new URL(current, origin);
    if (`${u.pathname}${u.search}` === next) return;
    await navigator.serviceWorker.register(next, { scope: '/' });
  } catch { /* ignore */ }
}

export function extractSubscriptionPayload(sub: PushSubscription, name: string): { endpoint: string; p256dh: string; auth: string; name: string; kinds: string[] } | null {
  const endpoint = sub.endpoint;
  const p256dh = bytesToBase64Url(sub.getKey('p256dh'));
  const auth = bytesToBase64Url(sub.getKey('auth'));
  if (!endpoint || !p256dh || !auth) return null;
  return { endpoint, p256dh, auth, name, kinds: [NOTICE_KIND_NOVIE_WROTE] };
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
  busy: boolean;
  busyDeviceId: string | null;
  testing: boolean;
  feedback: NoticeFeedback | null;
}

export interface NoticeControllerDeps {
  getEnv: () => PushEnvInput;
  getLocale: () => string;
  getUserId: () => string;
  getDeviceLabel: () => string;
  fetchNotices: () => Promise<FetchNoticesResult>;
  findRegistration: () => Promise<ServiceWorkerRegistration | null>;
  registerWorker: (url: string) => Promise<ServiceWorkerRegistration>;
  getSubscription: (reg: ServiceWorkerRegistration) => Promise<PushSubscription | null>;
  subscribe: (reg: ServiceWorkerRegistration, keyBytes: ArrayBuffer) => Promise<PushSubscription>;
  requestPermission: () => Promise<string>;
  extractPayload: (sub: PushSubscription, name: string) => { endpoint: string; p256dh: string; auth: string; name: string; kinds: string[] } | null;
  registerDevice: (body: { endpoint: string; p256dh: string; auth: string; name: string; kinds: string[] }) => Promise<RegisterNoticeResult>;
  deleteDevice: (id: string) => Promise<{ ok: true } | { ok: false; status: number }>;
  sendTest: (id: string) => Promise<{ ok: true } | { ok: false; code: 'rate_limited' | 'not_found' | 'error' }>;
  clearBrowser: () => Promise<ClearBrowserResult>;
  hasPendingClear: () => boolean;
  readOwner: () => string | null;
  writeOwner: (userId: string) => void;
  clearOwner: () => void;
}

type Op = 'idle' | 'look' | 'turnOn' | 'turnOff' | 'remove' | 'test';

/** Single serialized controller for phone notices: one op at a time, generation counter discards stale answers,
 *  and every displayed state comes only from the last full look across permission, worker, subscription, and server. */
export function createPhoneNoticeController(deps: NoticeControllerDeps) {
  let seq = 0;
  let op: Op = 'idle';
  let load: 'loading' | 'off' | 'error' | 'ok' = 'loading';
  let data: NoticesPayload | null = null;
  let env: PushEnv = 'unsupported';
  let permission = 'default';
  let hasWorker = false;
  let subMatches = false;
  let serverRefusedPush = false;
  let switchingTo: boolean | null = null;
  let pendingClearFailed = false;
  let busyDeviceId: string | null = null;
  let testing = false;
  let feedback: NoticeFeedback | null = null;
  const listeners = new Set<() => void>();

  const ownerMatches = () => {
    const uid = deps.getUserId();
    const owner = deps.readOwner();
    if (!uid) return false;
    return owner === uid;
  };

  const buildSnapshot = (): NoticeSnapshot => {
    const view = derivePhoneNoticeState({
      load,
      data,
      env,
      permission,
      hasWorker,
      serverRefusedPush,
      switchingTo,
      pendingClearFailed,
      browserSubscribedKeyMatches: subMatches,
      ownerMatches: ownerMatches(),
    });
    return {
      view,
      data,
      offered: load === 'ok' && data !== null && data.kinds.includes(NOTICE_KIND_NOVIE_WROTE),
      busy: op !== 'idle',
      busyDeviceId,
      testing,
      feedback,
    };
  };

  let snapshot: NoticeSnapshot = buildSnapshot();
  const emit = () => {
    snapshot = buildSnapshot();
    for (const fn of [...listeners]) {
      try { fn(); } catch { /* ignore */ }
    }
  };

  const readBrowserState = async (serverKey: string | null) => {
    const input = deps.getEnv();
    const nextEnv = detectPushEnv(input);
    const reg = await deps.findRegistration();
    const sub = reg ? await deps.getSubscription(reg).catch(() => null) : null;
    const matches = Boolean(serverKey && sub && subscriptionMatchesKey(sub, serverKey));
    return { nextEnv, permission: input.permission, hasWorker: Boolean(reg), matches };
  };

  const applyLook = (mySeq: number, result: FetchNoticesResult, browser: { nextEnv: PushEnv; permission: string; hasWorker: boolean; matches: boolean }) => {
    if (mySeq !== seq) return;
    env = browser.nextEnv;
    permission = browser.permission;
    hasWorker = browser.hasWorker;
    if (result.status === 'off') {
      data = null;
      subMatches = false;
      load = 'off';
      return;
    }
    if (result.status === 'error') {
      data = null;
      subMatches = false;
      load = 'error';
      return;
    }
    data = result.data;
    subMatches = browser.matches;
    load = 'ok';
  };

  const performFullLook = async (mySeq: number, skipPendingRetry = false): Promise<void> => {
    if (!skipPendingRetry) {
      if (deps.hasPendingClear()) {
        const cleared = await deps.clearBrowser();
        if (mySeq !== seq) return;
        if (!cleared.ok) {
          pendingClearFailed = true;
          emit();
          return;
        }
      }
      pendingClearFailed = false;
    }

    const result = await deps.fetchNotices();
    if (mySeq !== seq) return;

    if (result.status === 'error') {
      const input = deps.getEnv();
      env = detectPushEnv(input);
      permission = input.permission;
      // Do NOT unregister or change the browser on a failed or malformed server answer.
      applyLook(mySeq, result, { nextEnv: env, permission, hasWorker, matches: false });
      emit();
      return;
    }

    if (result.status === 'off' || !result.data.kinds.includes(NOTICE_KIND_NOVIE_WROTE)) {
      const existingReg = await deps.findRegistration();
      if (mySeq !== seq) return;
      if (existingReg) {
        const cleared = await deps.clearBrowser();
        if (mySeq !== seq) return;
        if (!cleared.ok) pendingClearFailed = true;
      }
      applyLook(mySeq, { status: 'off' }, { nextEnv: detectPushEnv(deps.getEnv()), permission: deps.getEnv().permission, hasWorker: false, matches: false });
      emit();
      return;
    }

    const browser = await readBrowserState(result.data.key);
    if (mySeq !== seq) return;
    applyLook(mySeq, result, browser);
    emit();
  };

  /** Looks again at both the server and the browser. Older answers are discarded. */
  const look = async (): Promise<void> => {
    if (op !== 'idle' && op !== 'look') return;
    const mySeq = ++seq;
    op = 'look';
    emit();
    try {
      await performFullLook(mySeq);
    } finally {
      if (mySeq === seq && op === 'look') {
        op = 'idle';
        emit();
      }
    }
  };

  const turnOn = async (): Promise<void> => {
    if (op !== 'idle' && op !== 'look') return;
    const current = data;
    if (!current || !current.kinds.includes(NOTICE_KIND_NOVIE_WROTE)) return;
    const userId = deps.getUserId();
    const mySeq = ++seq;
    op = 'turnOn';
    switchingTo = true;
    feedback = null;
    emit();

    let didTryClear = false;
    let touchedBrowser = false;
    const rollback = async (): Promise<boolean> => {
      if (!touchedBrowser) return true;
      didTryClear = true;
      const cleared = await deps.clearBrowser();
      if (!cleared.ok) {
        pendingClearFailed = true;
        feedback = { tone: 'alert', key: 'settings.phoneNotice.rollbackFailed' };
        return false;
      }
      return true;
    };

    try {
      // Prompt happens strictly inside the user's tap.
      const envNow = deps.getEnv();
      const perm = envNow.permission === 'granted' ? 'granted' : await deps.requestPermission();
      if (perm !== 'granted') {
        return;
      }

      const reg = await deps.registerWorker(swUrl(deps.getLocale()));
      touchedBrowser = true;

      const existing = await deps.getSubscription(reg).catch(() => null);
      let sub: PushSubscription | null = existing && subscriptionMatchesKey(existing, current.key) ? existing : null;
      if (!sub) {
        if (existing) {
          try { await existing.unsubscribe(); } catch { /* ignore before re-subscribe */ }
        }
        const serverKeyBytes = base64UrlToBytes(current.key);
        const keyBuffer = new ArrayBuffer(serverKeyBytes.byteLength);
        new Uint8Array(keyBuffer).set(serverKeyBytes);
        sub = await deps.subscribe(reg, keyBuffer);
      }

      const payload = deps.extractPayload(sub, deps.getDeviceLabel());
      if (!payload) {
        const rolledBack = await rollback();
        if (rolledBack) feedback = { tone: 'alert', key: 'settings.phoneNotice.turnOnFailed' };
        return;
      }

      const saved = await deps.registerDevice(payload);
      if (!saved.ok) {
        const rolledBack = await rollback();
        if (saved.code === 'not_a_push_service') {
          serverRefusedPush = true;
        } else if (rolledBack) {
          feedback = {
            tone: 'alert',
            key: saved.code === 'too_many' ? 'settings.phoneNotice.tooMany' : 'settings.phoneNotice.turnOnFailed',
          };
        }
        return;
      }

      if (userId) deps.writeOwner(userId);
    } catch {
      const rolledBack = await rollback();
      if (rolledBack && !feedback) {
        feedback = { tone: 'alert', key: 'settings.phoneNotice.turnOnFailed' };
      }
    } finally {
      switchingTo = null;
      await performFullLook(mySeq, didTryClear);
      if (mySeq === seq) {
        op = 'idle';
        emit();
      }
    }
  };

  const turnOff = async (): Promise<void> => {
    if (op !== 'idle' && op !== 'look') return;
    const mySeq = ++seq;
    op = 'turnOff';
    switchingTo = false;
    feedback = null;
    emit();

    let didTryClear = false;
    try {
      const mine = data?.devices.find((d) => d.this) ?? null;
      if (mine) {
        const res = await deps.deleteDevice(mine.id);
        if (!res.ok && res.status !== 404 && res.status !== 0) {
          feedback = { tone: 'alert', key: 'settings.phoneNotice.turnOffFailed' };
          return;
        }
      }
      // Always end the browser subscription & worker even if the server was unreachable.
      didTryClear = true;
      const cleared = await deps.clearBrowser();
      if (!cleared.ok) {
        pendingClearFailed = true;
        feedback = { tone: 'alert', key: 'settings.phoneNotice.turnOffBrowserFailed' };
        return;
      }
      pendingClearFailed = false;
      deps.clearOwner();
    } catch {
      didTryClear = true;
      const cleared = await deps.clearBrowser();
      if (!cleared.ok) {
        pendingClearFailed = true;
        feedback = { tone: 'alert', key: 'settings.phoneNotice.turnOffBrowserFailed' };
      } else {
        feedback = { tone: 'alert', key: 'settings.phoneNotice.turnOffFailed' };
      }
    } finally {
      switchingTo = null;
      await performFullLook(mySeq, didTryClear);
      if (mySeq === seq) {
        op = 'idle';
        emit();
      }
    }
  };

  const remove = async (device: NoticeDevice): Promise<void> => {
    if (op !== 'idle' && op !== 'look') return;
    const mySeq = ++seq;
    op = 'remove';
    busyDeviceId = device.id;
    feedback = null;
    emit();

    let didTryClear = false;
    try {
      const res = await deps.deleteDevice(device.id);
      if (!res.ok && res.status !== 404) {
        feedback = { tone: 'alert', key: 'settings.phoneNotice.removeFailed' };
        return;
      }
      if (device.this) {
        didTryClear = true;
        const cleared = await deps.clearBrowser();
        if (!cleared.ok) {
          pendingClearFailed = true;
          feedback = { tone: 'alert', key: 'settings.phoneNotice.turnOffBrowserFailed' };
          return;
        }
      }
      feedback = { tone: 'status', key: 'settings.phoneNotice.removed' };
    } finally {
      busyDeviceId = null;
      await performFullLook(mySeq, didTryClear);
      if (mySeq === seq) {
        op = 'idle';
        emit();
      }
    }
  };

  const sendTest = async (device: NoticeDevice): Promise<void> => {
    if (op !== 'idle' && op !== 'look') return;
    const mySeq = ++seq;
    op = 'test';
    testing = true;
    feedback = null;
    emit();

    let needsLook = false;
    try {
      const res = await deps.sendTest(device.id);
      if (res.ok) {
        feedback = { tone: 'status', key: 'settings.phoneNotice.testSent' };
      } else if (res.code === 'rate_limited') {
        feedback = { tone: 'alert', key: 'settings.phoneNotice.testWait' };
      } else if (res.code === 'not_found') {
        feedback = { tone: 'alert', key: 'settings.phoneNotice.testFailed' };
        needsLook = true;
      } else {
        feedback = { tone: 'alert', key: 'settings.phoneNotice.testFailed' };
      }
    } finally {
      testing = false;
      if (needsLook) await performFullLook(mySeq);
      if (mySeq === seq) {
        op = 'idle';
        emit();
      }
    }
  };

  const reset = (): void => {
    seq += 1;
    op = 'idle';
    load = 'loading';
    data = null;
    subMatches = false;
    hasWorker = false;
    serverRefusedPush = false;
    switchingTo = null;
    pendingClearFailed = deps.hasPendingClear();
    busyDeviceId = null;
    testing = false;
    feedback = null;
    emit();
  };

  return {
    getSnapshot: () => snapshot,
    subscribe: (fn: () => void) => {
      listeners.add(fn);
      return () => { listeners.delete(fn); };
    },
    look,
    turnOn,
    turnOff,
    remove,
    sendTest,
    reset,
    /** Updates the cached pending-clear flag without wiping an active op. */
    onExternalClear: () => {
      resetNoticesAvailability();
      if (op === 'idle' || op === 'look') reset();
    },
  };
}

let currentLocale = 'en-GB';
let currentUserId = '';
export function setPhoneNoticeContext(ctx: { locale?: string; userId?: string }): void {
  if (typeof ctx.locale === 'string' && ctx.locale) currentLocale = ctx.locale;
  if (typeof ctx.userId === 'string') currentUserId = ctx.userId;
}

export const phoneNoticeController = createPhoneNoticeController({
  getEnv: readPushEnvInput,
  getLocale: () => currentLocale,
  getUserId: () => currentUserId,
  getDeviceLabel: () => defaultDeviceLabel(),
  fetchNotices,
  findRegistration: findOurRegistration,
  registerWorker: async (url) => {
    const reg = await navigator.serviceWorker.register(url, { scope: '/' });
    return navigator.serviceWorker.ready ? navigator.serviceWorker.ready : reg;
  },
  getSubscription: async (reg) => (reg.pushManager ? reg.pushManager.getSubscription() : null),
  subscribe: async (reg, keyBuffer) => reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: keyBuffer }),
  requestPermission: async () => Notification.requestPermission(),
  extractPayload: extractSubscriptionPayload,
  registerDevice: registerNoticeDevice,
  deleteDevice: deleteNoticeDevice,
  sendTest: sendTestNotice,
  clearBrowser: clearPhoneNoticeBrowser,
  hasPendingClear: hasPendingNoticeClear,
  readOwner: readNoticeOwner,
  writeOwner: writeNoticeOwner,
  clearOwner: clearNoticeOwner,
});

onNoticeBrowserCleared(() => phoneNoticeController.onExternalClear());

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
