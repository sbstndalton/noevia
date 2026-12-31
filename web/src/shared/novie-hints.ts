// What this browser writes down of the talk with Novie: his own words that she doesn't have, and nothing else. First, something he has told her in the middle of an answer and she hasn't read yet
// (`told` on her page). Her door holds it in its memory only, so after a restart of the door nobody else has his words. From the press until she has read
// it, it has become a message of its own, or it is back in his box; for his account only, and gone with a sign-out.
// Second, his draft: what stands in her box, and a message of which nobody knows yet whether it has arrived. What he typed is never lost with a reload. It goes
// once it is sent, a day after he last wrote, with a sign-out and with another account. A locked page says nothing about it.
// Third, the files that stand in his box: what they are called, how large they are and the ids her door has given them, so that they are still there after a
// reload. Never what is in them. They go once they are sent or taken out, after a day, and with a sign-out. Drafts and files belong to the talk he wrote them in.
// Fourth, how far he has seen each of his talks: ids and times.
// Fifth: the random id and the kind of a write to one of her tasks that is under way, so that after a reload, or once a phone has shut the app, her door can be asked whether it arrived.
// No word of a task, ever: the id, the kind, when it was, and whether he has still to hear that it didn't arrive. Each tab has its own, a handful at most; the next page takes over what a
// tab left that is gone. They go once he has heard what became of it, after a day, with a sign-out and with another account.
import { safeLocal, safeSession } from './safe-storage';

const KEY = 'noevia.v2.novieTab.hints';
/** Her door takes five for one answer; a few more in case two answers are under way. */
const MOST = 12;
/** Older than this, no answer runs any more that it could belong to (the door ends one after three hours). */
const OLDEST_MS = 24 * 3_600_000;
export interface KeptHint { id: string; text: string; since: number; run: string }

let blocked: () => boolean = () => false;
/** A tab whose account was replaced by another tab's sign-in writes nothing (account-device-state.ts). */
export function guardNovieHintWrites(fn: () => boolean): void { blocked = fn; }

/** When the browser has no room for it, what stood there before must not come back in its place after a reload. Without the old one there may be room. */
function store(key: string, value: string): void {
  if (safeLocal.set(key, value)) return;
  safeLocal.remove(key);
  safeLocal.set(key, value);
}
function read(): { user: string; hints: KeptHint[] } | null {
  try {
    const kept = JSON.parse(safeLocal.get(KEY) ?? 'null') as { user?: unknown; hints?: unknown } | null;
    if (typeof kept?.user !== 'string' || !Array.isArray(kept.hints)) return null;
    const good = (h: KeptHint | null) => typeof h?.id === 'string' && typeof h.text === 'string' && typeof h.since === 'number' && typeof h.run === 'string';
    return { user: kept.user, hints: (kept.hints as KeptHint[]).filter(good) };
  } catch { return null; }
}
function write(user: string, hints: KeptHint[]): void {
  if (blocked()) return;
  if (hints.length) store(KEY, JSON.stringify({ user, hints: hints.slice(-MOST) })); else safeLocal.remove(KEY);
}
const of = (user: string): KeptHint[] => { const kept = read(); return kept?.user === user ? kept.hints : []; };

