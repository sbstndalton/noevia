// A chat project's files as a folder Code works in (GET /api/code/folders and what hangs on it). One store for the page: the folders, and the one import that may be on its way.
// A server without these addresses, or with the switch off, answers 404: then nothing of this shows anywhere.
import { useContext, useEffect, useSyncExternalStore } from 'react';
import { apiFetch } from '../../shared/api';
import { useFeature } from './features';
import { SessionContext } from './session';
import { latestRequestGate } from './latest-request';

export type FolderKind = 'import' | 'empty' | 'server';
export interface CodeFolder {
  id: string; name: string; kind: FolderKind;
  /** The chat project it came from; null when that is gone, or there never was one. */
  project: { id: string; name: string } | null;
  files: number; bytes: number; importedAt: number | null;
  /** Files of the project that are new or changed since. Null: the server doesn't say. */
  newer: number | null;
  running: boolean;
  /** Finished tasks whose work is not in the folder. */
  unaccepted: number;
  /** Its files can be had as one zip, as far as the server knows without looking into it. */
  download: boolean;
  /** It never leaves his machines: he took a file along of which nobody knows who wrote it. For good. */
  staysHome: boolean;
  /** A file in it is protected now: it can't be worked in or read any more. */
  closed: boolean;
}
export interface Can { import: boolean; empty: boolean; refresh: boolean; rename: boolean; remove: boolean }
export interface LeftOut { reason: string; count: number; names: string[] }
export interface GoesTo { kind: 'local' | 'cloud'; assistants: string[] }
interface Shown { leftOut: LeftOut[]; goesTo: GoesTo; allowed: boolean; code: string | null; token: string }
/** A file as he was shown it: `fingerprint` stands for its content and goes back unchanged. */
export interface Mine { name: string; fingerprint: string }
/** A file without a record of who wrote it. `taken`: he said that it is his, and this preview counts it in. */
export interface Unsure extends Mine { size: number; taken: boolean }
export interface ImportPreview extends Shown { name: string; files: number; bytes: number; unsure: Unsure[]; staysHome: boolean }
export interface RefreshPreview extends Shown { added: number; changed: number; removed: number; both: string[] }
/** A refusal: the server's fixed code, never its words. `count` goes with `unaccepted`. */
export interface Refusal { refused: string; count: number | null }

type Json = Record<string, unknown>;
const obj = (v: unknown): Json => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Json) : {});
const text = (v: unknown): string => (typeof v === 'string' ? v : '');
const count = (v: unknown): number => (typeof v === 'number' && Number.isFinite(v) && v > 0 ? Math.floor(v) : 0);
const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : []);
const texts = (v: unknown): string[] => list(v).filter((x): x is string => typeof x === 'string' && !!x);

function folderOf(v: unknown): CodeFolder | null {
  const f = obj(v);
  const id = text(f.id), name = text(f.name), kind = f.kind;
  if (!id || !name || (kind !== 'import' && kind !== 'empty' && kind !== 'server')) return null;
  const from = obj(f.project);
  return {
    id, name, kind, project: text(from.id) ? { id: text(from.id), name: text(from.name) } : null, files: count(f.files), bytes: count(f.bytes),
    importedAt: count(f.importedAt) || null, newer: typeof f.newer === 'number' ? count(f.newer) : null, running: f.running === true, unaccepted: count(f.unaccepted), closed: !!f.closed, staysHome: f.staysHome === true, download: obj(f.can).download === true && !f.closed,
  };
}
/** Only counted, whatever a server sends along. */
const NAMELESS = ['protected', 'origin', 'tool'];
function shownOf(b: Json): Shown {
  const goes = obj(b.goesTo);
  return {
    leftOut: list(b.leftOut).map(obj).map((l) => ({ reason: text(l.reason), count: count(l.count), names: NAMELESS.includes(text(l.reason)) ? [] : texts(l.names) })).filter((l) => l.count > 0),
    // Anything but a plain "local" counts as outside.
    goesTo: { kind: goes.kind === 'local' ? 'local' : 'cloud', assistants: texts(goes.assistants) },
    allowed: b.allowed === true && !!text(b.token), code: text(b.code) || null, token: text(b.token),
  };
}

const refusal = (code: string, n: number | null = null): Refusal => ({ refused: code, count: n });
export const isRefusal = (v: object | null): v is Refusal => !!v && 'refused' in v;

type Answer = { ok: true; status: number; body: Json } | { ok: false; status: number; refusal: Refusal };
/** The answer, or the refusal with its code. Never throws: every way it can go wrong has a sentence on the page. */
async function ask(path: string, method = 'GET', body?: Json): Promise<Answer> {
  let r: Response;
  try {
    r = await apiFetch(`/api/code/folders${path}`, { method, ...(body ? { headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) } : {}) });
  } catch { return { ok: false, status: 0, refusal: refusal('no_answer') }; }
  const answer = obj(await r.json().catch(() => null));
  if (r.ok) return { ok: true, status: r.status, body: answer };
  const code = text(answer.error) === 'diary_tainted_external_refused' ? 'paused' : text(answer.code) || (r.status === 404 ? 'gone' : r.status === 401 ? 'signed_out' : 'failed');
  return { ok: false, status: r.status, refusal: refusal(code, typeof answer.count === 'number' ? count(answer.count) : null) };
}

