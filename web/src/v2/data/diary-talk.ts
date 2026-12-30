// The conversation of one Diary day, for as long as the tab lives: it goes on while another page is open. No entry text is logged.
// Words he sends are kept in this tab before anything else happens, and let go only once the day was read again and the file has them (or he took them back).
import { useEffect, useMemo, useSyncExternalStore } from 'react';
import { onDeviceCleared } from '../../shared/account-device-state';
import { DIARY_DRAFT_PREFIXES } from '../../shared/diary-draft-keys';
import { localTimestamp } from '../../shared/diary-data';
import { randomSessionId } from '../../shared/diary-workspace';
import { forgetDeletedDiaryWords } from '../../shared/diary-unsent';
import { safeSession, type StorageLike } from '../../shared/safe-storage';
import { BUSY_MODEL, conversation, readDay, readExchange, type DayEntry, type Exchange, type Kept, type Turn } from '../lib/diary-talk';
import { Refused, talkApi, type TalkApi } from './diary-talk-api';
import { forgetTalkSwitch, talkSwitch, tellTalkSwitch } from './diary-talk-switch';

export const outboxKey = (user: string, day: string): string => `${DIARY_DRAFT_PREFIXES.outbox}${user}:${day}`;
export const talkDraftKey = (user: string, day: string): string => `${DIARY_DRAFT_PREFIXES.talk}${user}:${day}`;

export function readKept(store: Pick<StorageLike, 'getItem'>, user: string, day: string): Kept[] {
  try {
    const v = JSON.parse(store.getItem(outboxKey(user, day)) ?? '[]') as unknown;
    return (Array.isArray(v) ? v as Partial<Kept>[] : []).filter((k) => typeof k?.id === 'string' && typeof k.words === 'string' && k.words.trim())
      .map((k) => ({ id: k.id!, day, words: k.words!, at: typeof k.at === 'number' ? k.at : 0, entryTime: typeof k.entryTime === 'string' ? k.entryTime : '', state: k.state === 'saved' || k.state === 'queued' || k.state === 'unsaved' ? k.state : 'sending', code: typeof k.code === 'string' ? k.code : null }));
  } catch { return []; }
}

export interface TalkState {
  day: string;
  /** The day was read at least once. */
  ready: boolean;
  /** The last read failed: what is shown may not be all. */
  readFailed: boolean;
  /** The file was read, the whole answers were not: what stands under his words is the summary. */
  answersMissing: boolean;
  turns: Turn[];
  /** Every message of the day the server has a record of, also one that isn't shown because its entry was taken out of the file: a deletion of the day names them all. */
  recorded: readonly string[];
  /** The message an answer is being written for in this tab. */
  live: string | null;
  /** His words are on their way or an answer is being written: the box offers Stop. A summary in the making doesn't keep him from writing on. */
  answering: boolean;
  /** Said in this tab since it was opened: these show "Saved", the others their time. */
  fresh: ReadonlySet<string>;
  stopFailed: boolean;
  /** A message was let go because its entry was deleted meanwhile; said until he writes again. */
  deleted: boolean;
  /** A message that waited in this tab was found in the file. Only this makes "saved" true of it: it can also have been deleted, put away or taken back. */
  arrived: boolean;
  /** The browser holds his words over a reload; false: they are in this page's memory only. */
  keeps: boolean;
  /** The server refused this page's token. `reload`: a loaded page gets the new one. `signIn`: that has been tried and didn't help. */
  token: 'reload' | 'signIn' | null;
}

interface Clock { now(): Date; later(run: () => void, ms: number): unknown; cancel(timer: unknown): void }
const realClock: Clock = { now: () => new Date(), later: (run, ms) => setTimeout(run, ms), cancel: (timer) => clearTimeout(timer as ReturnType<typeof setTimeout>) };

/** Waits that say nothing about his words themselves: the same id is sent again by itself. */
const PASSING = new Set(['lost', 'offline', 'busy', 'stillBusy', 'storageAway', 'interrupted', 'companionAway']);
/** Refused for what they are, before anything was kept of them. */
export const NEEDS_CHANGE: ReadonlySet<string> = new Set(['tooLong', 'invalid']);
const AGAIN_MS = [3_000, 10_000, 30_000, 60_000];
const JOIN_MS = [300, 3_000, 10_000, 30_000, 60_000];
/** Where there is no line to listen to: how often the day is read again, and how often after a minute. In a tab nobody sees: not at all. */
const LOOK_MS = 15_000, LATER_MS = 60_000;
/** How often at most the server is told that he is writing. */
const TYPING_MS = 8_000;
/** Past midnight the evening before stays above the new day while its last words are younger than this. */
const EVENING_MS = 3 * 3_600_000;
/** A line that says nothing for this long is taken for broken: before his words are saved, and after. The same id finds the running exchange again. */
const WORDS_MS = 60_000, QUIET_MS = 300_000;