export const keptHints = (user: string, now: number): KeptHint[] => of(user).filter((h) => Math.abs(now - h.since) < OLDEST_MS);
/** One at a time, so two tabs of his don't take each other's away. */
export const keepHint = (user: string, { id, text, since, run }: KeptHint): void => write(user, [...of(user).filter((h) => h.id !== id), { id, text, since, run }]);
export function dropHint(user: string, id: string): void { const all = of(user); if (all.some((h) => h.id === id)) write(user, all.filter((h) => h.id !== id)); }
/** Somebody else signed in: nothing of the one before stays. */
export function claimNovieHints(user: string): void {
  const kept = safeLocal.get(KEY);
  if (kept !== null && read()?.user !== user) safeLocal.remove(KEY);
  for (const key of drafts()) if (readDraft(key)?.user !== user) safeLocal.remove(key);
  for (const key of fileKeys()) if (readFiles(key)?.user !== user) safeLocal.remove(key);
  if (safeLocal.get(SEEN) !== null && readSeen()?.user !== user) safeLocal.remove(SEEN);
  if (safeLocal.get(LEGACY_FILES) !== null) safeLocal.remove(LEGACY_FILES);
  dropTasks(user);
  trimTasks(user, Date.now());
}
const TASKS = 'noevia.v2.novieTasks.';
const taskKeys = (): string[] => safeLocal.keys().filter((k) => k.startsWith(TASKS));
export interface KeptTask { write: string; act: string; at: number; how?: 'not' }
const TASKS_MOST = 5;
/** The newest few of them, and none that is older than a day. */
const newest = (all: readonly KeptTask[], now: number): KeptTask[] => all.filter((x) => Math.abs(now - x.at) < OLDEST_MS).sort((a, b) => a.at - b.at).slice(-TASKS_MOST);
function readTasks(value: string | null, now: number): KeptTask[] {
  try {
    const kept = JSON.parse(value ?? '[]') as Partial<KeptTask>[];
    return newest((Array.isArray(kept) ? kept : []).filter((x): x is KeptTask => typeof x?.write === 'string' && typeof x.act === 'string' && typeof x.at === 'number'), now);
  } catch { return []; }
}
export const keptTasks = (user: string, tab: string, now: number): KeptTask[] => readTasks(safeLocal.get(`${TASKS}${user}:${tab}`), now);
export function keepTasks(user: string, tab: string, all: readonly KeptTask[], now: number): void {
  const key = `${TASKS}${user}:${tab}`, some = newest(all, now);
  if (!some.length) safeLocal.remove(key); else if (!blocked()) store(key, JSON.stringify(some));
}
/** What has become too old goes, whichever tab it is from. It only takes away: nothing comes back that a sign-out has removed. */
export function trimTasks(user: string, now: number): void {
  for (const key of taskKeys()) {
    if (!key.startsWith(`${TASKS}${user}:`)) continue;
    const was = safeLocal.get(key), some = readTasks(was, now), value = JSON.stringify(some);
    if (!some.length) safeLocal.remove(key); else if (value !== was && !blocked()) store(key, value);
  }
}
/** What tabs have left that are gone, a phone's app that was shut among them. A tab that is open keeps its own: which ones are, the browser's locks say. Without them nobody can tell, and
 *  nothing is taken. One page at a time, so that of two that open together only one takes it. */
export async function leftTasks(user: string, tab: string, still: () => boolean, now: number): Promise<KeptTask[]> {
  const mine = `${TASKS}${user}:`, others = () => taskKeys().filter((k) => k.startsWith(mine) && k !== mine + tab), locks = globalThis.navigator.locks;
  if (!others().length || !locks?.query) return [];
  try {
    return await locks.request(`${TASKS}take`, async () => {
      const open = (await locks.query()).held?.map((l) => l.name) ?? [];
      if (blocked() || !still()) return [];
      return others().filter((k) => !open.includes(DRAFT + k.slice(mine.length))).flatMap((k) => { const was = safeLocal.get(k); safeLocal.remove(k); return readTasks(was, now); });
    });
  } catch { return []; }
}
function dropTasks(but?: string): void {
  for (const key of taskKeys()) if (but === undefined || !key.startsWith(`${TASKS}${but}:`)) safeLocal.remove(key);
  for (const key of safeSession.keys()) if (key.startsWith(TASKS)) safeSession.remove(key); // where it stood before
}

export function clearNovieHints(): void {
  dropTasks();
  safeLocal.remove(KEY);
  for (const key of drafts()) safeLocal.remove(key);
  for (const key of fileKeys()) safeLocal.remove(key);
  safeLocal.remove(LEGACY_FILES);
  safeLocal.remove(SEEN);
}

/** How far he has seen each of his talks here: ids and times, no words. It says in which other talk something new stands. */
const SEEN = 'noevia.v2.novieTab.seen', MOST_SEEN = 100;
function readSeen(): { user: string; seen: Record<string, number> } | null {
  try {
    const kept = JSON.parse(safeLocal.get(SEEN) ?? 'null') as { user?: unknown; seen?: unknown } | null;
    if (typeof kept?.user !== 'string' || !kept.seen || typeof kept.seen !== 'object') return null;
    return { user: kept.user, seen: Object.fromEntries(Object.entries(kept.seen).filter((e): e is [string, number] => typeof e[1] === 'number')) };
  } catch { return null; }
}
export const keptSeen = (user: string): Map<string, number> => { const kept = readSeen(); return new Map(kept?.user === user ? Object.entries(kept.seen) : []); };
/** Read anew each time: another tab of his may have seen more. Never back to less, unless something he hasn't seen stands there. */
export function keepSeen(user: string, talk: string, upTo: number): void {
  if (blocked()) return;
  const all = keptSeen(user);
  if (all.get(talk) === upTo) return;
  all.delete(talk);
  store(SEEN, JSON.stringify({ user, seen: Object.fromEntries([...all, [talk, upTo] as const].slice(-MOST_SEEN)) }));
}

