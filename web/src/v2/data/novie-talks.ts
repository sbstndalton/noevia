// His talks with Novie on her page (server: rs/bins/noevia-server/src/novie_tab.rs, `chats`, `new-chat`, `open-chat`, `opening`). One is open, on every page of his; her door
// says which ones there are and never one of his Diary. This object holds the list and what the menus draw of it. Going from one to another is novie-tab.ts's, because
// what stands in the box, on its way and on the page belongs to a talk.
//
// Her door has no names for them. A talk is called by the first words he wrote in it, asked for one at a time and only for the rows he sees. They live in this page's memory and
// go when she is locked. In the browser are only ids and how far he has seen each (shared/novie-hints.ts), so that an answer that came into another talk is shown as new there.
import { useSyncExternalStore } from 'react';
import type { NovieShorten } from './novie-shorten';

export interface TalkRow {
  chat: string; began: string | null; last: string;
  /** His first words there. Undefined: not asked yet; null: there are none, or too far back. */
  words: string | null | undefined;
  /** Something has come into it since he last saw it here. */
  news: boolean;
  /** Something of his stands there that he hasn't sent. */
  draft: boolean;
}
/** Why he can't change now. `answers`: she is at something, or a message of his waits. `same`: the open one is still empty, so it is new. */
export type StayWhy = 'shortens' | 'answers' | 'asks' | 'speaks' | 'gone' | 'failed' | 'same';
export interface TalksState {
  /** Her door can do it. */
  can: boolean;
  now: string | null;
  /** The others, the newest first. */
  rows: TalkRow[];
  /** Her door knows still older ones. */
  more: boolean;
  /** On the way to another: its id, or `new`. */
  going: string | null;
  why: StayWhy | null;
}
export interface TalksDeps {
  ask: <T>(method: 'GET' | 'POST', path: string, body?: unknown) => Promise<T>;
  locked: () => void;
  now: () => number;
  visible: () => boolean;
  /** Goes there; null is a new one. Null when he is there. */
  move: (chat: string | null) => Promise<StayWhy | null>;
  drafts: () => ReadonlySet<string>;
  seen: () => ReadonlyMap<string, number>;
}
interface Listed { chat: string; began: string | null; last: string }

const NOTHING: TalksState = { can: false, now: null, rows: [], more: false, going: null, why: null };
/** How often the list is asked for while he looks at her page: something may have come into another talk. */
const EVERY_MS = 60_000;
const codeOf = (e: unknown): string => { const { code } = (e ?? {}) as { code?: unknown }; return typeof code === 'string' ? code : 'lost'; };

export class NovieTalks {
  private state = NOTHING;
  private readonly listeners = new Set<() => void>();
  private closed = false;
  private turn = 0;
  private askedAt = -Infinity;
  private list: Listed[] = [];
  private readonly words = new Map<string, string | null>();
  private naming: string[] = [];
  /** The rows in his sight: a name that didn't come is asked for again with the next list. */
  private inSight: readonly string[] = [];
  private busy = false;
  /** Where he stood in each when he left it: the first line in view and how far it was from the top. At the end there is none. Only while this page is there. */
  /** The open one made shorter. */
  short: NovieShorten | null = null;
  readonly places = new Map<string, { line: string; at: number }>();
  /** The talk he has just come back to: it opens at his place, once. */
  returned: string | null = null;

  constructor(private readonly deps: TalksDeps) {}

  subscribe = (fn: () => void): (() => void) => { this.listeners.add(fn); return () => { this.listeners.delete(fn); }; };
  snapshot = (): TalksState => this.state;
  private put(next: Partial<TalksState>): void {
    if (this.closed) return;
    const now = 'now' in next ? next.now : this.state.now, drafts = this.deps.drafts(), seen = this.deps.seen();
    const rows = this.list.filter((t) => t.chat !== now).map((t) => { const upTo = seen.get(t.chat); return { ...t, words: this.words.get(t.chat), draft: drafts.has(t.chat), news: upTo !== undefined && Date.parse(t.last) > upTo }; });
    this.state = { ...this.state, ...next, rows };
    for (const fn of [...this.listeners]) fn();
  }