const canSend = (): boolean => { const { says } = talkSwitch(); return says !== 'off' && says !== 'old'; };

const unsaved = new Set<DiaryTalk>();
const ask = (e: BeforeUnloadEvent) => { e.preventDefault(); };
/** While words he sent stand in this tab and nowhere else, the browser asks before it lets them go. */
function askBeforeLeaving(talk: DiaryTalk, has: boolean): void {
  if (has) unsaved.add(talk); else unsaved.delete(talk);
  if (typeof window === 'undefined') return;
  if (unsaved.size) window.addEventListener('beforeunload', ask); else window.removeEventListener('beforeunload', ask);
}

/** How a deletion ended. `left`: something stays in the day's file that the Diary doesn't show on it. */
export type Removed = { gone: true; left: boolean } | { gone?: undefined; code: string; changed: boolean };

export class DiaryTalk {
  private state: TalkState;
  private readonly listeners = new Set<() => void>();
  private entries: DayEntry[] = [];
  private records: Exchange[] = [];
  /** The ids of all records as the server sent them, readable for this page or not. */
  private ids = new Set<string>();
  /** What the open line of an answer has said, and what it had said when it ended, until the record was read after that. */
  private readonly lines = new Map<string, { x: Exchange; open: boolean; since: number }>();
  private kept: Kept[];
  private readonly confirmed = new Map<string, number>();
  /** During which read the server last said that a message is saved or waits for the storage. */
  private readonly told = new Map<string, number>();
  private readonly fresh = new Set<string>();
  private reads = 0;
  private whole = false;
  /** The outbox stands in the tab's storage. */
  private stored = false;
  private closed = false;
  private reading: Promise<void> | null = null;
  private follow: unknown = null;
  private looks = 0;
  private readonly joins = new Map<string, number>();
  private readonly again = new Map<string, { timer: unknown; tries: number }>();
  /** "Try again", pressed while the line of that message's last answer was still open: asked for again as soon as it has ended. Whatever else is to be answered waits in the
   *  server's mailbox, not here. */
  private readonly pressed = new Set<string>();
  private readonly removing = new Map<string, Promise<Removed>>();
  private typedAt = 0;
  private watched = 0;
  /** Ends the listening to an answer, if the server has all that this page wanted to tell it. */
  private readonly hears = new Set<() => void>();

  constructor(private readonly user: string, readonly day: string, private readonly api: TalkApi = talkApi, private readonly store: StorageLike & { kept?: (key: string) => boolean } = safeSession, private readonly clock: Clock = realClock) {
    this.kept = readKept(store, user, day);
    this.stored = this.kept.length > 0;
    askBeforeLeaving(this, this.kept.some((k) => k.state === 'sending' || k.state === 'unsaved'));
    this.state = { day, ready: false, readFailed: false, answersMissing: false, turns: [], recorded: [], live: null, answering: false, fresh: new Set(), stopFailed: false, deleted: false, arrived: false, keeps: true, token: null };
    this.draw();
  }

  subscribe = (run: () => void): (() => void) => { this.listeners.add(run); return () => { this.listeners.delete(run); }; };
  get = (): TalkState => this.state;

  /** While a page shows this day. A line that is open goes on without one. */
  watch(): () => void {
    this.watched += 1;
    if (this.watched === 1) void this.open();
    return () => { this.watched -= 1; if (!this.watched) { this.clock.cancel(this.follow); this.follow = null; } };
  }

  private async open(): Promise<void> {
    await this.read();
    // What he sent, and nobody has said yet that it is saved, goes out again under the same id: nothing is written twice.
    if (canSend()) for (const k of [...this.kept]) if ((k.state === 'sending' || (k.state === 'unsaved' && (k.code === 'signedOut' || k.code === 'reload' || PASSING.has(k.code ?? 'lost')))) && !this.lines.get(k.id)?.open) void this.deliver(k.id);
  }

  /** The page came back into view, or the connection did. */
  wake(): void {
    if (!this.watched) return;
    this.looks = 0;
    void this.read();
    for (const [id, a] of [...this.again]) { this.clock.cancel(a.timer); this.again.delete(id); void this.deliver(id); }
  }