/** One list per tab, under the tab's name, matching drafts: no open tab ever drops or sends another's files. */
const FILES = 'noevia.v2.novieTab.files:';
const LEGACY_FILES = 'noevia.v2.novieTab.files';
const fileKeys = (): string[] => safeLocal.keys().filter((k) => k.startsWith(FILES));
/** `talk`: the one in whose box it stands. */
export interface KeptFile { id: string; name: string; size: number; at: number; talk?: string }
/** Ten for each talk; in more than a few of them at once nobody leaves any. */
const MOST_FILES = 60;
function readFiles(key: string): { user: string; files: KeptFile[] } | null {
  try {
    const kept = JSON.parse(safeLocal.get(key) ?? 'null') as { user?: unknown; files?: unknown } | null;
    if (typeof kept?.user !== 'string' || !Array.isArray(kept.files)) return null;
    const good = (f: KeptFile | null) => typeof f?.id === 'string' && typeof f.name === 'string' && typeof f.size === 'number' && typeof f.at === 'number';
    return { user: kept.user, files: (kept.files as KeptFile[]).filter(good) };
  } catch { return null; }
}
/** This tab's uploaded files, after a reload. Her door keeps them for a day. */
export function keptFiles(user: string, tab: string, now: number): KeptFile[] {
  const kept = readFiles(FILES + tab);
  if (kept?.user !== user) return [];
  const fresh = kept.files.filter((f) => Math.abs(now - f.at) < OLDEST_MS);
  if (!fresh.length) safeLocal.remove(FILES + tab);
  return fresh;
}
/** What has come into this tab's box and what has left it; other tabs have keys of their own. */
export function keepFiles(user: string, tab: string, come: readonly KeptFile[], gone: readonly string[]): void {
  if (blocked() || (!come.length && !gone.length)) return;
  const names = new Set([...gone, ...come.map((f) => f.id)]), files = [...keptFiles(user, tab, Date.now()).filter((f) => !names.has(f.id)), ...come].slice(-MOST_FILES);
  if (files.length) store(FILES + tab, JSON.stringify({ user, files })); else safeLocal.remove(FILES + tab);
}
/** The newest file list of a tab that is gone becomes this tab's, if its box is still `free`. Never takes files from an open tab, and requires Web Locks so open tabs can be distinguished. */
export async function leftFiles(user: string, tab: string, now: number, free: () => boolean): Promise<KeptFile[]> {
  if (!fileKeys().length || !globalThis.navigator.locks?.query) return [];
  let open: (string | undefined)[] = [];
  try { open = (await globalThis.navigator.locks.query())?.held?.map((l) => l.name) ?? []; } catch { return []; }
  if (blocked() || !free()) return [];
  const mine = FILES + tab;
  const [left] = fileKeys()
    .filter((k) => k !== mine && !open.includes(DRAFT + k.slice(FILES.length)))
    .map((k) => ({ k, kept: readFiles(k) }))
    .map(({ k, kept }) => ({ k, user: kept?.user, files: (kept?.files ?? []).filter((f) => Math.abs(now - f.at) < OLDEST_MS) }))
    .map((x) => ({ ...x, newest: x.files.reduce((m, f) => Math.max(m, f.at), -Infinity) }))
    .filter((x) => { const good = x.user === user && x.files.length > 0; if (!good) safeLocal.remove(x.k); return good; })
    .sort((a, b) => b.newest - a.newest);
  if (!left) return [];
  safeLocal.remove(left.k);
  store(mine, JSON.stringify({ user, files: left.files }));
  return left.files;
}

/** One for each of his tabs, under the tab's name: none ever writes into another's box or takes anything away there. */
const DRAFT = 'noevia.v2.novieTab.draft:';
const TAB = 'noevia.v2.novieTab.tab';
const drafts = (): string[] => safeLocal.keys().filter((k) => k.startsWith(DRAFT));
/** Five messages that wait and what he types behind them (64 KB is the most she takes of one). Longer than that is not written down: the browser gives all of Noevia about 5 MB. */
export const MOST_DRAFT = 400_000;
/** `sent`: the message at its beginning that may have arrived. Its number goes along, so that it can't be said twice. `since` is on the server's clock. */
export interface KeptWords { text: string; at: number; sent?: { id: string; text: string; since: number } }
/** `talk`: the one he wrote it in. `others`: what stands in the boxes of his other talks. */
export interface KeptDraft extends KeptWords { talk?: string; others?: (KeptWords & { talk: string })[] }

let name: string | null = null;
/** This tab's name. It stays over a reload: the tab's own storage has it while no page is open here, and only then, so that a tab he duplicates gets one of its own. For as long as the
 *  page is open a lock of that name says so to the others. */