  /** What `status` says is open. `anew`: he has just come (back) to the page. */
  told(chat: string | null, anew: boolean): void {
    if (chat === null) { this.forget(); return; }
    if (chat !== this.state.now) this.put({ now: chat, why: null });
    else if (!anew) return;
    void this.look();
  }
  /** Now and then while he looks at her page. */
  glance(): void { if (this.state.can && this.deps.visible() && this.deps.now() - this.askedAt >= EVERY_MS) void this.look(); }
  /** Locked, or a door without it. */
  forget(): void { this.turn += 1; this.list = []; this.words.clear(); this.naming = []; this.inSight = []; this.askedAt = -Infinity; if (this.state.now || this.state.can || this.state.why) this.put(NOTHING); }
  close(): void { this.forget(); this.closed = true; }
  /** What stands in the boxes, or how far he has seen, is another. */
  drawn(): void { if (this.state.can) this.put({}); }

  async look(): Promise<void> {
    if (this.closed) return;
    const turn = this.turn += 1;
    this.askedAt = this.deps.now();
    try {
      const { list, more } = await this.deps.ask<{ list: Listed[]; more: boolean }>('GET', '/chats');
      if (turn !== this.turn) return;
      this.list = list;
      this.put({ can: true, more: more === true });
      if (this.inSight.length) this.name(this.inSight);
    } catch (e) {
      if (turn !== this.turn) return;
      if (codeOf(e) === 'locked') this.deps.locked();
      else if (codeOf(e) === 'bad_request') { this.list = []; this.put({ can: false }); }
    }
  }

  /** These rows are in his sight: what are they called? One request after the other; what is known is not asked again. */
  name(chats: readonly string[]): void {
    this.inSight = chats;
    this.naming = chats.filter((c) => !this.words.has(c));
    if (!this.busy) void this.nameNext();
  }
  /** One more, beside the rows in his sight. */
  nameAlso(chat: string): void { if (this.words.has(chat)) return; this.naming.push(chat); if (!this.busy) void this.nameNext(); }
  private async nameNext(): Promise<void> {
    this.busy = true;
    try {
      for (let chat = this.naming.shift(); chat !== undefined && !this.closed; chat = this.naming.shift()) {
        const { turn } = this;
        let words: string | null = null;
        try { words = (await this.deps.ask<{ words: string | null }>('GET', `/opening?chat=${encodeURIComponent(chat)}`)).words?.trim() || null; } catch (e) {
          if (codeOf(e) === 'locked') { this.deps.locked(); return; }
          if (codeOf(e) !== 'not_found') return; // the line is bad: asked again with the next look
        }
        // Locked meanwhile: nothing of it stays.
        if (turn !== this.turn && !this.list.some((t) => t.chat === chat)) return;
        this.words.set(chat, words);
        this.put({});
      }
    } finally { this.busy = false; }
  }

  /** His press: another talk, or a new one (null). Says whether he is there. */
  async go(chat: string | null): Promise<boolean> {
    if (this.closed || this.state.going) return false;
    this.put({ going: chat ?? 'new', why: null });
    const why = await this.deps.move(chat).catch(() => 'failed' as const);
    this.put({ going: null, why });
    if (why === 'gone') void this.look();
    return why === null;
  }
  /** What a talk is called, as far as that is known here. */
  wordsOf(chat: string): string | null { return this.words.get(chat) ?? null; }
  /** When the last line of a talk came, by her door's clock. */
  lastOf(chat: string): number | null { const at = Date.parse(this.list.find((t) => t.chat === chat)?.last ?? ''); return Number.isNaN(at) ? null : at; }
  /** What was said about the last press is read. */
  read(): void { if (this.state.why) this.put({ why: null }); }
}

export const useTalks = (talks: NovieTalks): TalksState => useSyncExternalStore(talks.subscribe, talks.snapshot, talks.snapshot);

let active: NovieTalks | null = null;
const watchers = new Set<() => void>();
export function setActiveTalks(talks: NovieTalks | null): void { if (talks === active) return; active = talks; for (const fn of [...watchers]) fn(); }
const watch = (fn: () => void): (() => void) => { watchers.add(fn); return () => { watchers.delete(fn); }; };
const none = (): (() => void) => () => undefined;
/** For the side list, which stands outside her page. */
export function useActiveTalks(): { talks: NovieTalks | null; state: TalksState } {
  const talks = useSyncExternalStore(watch, () => active, () => null);
  const state = useSyncExternalStore(talks?.subscribe ?? none, talks?.snapshot ?? (() => NOTHING), () => NOTHING);
  return { talks, state };
}