  /** Records first, then the file: an entry saved in between is then in the file, and never taken for one he deleted. */
  read(): Promise<void> {
    this.reading ??= (async () => {
      const started = ++this.reads;
      const got = await this.api.records(this.day).catch(() => null);
      let records = got && got.rows.map(readExchange).filter((x): x is Exchange => !!x);
      const text = await this.api.text(this.day).catch(() => null);
      if (this.closed) { this.reading = null; return; }
      if (text !== null) this.entries = readDay(text);
      if (records && !got!.all) { const now = new Set(records.map((x) => x.id)); records = [...this.records.filter((x) => !now.has(x.id)), ...records]; }
      // Records are only taken together with the file: against an older one, a new entry would look like one he deleted. If nothing was read yet, they are better than nothing.
      if (records && (text !== null || !this.state.ready)) {
        this.records = records;
        this.ids = new Set([...(got!.all ? [] : this.ids), ...got!.rows.map((x) => (x as { id?: unknown } | null)?.id).filter((x): x is string => typeof x === 'string')]);
      }
      if (records && text !== null) this.whole = true;
      const inFile = new Set(this.entries.map((e) => e.xid)), known = new Map(this.records.map((x) => [x.id, x]));
      // Let go of what the file has, and of what was confirmed before this read began: then the file is right about it.
      // The record can take a "saved" or a "waits for the storage" back: the words never reached the file. Then this tab holds them as unsaved again, for every page that asks.
      if (got) for (const k of [...this.kept]) {
        const now = records?.find((x) => x.id === k.id)?.words;
        if ((k.state === 'saved' || k.state === 'queued') && now?.state === 'failed' && !inFile.has(k.id) && !this.lines.get(k.id)?.open && (this.told.get(k.id) ?? -1) < started) this.fail(k.id, now.code ?? 'notSaved');
      }
      if (text !== null && this.kept.some((k) => inFile.has(k.id))) this.state = { ...this.state, arrived: true };
      if (text !== null) this.keep(this.kept.filter((k) => !inFile.has(k.id) && !(records && (this.confirmed.get(k.id) ?? Infinity) < started)));
      // Waiting for the storage, as far as this tab knows, and the server has no record of it any more: deleted on another device. Sent once more, the server says so.
      if (records && got!.all && text !== null) for (const k of this.kept) if (k.state === 'queued' && !known.has(k.id) && !inFile.has(k.id) && (this.told.get(k.id) ?? -1) < started) void this.deliver(k.id);
      if (records && text !== null) for (const [id, line] of this.lines) if (!line.open && line.since < started && (known.has(id) || inFile.has(id))) this.lines.delete(id);
      this.set({ ready: this.state.ready || text !== null, readFailed: text === null, answersMissing: !got?.all });
      this.reading = null;
      this.plan();
    })();
    return this.reading;
  }

  /** What still runs on the server is listened to. Only where there is nothing to listen to, the day is read again now and then. */
  private plan(): void {
    this.clock.cancel(this.follow);
    this.follow = null;
    if (!this.watched || this.closed || (typeof document !== 'undefined' && document.visibilityState === 'hidden')) return;
    const running = this.records.find((x) => x.running && x.words && !x.deleting && !this.lines.get(x.id)?.open);
    if (running && !this.state.answering && canSend()) {
      const n = this.joins.get(running.id) ?? 0;
      this.joins.set(running.id, n + 1);
      this.follow = this.clock.later(() => { void this.join(running.id); }, JOIN_MS[Math.min(n, JOIN_MS.length - 1)]!);
      return;
    }
    // The newest that waits: under it the next answer will stand. The server tells when she begins.
    const waiting = running ? undefined : [...this.records].sort((a, b) => a.startedAt - b.startedAt).reverse().find((x) => x.answer.state === 'waiting' && !x.deleting);
    if (waiting && !this.state.answering && canSend() && ![...this.lines.values()].some((l) => l.open)) {
      const n = this.joins.get(waiting.id) ?? 0;
      this.joins.set(waiting.id, n + 1);
      this.follow = this.clock.later(() => { void this.join(waiting.id); }, JOIN_MS[Math.min(n, JOIN_MS.length - 1)]!);
      return;
    }
    const waits = !!running || !!waiting || this.records.some((x) => x.deleting?.how === 'now') || this.state.turns.some((t) => t.answerState === 'failed' && t.again) || [...this.lines.values()].some((l) => !l.open) || this.kept.some((k) => k.state === 'queued') || this.state.readFailed || this.state.answersMissing
      || this.state.turns.some((t) => t.wordsState === 'saved' && t.summaryState === 'failed');
    if (!waits) { this.looks = 0; return; }
    this.follow = this.clock.later(() => { void this.read(); }, ++this.looks * LOOK_MS <= LATER_MS ? LOOK_MS : LATER_MS);
  }