export function thisTab(): string {
  if (name) return name;
  const was = safeSession.get(TAB), mine = name = was && /^[a-z0-9]{8,40}$/.test(was) ? was : `${Math.random().toString(36).slice(2)}${Date.now().toString(36)}`;
  safeSession.remove(TAB);
  window.addEventListener('pagehide', () => { safeSession.set(TAB, mine); });
  window.addEventListener('pageshow', () => { safeSession.remove(TAB); });
  try { void globalThis.navigator.locks?.request(DRAFT + mine, () => new Promise(() => undefined)).catch(() => undefined); } catch { /* without locks there is only this tab to think of */ }
  return mine;
}

function wordsOf(raw: unknown): KeptWords | null {
  const kept = raw as KeptWords | null;
  if (typeof kept?.text !== 'string' || typeof kept.at !== 'number') return null;
  const { text, at, sent } = kept;
  const good = typeof sent?.id === 'string' && typeof sent.text === 'string' && typeof sent.since === 'number';
  return { text, at, ...(good ? { sent } : {}) };
}
function readDraft(key: string): (KeptDraft & { user: string }) | null {
  try {
    const kept = JSON.parse(safeLocal.get(key) ?? 'null') as (KeptDraft & { user?: unknown }) | null, words = wordsOf(kept);
    if (typeof kept?.user !== 'string' || !words) return null;
    const others = (Array.isArray(kept.others) ? kept.others : []).flatMap((o) => { const w = wordsOf(o); return w && typeof o.talk === 'string' ? [{ ...w, talk: o.talk }] : []; });
    return { user: kept.user, ...words, ...(typeof kept.talk === 'string' ? { talk: kept.talk } : {}), ...(others.length ? { others } : {}) };
  } catch { return null; }
}
/** What of it is not older than a day; null when nothing is. */
function freshOf(kept: (KeptDraft & { user: string }) | null, now: number): (KeptDraft & { user: string }) | null {
  if (!kept) return null;
  const fresh = (w: KeptWords) => Math.abs(now - w.at) < OLDEST_MS, { others: all, ...own } = kept, others = all?.filter(fresh) ?? [];
  if (!fresh(own) && !others.length) return null;
  const { sent: _, ...empty } = own;
  return { ...(fresh(own) ? own : { ...empty, text: '' }), ...(others.length ? { others } : {}) };
}
/** This tab's draft, after a reload. */
export function keptDraft(user: string, tab: string, now: number): KeptDraft | null {
  const kept = readDraft(DRAFT + tab);
  if (kept?.user !== user) return null;
  const fresh = freshOf(kept, now);
  if (!fresh) safeLocal.remove(DRAFT + tab);
  return fresh;
}
/** The newest draft of a tab that is gone (closed, or ended by the phone) becomes this one's, if its box is still `free` by then. One of a tab that is open is left alone. */
export async function leftDraft(user: string, tab: string, now: number, free: () => boolean): Promise<KeptDraft | null> {
  if (!drafts().length) return null;
  let open: (string | undefined)[] = [];
  try { open = (await globalThis.navigator.locks?.query())?.held?.map((l) => l.name) ?? []; } catch { /* as without locks */ }
  if (blocked() || !free()) return null;
  const [left] = drafts().filter((k) => k !== DRAFT + tab && !open.includes(k)).map((k) => ({ k, kept: freshOf(readDraft(k), now) }))
    .filter(({ k, kept }) => { const good = kept?.user === user; if (!good) safeLocal.remove(k); return good; }).sort((a, b) => b.kept!.at - a.kept!.at);
  if (!left) return null;
  safeLocal.remove(left.k);
  store(DRAFT + tab, JSON.stringify(left.kept));
  return left.kept;
}
/** null: there is nothing any more. */
export function keepDraft(user: string, tab: string, draft: KeptDraft | null): void {
  if (blocked()) return;
  // Together no longer than one may be: this talk's first, then the others, the newest first. One that has no room is left out, not all of them.
  let left = MOST_DRAFT;
  const fits = (w: KeptWords) => { if (w.text.length > left) return false; left -= w.text.length; return true; };
  if (draft && !fits(draft)) { const { sent: _, ...empty } = draft; draft = { ...empty, text: '' }; }
  if (draft?.others) { const others = [...draft.others].sort((a, b) => b.at - a.at).filter(fits); draft = { ...draft, others }; if (!others.length) delete draft.others; }
  if (draft && (draft.text || draft.others)) store(DRAFT + tab, JSON.stringify({ user, ...draft })); else if (readDraft(DRAFT + tab)?.user === user) safeLocal.remove(DRAFT + tab);
}
