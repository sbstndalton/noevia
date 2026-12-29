// The requests of the Diary's conversation. His words go first, in a request of their own that asks no model; then the answer and its summary.
import { apiFetch, fetchDiaryMonth } from '../../shared/api';
import { splitDays } from '../../shared/diary-data';

export type WordsAnswer =
  | { kind: 'saved' } | { kind: 'queued' }
  /** This id already holds other words: a new id is needed. */
  | { kind: 'taken' }
  /** Not saved, and the same words won't be: too long, or not valid. */
  | { kind: 'refused'; code: string }
  /** Nobody can say. The same id may be sent again at any time. */
  | { kind: 'unsure'; code: string };

export interface TalkEvent { type: string; text?: string; part?: string; code?: string; reason?: string; by?: string; queued?: boolean; shortened?: boolean; edited?: boolean; xid?: string }
export interface AnswerRequest { exchangeId: string; entryDay: string; entryTime: string; message: string;
  /** Only listens to what runs, or gets what is finished; it never starts anything. */
  follow?: true }

export interface TalkApi {
  /** Whether this server saves his words before a model is asked, and whether it takes them alone. Null: not known, whatever the reason. */
  able(): Promise<{ first: boolean; alone: boolean; off: boolean; deletes?: boolean; /** An older copy of the Diary, written until this day, which a deletion doesn't reach. 'unknown': nobody can tell. */ older?: string } | null>;
  words(m: { id: string; text: string; entryDay: string; entryTime: string }): Promise<WordsAnswer>;
  /** Throws `Refused` when the server says no before the first word; any other end without `done` is a broken line. */
  answer(m: AnswerRequest, signal: AbortSignal): AsyncGenerator<TalkEvent>;
  stop(m: { exchangeId: string; entryDay: string }): Promise<boolean>;
  /** One message, or the whole day; `left`: lines in the day's file that the Diary doesn't show on it stay. Resolves only when the server says that it is gone; throws `Refused` with its reason otherwise. */
  remove(m: { entryDay: string } & ({ exchangeId: string } | { wholeDay: true; /** The messages he was asked about. */ asked: string[] } | { /** A day that was begun: only what he was asked about then. */ finish: true })): Promise<{ left: boolean }>;
  /** He is writing on: the next answer waits for him a little. */
  typing(): Promise<void>;
  /** `all`: false when older ones of a long day may be missing here. */
  records(day: string): Promise<{ rows: unknown[]; all: boolean }>;
  text(day: string): Promise<string>;
  /** Changes one entry, only while it still is what `block` says. `conflict`: it isn't, and nothing was written. `later`: the server has the change and writes it once the storage is back. */
  edit(m: { xid: string; day: string; block: string; me: string; assistant: string }): Promise<'saved' | 'conflict' | 'later'>;
}

export class Refused extends Error { constructor(public status: number, public code: string | null, /** Of a deletion: whether it was begun. */ public changed?: boolean) { super(`refused ${status}`); this.name = 'Refused'; } }

const post = (path: string, body: unknown, signal?: AbortSignal) => apiFetch(path, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body), signal });
/** `reload`: this page's token is no longer the session's (another tab, or a release, renewed it). Nothing was done, and only a loaded page gets the new one. */
const codeOf = async (r: Response): Promise<string | null> => { const v = await r.json().catch(() => null) as { code?: unknown; error?: unknown } | null; if (r.status === 403 && typeof v?.error === 'string' && /invalid csrf token/i.test(v.error)) return 'reload'; return typeof v?.code === 'string' && /^[a-z0-9_]{1,40}$/i.test(v.code) ? v.code : null; };
const WORDS = '/api/diary/entries/words';