  /** Listens to what runs on another device or went on without this page. It is looked at once more right before: an answer he has stopped meanwhile stays stopped. */
  private async join(id: string): Promise<void> {
    const got = await this.api.records(this.day).catch(() => null);
    if (this.closed || !this.watched) return;
    const now = got?.rows.map(readExchange).find((x) => x?.id === id);
    // What the record says now, not what it said when the day was read: the model may have become free since.
    if (now) this.records = this.records.map((x) => (x.id === id ? now : x));
    if ((now?.running || now?.answer.state === 'waiting') && !this.state.answering) await this.deliver(id, true); else await this.read();
  }

  /** Tells the server that he writes on while something waits, or an answer is being written. */
  typing(): void {
    const now = this.clock.now().getTime();
    if (now - this.typedAt < TYPING_MS || !canSend() || this.gone() || !(this.state.answering || this.state.turns.some((t) => t.answerState === 'waiting'))) return;
    this.typedAt = now;
    void this.api.typing();
  }

  /** Takes his words, also while an answer is being written: then they wait for the next one. False: nothing was taken, and they stay in the box. */
  send(words: string): boolean {
    // Exactly as typed, blank lines and spaces too: what the file does with them is the server's to say.
    if (!words.trim() || this.gone()) return false;
    const id = randomSessionId().toLowerCase();
    this.fresh.add(id);
    if (this.state.deleted) this.set({ deleted: false });
    const now = this.clock.now();
    this.keep([...this.kept, { id, day: this.day, words, at: now.getTime(), entryTime: localTimestamp(now), state: 'sending', code: null }]);
    void this.deliver(id);
    return true;
  }

  /** "Try again", for words and for an answer: always the same id, and the server makes only what is missing. */
  retry(id: string): void {
    const a = this.again.get(id);
    if (a) { this.clock.cancel(a.timer); this.again.delete(id); }
    const turn = this.state.turns.find((x) => x.id === id), state = turn?.answerState ?? '';
    // It waits already, or the answer to a later message is for it too: the server has it.
    if (['waiting', 'with'].includes(state) && turn?.wordsState !== 'unsaved') return;
    // Also while another answer is being written: the server puts it into its mailbox then, and it is answered next.
    if (!this.lines.get(id)?.open) void this.deliver(id);
    // The button is there as soon as it failed, a moment before that line has ended: the press counts, and it goes out right after it.
    else if (['failed', 'stopped'].includes(state)) this.pressed.add(id);
  }

  /** Words the server won't take as they are go back into the box, to be changed. Only those: of any others it may hold a record, and they would stand there twice. */
  takeBack(id: string): string | null {
    const k = this.kept.find((x) => x.id === id);
    if (!k || k.state !== 'unsaved' || !NEEDS_CHANGE.has(k.code ?? '')) return null;
    this.keep(this.kept.filter((x) => x.id !== id));
    this.lines.delete(id);
    this.draw();
    return k.words;
  }

  /** He puts a message away that the server refused before keeping anything of it. */
  putAway(id: string): void {
    const a = this.again.get(id);
    if (a) { this.clock.cancel(a.timer); this.again.delete(id); }
    this.keep(this.kept.filter((k) => k.id !== id || k.state !== 'unsaved'));
  }

  /** He deletes a message, the whole day (`asked`: the messages he was asked about), or goes on with a day that was begun. `gone` only when the server said so; then nothing of it
   *  stays in this tab either. */
  async remove(what: { id: string } | { asked: string[] } | { finish: true }): Promise<Removed> {
    const key = 'id' in what ? what.id : 'finish' in what ? 'finish' : '';
    const same = this.removing.get(key);
    if (same) return same; // pressed twice: one deletion
    const run = (async (): Promise<Removed> => {
      let left = false;
      // What was marked then, for the day that is finished now.
      const goes = 'id' in what ? new Set([what.id]) : 'finish' in what ? new Set(this.records.filter((x) => x.deleting?.day).map((x) => x.id)) : null;
      try {
        ({ left } = await this.api.remove({ entryDay: this.day, ...('id' in what ? { exchangeId: what.id } : 'finish' in what ? { finish: true as const } : { wholeDay: true as const, asked: what.asked }) }));
      } catch (e) {
        if (e instanceof Refused && e.code === 'reload') this.set({ token: tokenRefused() });
        await this.reading; await this.read();
        // Refused before anything was done (the app's own word, with a reason), or begun, or nobody knows: a line that broke, a gateway's page.
        return e instanceof Refused ? { code: e.status === 401 ? 'signedOut' : e.code ?? 'lost', changed: e.changed ?? (!e.code && !(e.status >= 400 && e.status < 500)) } : { code: 'lost', changed: true };
      }
      const its = (x: string) => !goes || goes.has(x);
      for (const [x, a] of [...this.again]) if (its(x)) { this.clock.cancel(a.timer); this.again.delete(x); }
      for (const x of [...this.lines.keys()]) if (its(x)) this.lines.delete(x);
      for (const x of [...this.pressed]) if (its(x)) this.pressed.delete(x);
      this.records = this.records.filter((x) => !its(x.id)); this.ids = new Set([...this.ids].filter((x) => !its(x)));
      this.entries = goes ? this.entries.filter((x) => !x.xid || !goes.has(x.xid)) : [];
      if (!this.gone()) {
        if (goes) for (const x of goes) forgetDeletedDiaryWords(this.user, this.day, x); else forgetDeletedDiaryWords(this.user, this.day);
        this.keep(this.kept.filter((x) => !its(x.id)));
      } else this.draw();
      await this.reading; await this.read();
      return { gone: true, left };
    })().finally(() => { this.removing.delete(key); });
    this.removing.set(key, run);
    return run;
  }

