// Novie's questions to other companies' models (GET /api/novie-door/ask and what hangs on it): which may be asked, the limits, and the list of what was asked.
// Only the one account whose Novie it is gets an answer; everybody else, and a server without it, gets 404. Then nothing of this shows anywhere.
import { useContext, useEffect, useSyncExternalStore } from 'react';
import { apiFetch } from '../../shared/api';
import { SessionContext } from './session';
import { latestRequestGate } from './latest-request';

export type Way = 'signin' | 'key';
export interface AskModel { id: string; inCentsPerM: number | null; outCentsPerM: number | null; priceRead: string }
export interface AskProvider {
  id: string; name: string; on: boolean; way: Way; ways: Way[];
  /** Null: the program's own choice. */
  model: string | null;
  models: AskModel[];
  /** The server's word. It may send one this page doesn't know. */
  state: string; why: string; at: number | null; until: number | null;
  hasKey: boolean;
}
export interface AskLimits { hour: number; day: number; monthCents: number | null }
export interface AskState {
  providers: AskProvider[];
  limits: AskLimits;
  /** `reservedCents` comes on top of `monthCents`. */
  used: { hour: number; day: number; monthCents: number; reservedCents: number; resets: { hour: number | null; day: number | null; month: number | null } };
  running: { id: string; provider: string; at: number } | null;
  refusedToday: { count: number; last: string; at: number | null };
}
export interface Asked {
  id: string; at: number; provider: string; model: string; way: Way; state: string;
  question: string; questionCut: boolean; answer: string; answerCut: boolean;
  seconds: number | null; cents: number | null;
}

type Json = Record<string, unknown>;
const obj = (v: unknown): Json => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Json) : {});
const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : []);
const text = (v: unknown): string => (typeof v === 'string' ? v : '');
const num = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) && v >= 0 ? v : null);
const wayOf = (v: unknown): Way => (v === 'key' ? 'key' : 'signin');
/** The server counts in seconds, the page in milliseconds. */
const time = (v: unknown): number | null => { const n = num(v); return n ? n * 1000 : null; };

function providerOf(v: unknown): AskProvider | null {
  const p = obj(v);
  const id = text(p.id), name = text(p.name);
  if (!id || !name) return null;
  return {
    id, name, on: p.on === true, way: wayOf(p.way), ways: list(p.ways).filter((w): w is Way => w === 'signin' || w === 'key'), model: text(p.model) || null,
    models: list(p.models).map(obj).filter((m) => text(m.id)).map((m) => ({ id: text(m.id), inCentsPerM: num(m.inCentsPerM), outCentsPerM: num(m.outCentsPerM), priceRead: text(m.priceRead) })),
    state: text(p.state), why: text(p.why), at: time(p.at), until: time(p.until), hasKey: p.hasKey === true,
  };
}
export function askStateOf(v: unknown): AskState | null {
  const b = obj(v), limits = obj(b.limits), used = obj(b.used), resets = obj(used.resets), run = obj(b.running), refused = obj(b.refusedToday);
  const hour = num(limits.hour), day = num(limits.day);
  if (!Array.isArray(b.providers) || hour === null || day === null) return null;
  return {
    providers: b.providers.map(providerOf).filter((p) => p !== null),
    limits: { hour, day, monthCents: num(limits.monthCents) },
    used: { hour: num(used.hour) ?? 0, day: num(used.day) ?? 0, monthCents: num(used.monthCents) ?? 0, reservedCents: num(used.reservedCents) ?? 0, resets: { hour: time(resets.hour), day: time(resets.day), month: time(resets.month) } },
    running: text(run.id) ? { id: text(run.id), provider: text(run.provider), at: time(run.at) ?? 0 } : null,
    refusedToday: { count: num(refused.count) ?? 0, last: text(refused.last), at: time(refused.at) },
  };
}
function askedOf(v: unknown): Asked | null {
  const a = obj(v);
  if (!text(a.id)) return null;
  return {
    id: text(a.id), at: time(a.at) ?? 0, provider: text(a.provider), model: text(a.model), way: wayOf(a.way), state: text(a.state),
    question: text(a.question), questionCut: a.questionCut === true, answer: text(a.answer), answerCut: a.answerCut === true, seconds: num(a.seconds), cents: num(a.cents),
  };
}

const AT = '/api/novie-door';
type Answer = { ok: boolean; status: number; body: Json };
/** Never throws. Status 0: no answer came. */
async function call(path: string, method = 'GET', body?: Json): Promise<Answer> {
  try {
    const r = await apiFetch(`${AT}${path}`, { method, ...(body ? { headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) } : {}) });
    return { ok: r.ok, status: r.status, body: obj(await r.json().catch(() => null)) };
  } catch { return { ok: false, status: 0, body: {} }; }
}