export interface BringingIn { projectId: string; name: string; done: number | null; of: number | null }
interface Kept {
  user: string;
  /** Null: this server doesn't offer it, or has not answered yet. */
  offer: { can: Can; folders: CodeFolder[] } | null;
  /** Something is being brought in right now. */
  coming: BringingIn | null;
  /** It didn't work, and he has not seen that yet. */
  missed: { projectId: string; name: string; code: string } | null;
}
const NONE: Kept = { user: '', offer: null, coming: null, missed: null };
let kept = NONE;
let gate = latestRequestGate();
const listeners = new Set<() => void>();
const set = (next: Partial<Kept>) => { kept = { ...kept, ...next }; for (const l of [...listeners]) l(); };
const subscribe = (l: () => void) => { listeners.add(l); return () => { listeners.delete(l); }; };
/** What an answer is held against that comes back late: another account may be signed in by then. */
const still = (user: string) => kept.user === user;

export async function loadFolders(): Promise<void> {
  const { user } = kept;
  if (!user) return;
  const newest = gate.begin();
  const r = await ask('');
  if (!still(user) || !newest()) return;
  if (!r.ok) {
    // Gone, or not for this account. Any other failure leaves what was there: every step asks the server again anyway.
    if ([403, 404, 405].includes(r.status)) set({ offer: null });
    return;
  }
  const can = obj(r.body.can);
  const yes = (k: keyof Can) => can[k] === true;
  set({ offer: { can: { import: yes('import'), empty: yes('empty'), refresh: yes('refresh'), rename: yes('rename'), remove: yes('remove') }, folders: list(r.body.folders).map(folderOf).filter((f) => f !== null) } });
}

let asking: { user: string; done: Promise<void> } | null = null;
/** For a page that opens: several of them ask at once, and one answer is enough. */
function loadOnce(): void {
  if (asking?.user === kept.user) return;
  const mine = { user: kept.user, done: loadFolders() };
  asking = mine;
  void mine.done.finally(() => { if (asking === mine) asking = null; });
}
/** A folder of his own that a task can work in, by its id: it starts at another address than one of the server's. */
export const ownFolder = (id: string): CodeFolder | undefined => kept.offer?.folders.find((f) => f.id === id && f.kind !== 'server' && !f.closed);

/** What is known of the folders, without asking: for a page that only names one. */
const NO_FOLDERS: CodeFolder[] = [];
export const useKnownFolders = (): CodeFolder[] => useSyncExternalStore(subscribe, () => kept.offer?.folders ?? NO_FOLDERS, () => NO_FOLDERS);

/** The folders, for an administrator, while Code is switched on. Read when a page that shows them opens. */
export function useCodeFolders(): Pick<Kept, 'offer' | 'coming' | 'missed'> {
  const user = useContext(SessionContext)?.user;
  const on = useFeature('codeHarness').on;
  const id = user?.role === 'admin' && on ? user.id : '';
  const now = useSyncExternalStore(subscribe, () => kept, () => NONE);
  useEffect(() => {
    if (kept.user !== id) { gate = latestRequestGate(); set({ ...NONE, user: id }); }
    loadOnce();
  }, [id]);
  return now.user === id ? now : NONE;
}

/** How many files he can be asked about at most (code_folder_routes.rs). */
const MAX_MINE = 1000;
export async function previewImport(projectId: string, mine: readonly Mine[] = []): Promise<ImportPreview | Refusal> {
  const r = await ask('/preview', 'POST', { projectId, ...(mine.length > 0 ? { mine } : {}) });
  if (!r.ok) return r.refusal;
  const unsure = list(r.body.unsure).map(obj).map((u) => ({ name: text(u.name), fingerprint: text(u.fingerprint), size: count(u.size), taken: u.taken === true })).filter((u) => u.name && u.fingerprint).slice(0, MAX_MINE);
  return { ...shownOf(r.body), name: text(r.body.name), files: count(r.body.files), bytes: count(r.body.bytes), unsure, staysHome: r.body.staysHome === true };
}
export async function previewRefresh(id: string): Promise<RefreshPreview | Refusal> {
  const r = await ask(`/${encodeURIComponent(id)}/refresh/preview`, 'POST', {});
  return r.ok ? { ...shownOf(r.body), added: count(r.body.added), changed: count(r.body.changed), removed: count(r.body.removed), both: texts(r.body.both) } : r.refusal;
}

/** How often a job is asked for, and how many times in a row it may give no answer. */
export const JOB = { everyMs: 1000, silent: 10 };