  async stop(): Promise<void> {
    const id = this.state.live;
    if (!id) return;
    this.set({ stopFailed: false });
    try {
      if (await this.api.stop({ exchangeId: id, entryDay: this.day })) return;
      // Nothing ran there any more: the record says how it ended.
      await this.reading; await this.read();
      if (this.state.live === id && this.state.answering) this.set({ stopFailed: true });
    } catch { this.set({ stopFailed: true }); }
  }

  /** `was`: the entry as he saw it when he began. If his words there are others by now, nothing is replaced; a summary that has come meanwhile stays. */
  async edit(was: Pick<Turn, 'id' | 'words' | 'summary' | 'block'>, me: string, summary: string): Promise<'saved' | 'conflict' | 'failed' | 'unsure' | 'later'> {
    const id = was.id, e = this.entries.find((x) => x.xid === id);
    if (!e?.block || !me.trim()) return 'failed';
    if (e.block !== was.block) {
      if (e.words.trim() !== was.words.trim() || summary !== was.summary) return 'conflict';
      summary = e.summary;
    }
    try {
      const done = await this.api.edit({ xid: id, day: this.day, block: e.block, me, assistant: summary });
      await this.reading; await this.read();
      return done;
    } catch (error) {
      if (error instanceof Refused && error.code === 'reload') this.set({ token: tokenRefused() });
      if (error instanceof Refused && error.status < 500) return 'failed';
      // The line broke, or the server had trouble: it may have been written all the same. The day itself says so.
      await this.reading; await this.read();
      const now = this.entries.find((x) => x.xid === id);
      return !this.state.readFailed && now?.words.trim() === me.trim() && now.summary === summary.trim() ? 'saved' : 'unsure';
    }
  }

  /** This account signed out, or another one signed in: its outbox was emptied from outside (shared/account-device-state.ts). From then on this talk writes nothing and sends nothing. */
  gone(): boolean {
    if (this.stored && this.store.getItem(outboxKey(this.user, this.day)) === null) this.closed = true;
    return this.closed;
  }
  close(): void {
    this.closed = true;
    askBeforeLeaving(this, false);
    this.clock.cancel(this.follow);
    for (const a of this.again.values()) this.clock.cancel(a.timer);
    this.again.clear();
    this.pressed.clear();
    // Nobody looks at the answer any more, and the server goes on without this page. What is still on its way there, his words or "Try again", is not cut off: that line ends
    // once the server has it.
    for (const end of [...this.hears]) end();
  }

  private async deliver(id: string, join = false): Promise<void> {
    if (this.gone()) return;
    const kept = this.kept.find((k) => k.id === id), turn = this.state.turns.find((t) => t.id === id);
    // For an answer that is still missing: the message as it was sent. If he has corrected it since, the server asks with the words as they stand in the file now.
    const words = kept?.words ?? (this.records.find((r) => r.id === id)?.message || turn?.words);
    if (!words || this.lines.get(id)?.open) return;
    if (kept && kept.state !== 'saved' && kept.state !== 'queued') this.mark(id, 'sending', null);
    // One answer at a time: what he sends meanwhile is saved now, and the server puts it with the next one.
    if (!this.state.answering) this.set({ live: id, stopFailed: false });
    try {
      if (talkSwitch().alone && kept && !this.confirmed.has(id)) {
        const said = await this.api.words({ id, text: words, entryDay: this.day, entryTime: this.sentAt(id) });
        if (said.kind === 'saved' || said.kind === 'queued') this.confirm(id, said.kind);
        else if (said.kind === 'taken') { this.rename(id); return; }
        else { if (said.code === 'reload') this.set({ token: tokenRefused() }); this.fail(id, said.code); return; }
      }
      // Signed out while they were being saved: the answer isn't asked for with whoever is signed in by now.
      if (this.gone()) return;
      await this.answer(id, words, join);
    } finally {
      if (this.state.live === id) this.set({ live: null });
      if (this.pressed.delete(id)) void this.deliver(id);
    }
  }