interface Kept { user: string; state: AskState | null; /** The last read got no answer; what is shown is from before. */ stale: boolean }
const NONE: Kept = { user: '', state: null, stale: false };
let kept = NONE;
let gate = latestRequestGate();
const listeners = new Set<() => void>();
const set = (next: Partial<Kept>) => { kept = { ...kept, ...next }; for (const l of [...listeners]) l(); };
const subscribe = (l: () => void) => { listeners.add(l); return () => { listeners.delete(l); }; };

function take(user: string, newest: () => boolean, r: Answer): boolean {
  // Another account by now, or something newer is on its way.
  if (kept.user !== user || !newest()) return false;
  const state = r.ok ? askStateOf(r.body) : null;
  if (state) { set({ state, stale: false }); return true; }
  // Not offered, or not to this account. Any other failure leaves what was there.
  if (r.ok || [401, 403, 404, 405].includes(r.status)) set({ state: null, stale: false });
  else if (kept.state) set({ stale: true });
  return false;
}
export async function loadAsk(): Promise<void> {
  const { user } = kept;
  if (!user) return;
  const newest = gate.begin();
  take(user, newest, await call('/ask'));
}

/** What the server offers, for an administrator; null when it offers nothing. `on` false asks nothing. */
export function useNovieAsks(on = true): { state: AskState | null; stale: boolean } {
  const user = useContext(SessionContext)?.user;
  const id = user?.role === 'admin' ? user.id : '';
  const now = useSyncExternalStore(subscribe, () => kept, () => NONE);
  useEffect(() => {
    if (!on) return;
    if (kept.user !== id) { gate = latestRequestGate(); set({ ...NONE, user: id }); }
    void loadAsk();
  }, [id, on]);
  return on && id && now.user === id ? now : NONE;
}

export type Change = { provider: string; on: boolean } | { provider: string; way: Way; model: string | null } | { limits: AskLimits };
/** One change. Null when it is saved, else the refusal's code; what is shown stays as it was. */
export async function changeAsk(change: Change): Promise<string | null> {
  const { user } = kept;
  const newest = gate.begin();
  const r = await call('/ask', 'POST', { ...change });
  if (r.ok) { if (!take(user, newest, r)) await loadAsk(); return null; }
  // Refused or unclear: the server says what holds now.
  if (r.status !== 503) await loadAsk();
  return r.status === 503 ? 'not_saved' : text(r.body.error) || 'failed';
}
/** The key goes out once and never comes back: the page only learns that there is one. */
export async function saveAskKey(provider: string, key: string): Promise<boolean> {
  const r = await call('/ask/key', 'PUT', { provider, key });
  await loadAsk();
  return r.ok;
}
export async function removeAskKey(provider: string): Promise<boolean> {
  const r = await call(`/ask/key?provider=${encodeURIComponent(provider)}`, 'DELETE');
  await loadAsk();
  return r.ok;
}

export interface AskedPage { asks: Asked[]; next: string | null }
export async function readAsked(before = ''): Promise<AskedPage | null> {
  const r = await call(`/asks${before ? `?before=${encodeURIComponent(before)}` : ''}`);
  return r.ok && Array.isArray(r.body.asks) ? { asks: r.body.asks.map(askedOf).filter((a) => a !== null), next: text(r.body.next) || null } : null;
}
/** The first page read again, over a list that may go further back: what is newer than its end is replaced, the rest stays. */
export function joinAsked(first: AskedPage, had: AskedPage | null): AskedPage {
  const last = first.asks.at(-1);
  if (!had || !last || !first.next) return first;
  const ids = new Set(first.asks.map((a) => a.id));
  const older = had.asks.filter((a) => a.at < last.at && !ids.has(a.id));
  return older.length > 0 ? { asks: [...first.asks, ...older], next: had.next } : first;
}
/** One question whole. */
export async function readWhole(id: string): Promise<Asked | null> {
  const r = await call(`/asks/${encodeURIComponent(id)}`);
  return r.ok ? askedOf(r.body) : null;
}
export const stopAsk = async (id: string): Promise<boolean> => (await call(`/asks/${encodeURIComponent(id)}/stop`, 'POST')).ok;
/** One that is gone already is deleted, which is what was wanted. */
export const deleteAsk = async (id: string): Promise<boolean> => { const r = await call(`/asks/${encodeURIComponent(id)}`, 'DELETE'); return r.ok || r.status === 404; };
export const deleteAllAsks = async (): Promise<boolean> => (await call('/asks', 'DELETE')).ok;