/** Makes a folder: from a project, or an empty one. It goes on when the sheet is closed; the store says that it does. */
export async function makeFolder(from: { projectId: string; name: string; token: string; cloudOk: boolean; mine: readonly Mine[] } | { name: string }): Promise<CodeFolder | Refusal> {
  const { user } = kept;
  if (kept.coming) return refusal('busy');
  const projectId = 'projectId' in from ? from.projectId : '';
  set({ coming: { projectId, name: from.name, done: null, of: null }, missed: null });
  // `cloudOk` is his yes to an assistant outside: it is not sent where nobody asked him.
  const body: Json = 'projectId' in from ? { projectId, name: from.name, token: from.token, ...(from.cloudOk ? { cloudOk: true } : {}), ...(from.mine.length > 0 ? { mine: from.mine } : {}) } : { name: from.name, empty: true };
  const end = await follow(user, await ask('', 'POST', body));
  if (!still(user)) return refusal('gone');
  await loadFolders();
  if (!still(user)) return refusal('gone');
  set({ coming: null, ...(isRefusal(end) && projectId ? { missed: { projectId, name: from.name, code: end.refused } } : {}) });
  return end;
}
async function follow(user: string, first: Answer): Promise<CodeFolder | Refusal> {
  if (!first.ok) return first.refusal;
  const job = text(first.body.job);
  if (!job) return folderOf(first.body.folder) ?? refusal('failed');
  for (let silent = 0; silent < JOB.silent;) {
    await new Promise((r) => setTimeout(r, JOB.everyMs));
    if (!still(user)) return refusal('gone');
    const r = await ask(`/jobs/${encodeURIComponent(job)}`);
    if (!r.ok) {
      // The server forgot the job, after a restart say. The list tells whether the folder is there.
      if (r.status === 404) return refusal('lost');
      if (r.refusal.refused === 'paused' || r.refusal.refused === 'signed_out') return r.refusal;
      silent += 1;
      continue;
    }
    silent = 0;
    if (r.body.state === 'done') return folderOf(r.body.folder) ?? refusal('lost');
    if (r.body.state !== 'running') return refusal(text(r.body.code) || 'failed');
    // Counted only where the server counts.
    if (kept.coming && typeof r.body.done === 'number' && count(r.body.of) > 0) set({ coming: { ...kept.coming, done: count(r.body.done), of: count(r.body.of) } });
  }
  return refusal('lost');
}
export const seenMissed = (): void => { if (kept.missed) set({ missed: null }); };

/** One change to a folder that is there: null when it is done. The list is read again after it, also when it was refused. */
async function change(path: string, method: string, body?: Json): Promise<Refusal | null> {
  const r = await ask(path, method, body);
  await loadFolders();
  return r.ok ? null : r.refusal;
}
export const refreshFolder = (id: string, token: string, cloudOk: boolean) => change(`/${encodeURIComponent(id)}/refresh`, 'POST', { token, ...(cloudOk ? { cloudOk: true } : {}) });
export const renameFolder = (id: string, name: string) => change(`/${encodeURIComponent(id)}`, 'PATCH', { name });
/** `unaccepted` is the number he was shown: the server refuses when it is another one by now. */
export const takeOut = (id: string, unaccepted: number) => change(`/${encodeURIComponent(id)}?unaccepted=${unaccepted}`, 'DELETE');

/** Which assistant outside a task in this folder would go to now, while he has not agreed to that one. Null: none, he has, the work may not leave at all, or the server
 *  doesn't say; a start then answers for itself. `assistant` stands for name and address together, and goes back unchanged with his yes. */
export async function assistantToAllow(id: string): Promise<{ assistant: string; name: string } | null> {
  const r = await ask(`/${encodeURIComponent(id)}/assistant`);
  if (!r.ok || r.body.agreed === true || r.body.allowed !== true) return null;
  const assistant = text(r.body.assistant);
  return assistant ? { assistant, name: texts(obj(r.body.goesTo).assistants).join(', ') } : null;
}
/** His yes to the one he was shown, for this folder alone. */
export async function allowAssistant(id: string, assistant: string): Promise<Refusal | null> {
  const r = await ask(`/${encodeURIComponent(id)}/assistant`, 'POST', { assistant, cloudOk: true });
  return r.ok ? null : r.refusal;
}

/** What a folder's name may not hold: control and direction signs, signs without a width, and `/` (code_folder_routes.rs `name_ok`). */
const ODD = /[\p{Cc}\u061c\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff/]/u;
const ALL_ODD = new RegExp(ODD.source, 'gu');
export const MAX_NAME = 80;
export const nameOk = (name: string): boolean => { const n = [...name].length; return n >= 1 && n <= MAX_NAME && name.trim() === name && !ODD.test(name); };
/** A project's name as a folder's. */
export const nameFrom = (project: string): string => [...project.replace(ALL_ODD, ' ').replace(/\s+/g, ' ').trim()].slice(0, MAX_NAME).join('').trim();