  /** `join`: it is running on the server already; this only listens. */
  private async answer(id: string, words: string, join: boolean): Promise<void> {
    const recorded = this.records.find((r) => r.id === id)?.words?.state;
    /** His words are safe already; this is about the answer or the summary. */
    const known = this.confirmed.has(id) || recorded === 'saved' || recorded === 'queued' || this.entries.some((e) => e.xid === id);
    const before = this.lines.get(id)?.x ?? this.records.find((r) => r.id === id);
    const x: Exchange = { id, message: words, entryTime: this.sentAt(id), startedAt: before?.startedAt ?? this.kept.find((k) => k.id === id)?.at ?? this.clock.now().getTime(), running: true, words: known ? null : { state: 'pending', code: null },
      answer: { state: before?.answer.state === 'complete' ? 'complete' : before?.answer.state === 'waiting' ? 'waiting' : 'running', by: before?.answer.by ?? null, shortened: before?.answer.shortened ?? false, code: join && before?.answer.code === BUSY_MODEL ? BUSY_MODEL : null, reason: null }, summary: { state: 'none', text: '', edited: false, code: null }, content: join || before?.answer.state === 'complete' ? before?.content ?? '' : '' };
    const cut = new AbortController();
    const line = { x, open: true, since: this.reads };
    this.lines.set(id, line);
    const say = (patch: Partial<Exchange>) => { line.x = { ...line.x, ...patch }; this.draw(); };
    this.draw();
    let ended = false, saved = known, fresh = true, heard = join;
    let still: unknown = null;
    const quiet = () => { this.clock.cancel(still); still = this.clock.later(() => cut.abort(), saved ? QUIET_MS : WORDS_MS); };
    quiet();
    const end = () => { if (join || (saved && heard)) { this.clock.cancel(still); cut.abort(); } };
    this.hears.add(end);
    try {
      for await (const ev of this.api.answer({ exchangeId: id, entryDay: this.day, entryTime: this.sentAt(id), message: words, ...(join ? { follow: true as const } : {}) }, cut.signal)) {
        quiet();
        heard = true;
        if (this.closed && (join || saved)) { end(); return; }
        // The server took this page's token: whatever was remembered of a refusal is over, also from before a reload.
        if (tokenInDoubt()) tokenWorks();
        if (this.state.token) this.set({ token: null });
        if (ev.type === 'idle') { ended = true; this.lines.delete(id); return; } // nothing runs there any more: the day says how it ended
        if (ev.type === 'with') { ended = true; this.lines.delete(id); return; } // read together with a later one: the day says which
        if (ev.type === 'waiting') { say({ answer: { ...line.x.answer, state: 'waiting' }, running: false }); if (this.state.live === id) this.set({ live: null }); continue; }
        // It waited, and now it is the one that is answered: whoever listened is told everything from its beginning.
        if (join && line.x.answer.state === 'waiting' && ['saved', 'status', 'delta', 'answer'].includes(ev.type)) { say({ answer: { ...line.x.answer, state: 'running' }, running: true }); this.set({ live: id, stopFailed: false }); }
        if (ev.type === 'saved' && ev.part === 'words') { saved = true; quiet(); const state = ev.queued === true ? 'queued' : 'saved'; say({ words: { state, code: null } }); this.confirm(id, state); if (this.closed) { end(); return; } }
        else if (ev.type === 'words_failed') { this.lines.delete(id); this.fail(id, ev.code ?? 'lost'); ended = true; return; }
        // Busy is said again and again while the model works for somebody else; any other status, or the first word of the answer, means that it has begun.
        else if (ev.type === 'status') { if (line.x.answer.state === 'running') say({ answer: { ...line.x.answer, code: ev.code === BUSY_MODEL ? BUSY_MODEL : null } }); }
        else if (ev.type === 'delta') { say({ content: (fresh && line.x.answer.state !== 'complete' ? '' : line.x.content) + (ev.text ?? '') }); fresh = false; }
        else if (ev.type === 'answer') { say({ content: ev.text ?? '' }); fresh = false; }
        else if (ev.type === 'answered') {
          const none = !line.x.content.trim();
          say({ answer: { state: none ? 'failed' : 'complete', by: ev.by ?? null, shortened: ev.shortened === true, code: none ? 'modelFailed' : null, reason: none ? 'empty_answer' : null }, summary: { state: none ? 'none' : 'running', text: '', edited: false, code: null } });
        }
        else if (ev.type === 'answer_failed' && ev.code === 'entryGone') { ended = true; this.lines.delete(id); this.letGo(id); return; }
        // The words never got into the file, found out only now: not saved, whatever was said before. The server keeps their text and the answer for the next try.
        else if (ev.type === 'answer_failed' && ev.code === 'notSaved') { ended = true; this.lines.delete(id); this.fail(id, ev.code); return; }
        else if (ev.type === 'answer_failed') say({ answer: { ...line.x.answer, state: ev.code === 'stopped' ? 'stopped' : 'failed', code: ev.code ?? null, reason: ev.reason ?? null } });
        else if (ev.type === 'saved' && ev.part === 'summary') say({ summary: { state: 'saved', text: ev.text ?? '', edited: ev.edited === true, code: null } });
        else if (ev.type === 'summary_failed') say({ summary: { state: ev.code === 'entryGone' ? 'gone' : 'failed', text: '', edited: false, code: ev.code ?? null } });
        else if (ev.type === 'done') ended = true;
      }
    } catch (e) {
      if (e instanceof Refused) {
        // Said before anything was done: his words are where they were.
        ended = true;
        // It goes on there, whether or not this tab may listen: the record will say how it ended.
        if (join) { this.lines.delete(id); return; }
        const code = e.status === 401 ? 'signedOut' : e.status === 403 ? (e.code === 'reload' ? e.code : 'locked') : e.status === 429 || e.status === 503 ? 'busy' : e.code ?? 'refused';
        if (e.code === 'serviceTooOld' || e.code === 'off') tellTalkSwitch(e.code === 'off' ? 'off' : 'old');
        if (e.status === 409 && e.code === 'differentText') { this.lines.delete(id); this.rename(id); return; }
        if (code === 'reload') this.set({ token: tokenRefused() });
        if (saved) say({ answer: { ...line.x.answer, state: 'failed', code, reason: null } }); else { this.lines.delete(id); this.fail(id, code); }
      }
    } finally {
      this.clock.cancel(still);
      this.hears.delete(end);
      line.open = false;
      line.since = this.reads;
      if (!ended && !saved) { this.lines.delete(id); this.fail(id, typeof navigator !== 'undefined' && navigator.onLine === false ? 'offline' : 'lost'); }
      // The line broke after his words were saved: the server goes on, and its record says how. Nothing is called failed here.
      say({ running: !ended && saved });
      if (!this.closed) void Promise.resolve(this.reading).then(() => this.read());
    }
  }

