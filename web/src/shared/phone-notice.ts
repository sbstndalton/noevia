// Phone notice ("Novie wrote") client helpers and pure state logic.
// Endpoints and push keys go only to the server (never logged, never stored in browser storage).
import { apiFetch } from './api';

export const NOTICE_KIND_NOVIE_WROTE = 'novie-wrote';
export const SW_PATH = '/sw.js';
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
  const hasNotification = 'Notification' in window;
  return {
    userAgent: navigator.userAgent || '',
    platform: navigator.platform || '',
    maxTouchPoints: navigator.maxTouchPoints || 0,
    standalone,
    hasServiceWorker: 'serviceWorker' in navigator && Boolean(navigator.serviceWorker),
    hasPushManager: 'PushManager' in window,
    hasNotification,
    permission: hasNotification ? Notification.permission : 'default',
  };
}

export function detectPushEnv(input: PushEnvInput = readPushEnvInput()): PushEnv {
  const ios = isIosDevice(input.userAgent, input.platform, input.maxTouchPoints);
  if (ios && !input.standalone) return 'ios-tab';
  if (!input.hasServiceWorker || !input.hasPushManager || !input.hasNotification) return 'unsupported';
  if (BLOCKED_BROWSERS.test(input.userAgent)) return 'unsupported';
  // iOS Home Screen web apps may omit "Version/... Safari/" from the user agent.
  const iosStandaloneWebApp = ios && input.standalone && /\bAppleWebKit\b/i.test(input.userAgent);
  if (!iosStandaloneWebApp && !ALLOWED_BROWSERS.test(input.userAgent)) return 'unsupported';
  if (input.permission === 'denied') return 'denied';
  return 'ready';
}

/** Short plain device label sent to the server (no personal data). */
export function defaultDeviceLabel(userAgent: string = typeof navigator === 'undefined' ? '' : navigator.userAgent || '', platform = typeof navigator === 'undefined' ? '' : navigator.platform || '', maxTouchPoints = typeof navigator === 'undefined' ? 0 : navigator.maxTouchPoints || 0): string {
  if (/\biPhone\b/i.test(userAgent)) return 'iPhone';
  if (/\biPad\b/i.test(userAgent) || (platform === 'MacIntel' && maxTouchPoints > 1)) return 'iPad';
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

/** True state derived strictly from the server response and the browser's live subscription. */
export function derivePhoneNoticeState(args: {
  load: 'loading' | 'off' | 'error' | 'ok';
  data: NoticesPayload | null;
  env: PushEnv;
  serverRefusedPush?: boolean;
  switchingTo?: boolean | null;
  browserSubscribedKeyMatches: boolean;
}): NoticeViewState {
  if (args.load === 'loading') return { kind: 'loading' };
  if (args.load === 'off') return { kind: 'hidden' };
  if (args.load === 'error' || !args.data) return { kind: 'error' };
  if (!args.data.kinds.includes(NOTICE_KIND_NOVIE_WROTE)) return { kind: 'hidden' };
  if (args.env === 'ios-tab') return { kind: 'ios-tab' };
  if (args.serverRefusedPush) return { kind: 'unsupported', serverRefused: true };
  if (args.env === 'unsupported') return { kind: 'unsupported' };
  if (args.env === 'denied') return { kind: 'denied' };
  if (typeof args.switchingTo === 'boolean') return { kind: 'switching', target: args.switchingTo };
  const mine = args.data.devices.find((d) => d.this) ?? null;
  if (mine && args.browserSubscribedKeyMatches) {
    if (mine.state === 'failing') return { kind: 'failing', device: mine, since: mine.since ?? null };
    return { kind: 'on', device: mine };
  }
  return { kind: 'off' };
}

export type FetchNoticesResult =
  | { status: 'off' }
  | { status: 'ok'; data: NoticesPayload }
  | { status: 'error' };

// Session-scoped availability cache for the Novie page's 30 s presence ping.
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

function isOurScriptUrl(scriptUrl: string | undefined): boolean {
  if (!scriptUrl) return false;
  try {
    const base = typeof window !== 'undefined' ? window.location.origin : 'https://localhost';
    const u = new URL(scriptUrl, base);
    return u.pathname === SW_PATH;
  } catch {
    return false;
  }
}

export async function findOurRegistration(): Promise<ServiceWorkerRegistration | null> {
  if (typeof navigator === 'undefined' || !('serviceWorker' in navigator) || !navigator.serviceWorker) return null;
  try {
    if (typeof navigator.serviceWorker.getRegistrations === 'function') {
      const list = await navigator.serviceWorker.getRegistrations();
      return list.find((r) => isOurScriptUrl(r.active?.scriptURL || r.waiting?.scriptURL || r.installing?.scriptURL)) ?? null;
    }
    const one = await navigator.serviceWorker.getRegistration('/');
    if (!one) return null;
    return isOurScriptUrl(one.active?.scriptURL || one.waiting?.scriptURL || one.installing?.scriptURL) ? one : null;
  } catch {
    return null;
  }
}

export async function currentBrowserSubscription(): Promise<PushSubscription | null> {
  const reg = await findOurRegistration();
  if (!reg || !reg.pushManager) return null;
  try { return await reg.pushManager.getSubscription(); } catch { return null; }
}

/** Keeps the persisted ?lang= on an already-registered service worker in step with the chosen locale. Never registers on its own. */
export async function syncNoticeLanguage(locale: string | undefined | null): Promise<void> {
  const reg = await findOurRegistration();
  if (!reg) return;
  const next = swUrl(locale);
  const current = reg.active?.scriptURL || reg.waiting?.scriptURL || reg.installing?.scriptURL || '';
  try {
    const base = typeof window !== 'undefined' ? window.location.origin : 'https://localhost';
    const u = new URL(current, base);
    if (`${u.pathname}${u.search}` === next) return;
    await navigator.serviceWorker.register(next, { scope: '/' });
  } catch { /* ignore */ }
}

/** Unsubscribes the browser push subscription and unregisters /sw.js. Best-effort, silent (never logs, never blocks sign-out). */
export async function clearPhoneNoticeBrowser(): Promise<void> {
  resetNoticesAvailability();
  const reg = await findOurRegistration();
  if (!reg) return;
  try {
    const sub = await reg.pushManager?.getSubscription();
    if (sub) await sub.unsubscribe();
  } catch { /* ignore */ }
  try { await reg.unregister(); } catch { /* ignore */ }
}

export function extractSubscriptionPayload(sub: PushSubscription, name: string): { endpoint: string; p256dh: string; auth: string; name: string; kinds: string[] } | null {
  const endpoint = sub.endpoint;
  const p256dh = bytesToBase64Url(sub.getKey('p256dh'));
  const auth = bytesToBase64Url(sub.getKey('auth'));
  if (!endpoint || !p256dh || !auth) return null;
  return { endpoint, p256dh, auth, name, kinds: [NOTICE_KIND_NOVIE_WROTE] };
}

/** Creates the presence ping controller used on Novie's page (POST /api/notices/here every 30 s while visible, unlocked, and feature is on). */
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