export const talkApi: TalkApi = {
  async able() {
    try {
      const r = await post('/api/chat', { spaceId: 'diary', save: 'words-first', probe: true });
      // An app that doesn't know the question answers like this; it can't do it.
      if (r.status === 400 || r.status === 404) return { first: false, alone: false, off: true };
      // A locked account or a server in trouble says nothing about what it can do.
      if (!r.ok) return null;
      // A page of somebody else's (a public Wi-Fi wants a sign-in) is no answer.
      const v = await r.json().catch(() => undefined) as { wordsFirst?: unknown; wordsRoute?: unknown; canDelete?: unknown; olderUntil?: unknown; why?: unknown } | null;
      if (v === undefined) return null;
      if (typeof v?.wordsFirst !== 'boolean') return { first: false, alone: false, off: true };
      return { first: v.wordsFirst, alone: v.wordsFirst && v.wordsRoute === true, off: v.why === 'off', deletes: v.wordsFirst && v.canDelete === true, ...(v.olderUntil === undefined ? {} : { older: typeof v.olderUntil === 'string' && /^\d{4}-\d\d-\d\d$/.test(v.olderUntil) ? v.olderUntil : 'unknown' }) };
    } catch { return null; }
  },
  async words({ id, text, entryDay, entryTime }) {
    let r: Response;
    try { r = await post(WORDS, { id, text, entryDay, entryTime }); } catch { return { kind: 'unsure', code: typeof navigator !== 'undefined' && navigator.onLine === false ? 'offline' : 'lost' }; }
    const code = r.ok ? null : await codeOf(r);
    if (r.status === 202) return { kind: 'queued' };
    if (r.ok) {
      const v = await r.json().catch(() => null) as { ok?: unknown; queued?: unknown } | null;
      return v?.ok === true ? { kind: v.queued === true ? 'queued' : 'saved' } : { kind: 'unsure', code: 'lost' };
    }
    if (r.status === 409 && code === 'differentText') return { kind: 'taken' };
    if (r.status === 400 || r.status === 413) return { kind: 'refused', code: code ?? (r.status === 413 ? 'tooLong' : 'invalid') };
    return { kind: 'unsure', code: r.status === 401 ? 'signedOut' : r.status === 403 ? (code === 'reload' ? code : 'locked') : code ?? 'lost' };
  },
  async *answer(m, signal) {
    const r = await post('/api/chat', { spaceId: 'diary', save: 'words-first', stream: true, ...m }, signal);
    if (!r.ok || !r.body) throw new Refused(r.status, await codeOf(r));
    const reader = r.body.getReader(), decoder = new TextDecoder();
    signal.addEventListener('abort', () => { void reader.cancel().catch(() => undefined); }, { once: true });
    let buffer = '';
    try {
      for (;;) {
        const { done, value } = await reader.read();
        if (done) return;
        buffer += decoder.decode(value, { stream: true });
        for (let at = buffer.indexOf('\n\n'); at !== -1; at = buffer.indexOf('\n\n')) {
          const line = buffer.slice(0, at).split('\n').find((l) => l.startsWith('data: '));
          buffer = buffer.slice(at + 2);
          if (!line) continue;
          let event: unknown = null;
          try { event = JSON.parse(line.slice(6)); } catch { /* not an event of ours */ }
          if (event && typeof event === 'object' && typeof (event as TalkEvent).type === 'string') { yield event as TalkEvent; if ((event as TalkEvent).type === 'done') return; }
        }
      }
    } finally { void reader.cancel().catch(() => undefined); }
  },
  async stop(m) {
    const r = await post('/api/chat', { spaceId: 'diary', save: 'words-first', stop: true, ...m });
    if (!r.ok) throw new Refused(r.status, await codeOf(r));
    return (await r.json().catch(() => null) as { stopped?: unknown } | null)?.stopped === true;
  },
  async remove(m) {
    const r = await post('/api/chat', { spaceId: 'diary', save: 'words-first', delete: true, ...m });
    const said = await r.clone().json().catch(() => null) as { deleted?: unknown; changed?: unknown; left?: unknown } | null;
    if (!r.ok || said?.deleted !== true) throw new Refused(r.status, r.ok ? null : await codeOf(r), typeof said?.changed === 'boolean' ? said.changed : undefined);
    return { left: said.left === true };
  },
  async typing() { await post('/api/chat', { spaceId: 'diary', save: 'words-first', typing: true }).catch(() => undefined); },
  async records(day) {
    const whole = await post('/api/chat', { spaceId: 'diary', save: 'words-first', entryDay: day, read: true });
    // Locked, too many requests, or the engine is being set up: the old address still gives the newest hundred.
    const r = [403, 429, 503].includes(whole.status) ? await apiFetch(`/api/diary/exchanges?day=${encodeURIComponent(day)}`) : whole;
    if (!r.ok) throw new Refused(r.status, await codeOf(r));
    const v = await r.json() as { exchanges?: unknown };
    if (!Array.isArray(v?.exchanges)) throw new Refused(r.status, null);
    return { rows: v.exchanges, all: r === whole || v.exchanges.length < 100 };
  },
  async text(day) { return splitDays((await fetchDiaryMonth(day.slice(0, 7))).todayLog ?? '')[day] ?? ''; },
  async edit({ xid, day, block, me, assistant }) {
    const bytes = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(block));
    const base_hash = Array.from(new Uint8Array(bytes), (b) => b.toString(16).padStart(2, '0')).join('');
    const r = await post('/api/diary/entries/edit', { xid, me, assistant, month: day.slice(0, 7), base_hash });
    if (r.status === 409) return 'conflict';
    if (r.status === 503 && /queued/.test(String((await r.clone().json().catch(() => null) as { error?: unknown } | null)?.error ?? ''))) return 'later';
    if (!r.ok) throw new Refused(r.status, await codeOf(r));
    return 'saved';
  },
};