  /** Whether the last words of this day are less than three hours older than `at`. */
  lastWithin(at: number): boolean {
    const last = [...this.state.turns].reverse().find((t) => t.kind === 'talk' && t.time);
    if (!last) return false;
    const age = at - new Date(`${last.added ?? this.day}T${last.time!.padStart(5, '0')}:00`).getTime();
    return age >= 0 && age < EVENING_MS;
  }

  /** The moment he pressed send, the same on every try: from this tab, from the server's record, or from the entry's own heading. */
  private sentAt(id: string): string {
    const known = this.kept.find((k) => k.id === id)?.entryTime || this.lines.get(id)?.x.entryTime || this.records.find((r) => r.id === id)?.entryTime;
    if (known) return known;
    const e = this.entries.find((x) => x.xid === id);
    return localTimestamp(e?.time ? new Date(`${e.added ?? this.day}T${e.time.padStart(5, '0')}:00`) : this.clock.now());
  }

  private later(id: string): void {
    if (this.closed) return;
    const tries = (this.again.get(id)?.tries ?? 0) + 1;
    const timer = this.clock.later(() => { const a = this.again.get(id); if (a) a.timer = null; void this.deliver(id); }, AGAIN_MS[Math.min(tries, AGAIN_MS.length) - 1]!);
    this.again.set(id, { timer, tries });
  }

  private confirm(id: string, state: 'saved' | 'queued'): void {
    this.told.set(id, this.reads);
    this.again.delete(id);
    if (state === 'saved' && !this.confirmed.has(id)) this.confirmed.set(id, this.reads);
    this.mark(id, state, null);
  }

  private fail(id: string, code: string): void {
    if (code === 'entryGone') { this.letGo(id); return; }
    this.confirmed.delete(id);
    // A moment has its end: after a few tries it is said plainly, with a button.
    if (code === 'busy' && (this.again.get(id)?.tries ?? 0) >= 3) code = 'stillBusy';
    this.mark(id, 'unsaved', code);
    if (PASSING.has(code) && this.kept.some((k) => k.id === id)) this.later(id);
  }

  /** He deleted this entry: the server never writes it again, so nothing here keeps it, sends it or asks for it. */
  private letGo(id: string): void {
    this.again.delete(id);
    this.pressed.delete(id);
    this.set({ deleted: true });
    this.keep(this.kept.filter((k) => k.id !== id));
  }

  /** This id holds other words on the server: his get an id of their own. */
  private rename(id: string): void {
    const fresh = randomSessionId().toLowerCase();
    this.keep(this.kept.map((k) => (k.id === id ? { ...k, id: fresh, state: 'sending', code: null } : k)));
    this.later(fresh);
  }

  private mark(id: string, state: Kept['state'], code: string | null): void {
    this.keep(this.kept.map((k) => (k.id === id ? { ...k, state, code } : k)));
  }

  private keep(kept: Kept[]): void {
    this.kept = kept;
    askBeforeLeaving(this, !this.closed && kept.some((k) => k.state === 'sending' || k.state === 'unsaved'));
    if (!this.gone()) {
      const key = outboxKey(this.user, this.day);
      if (kept.length) this.store.setItem(key, JSON.stringify(kept)); else this.store.removeItem(key);
      this.stored = kept.length > 0 && this.store.getItem(key) !== null;
      this.state = { ...this.state, keeps: !kept.length || (this.store.kept?.(key) ?? true) };
    }
    this.draw();
  }

  private set(patch: Partial<TalkState>): void { this.state = { ...this.state, ...patch }; this.draw(); }

  private draw(): void {
    const exchanges = new Map(this.records.map((x) => [x.id, x]));
    for (const [id, line] of this.lines) exchanges.set(id, { ...line.x, words: line.x.words ?? exchanges.get(id)?.words ?? null });
    const turns = conversation(this.entries, [...exchanges.values()], this.kept, this.whole, this.day);
    const live = this.state.live, now = live ? turns.find((t) => t.id === live) : undefined;
    this.state = { ...this.state, turns, recorded: [...this.ids], fresh: this.fresh, answering: !!now && !['complete', 'waiting', 'with'].includes(now.answerState) };
    for (const run of [...this.listeners]) run();
  }
}

/** That this tab's token was refused, a mark without any words, so that the page knows after a reload that it has been tried. */
const TOKEN_KEY = 'noevia.v2.diary-token-refused';
let refusedBefore: boolean | null = null;
const wasRefused = (): boolean => (refusedBefore ??= safeSession.get(TOKEN_KEY) !== null);
function tokenRefused(): 'reload' | 'signIn' { const before = wasRefused(); safeSession.set(TOKEN_KEY, '1'); return before ? 'signIn' : 'reload'; }
const tokenInDoubt = (): boolean => refusedBefore !== false || safeSession.get(TOKEN_KEY) !== null;
function tokenWorks(): void { refusedBefore = false; safeSession.remove(TOKEN_KEY); }

const talks = new Map<string, DiaryTalk>();
let whose = '';
export function diaryTalkOf(user: string, day: string): DiaryTalk {
  // Another account in this tab finds nothing of the one before.
  if (whose !== user) { dropTalks(); whose = user; }
  const key = `${user}:${day}`;
  let talk = talks.get(key);
  // One whose account signed out takes no words any more: the same account gets a new one after signing in.
  if (!talk || talk.gone()) { talk = new DiaryTalk(user, day); talks.set(key, talk); }
  return talk;
}
/** Nothing of a day stays in the page's memory when its account leaves. */
export function dropTalks(): void { for (const talk of talks.values()) talk.close(); talks.clear(); }
onDeviceCleared(() => { dropTalks(); tokenWorks(); });
/** For tests: as after a reload, only what the browser stores goes on. */
export function forgetTalks(): void { dropTalks(); refusedBefore = null; forgetTalkSwitch(); }

export function useDiaryTalk(user: string, day: string): { talk: DiaryTalk; state: TalkState } {
  // The page keeps the one it began with: when the session ends, his words stay in view until the page is left.
  const talk = useMemo(() => diaryTalkOf(user, day), [user, day]);
  const state = useSyncExternalStore(talk.subscribe, talk.get, talk.get);
  useEffect(() => {
    const leave = talk.watch();
    const wake = () => { if (document.visibilityState !== 'hidden') talk.wake(); };
    window.addEventListener('focus', wake); window.addEventListener('online', wake); document.addEventListener('visibilitychange', wake);
    return () => { leave(); window.removeEventListener('focus', wake); window.removeEventListener('online', wake); document.removeEventListener('visibilitychange', wake); };
  }, [talk]);
  return { talk, state };
}
