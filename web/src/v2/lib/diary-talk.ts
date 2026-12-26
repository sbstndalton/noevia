// A day of the Diary as a conversation: pure rules, no React, no network, and no entry text is logged.
// The day's file is the truth for his words and for the summary; the record of an exchange holds the whole answer; this tab holds what neither has yet.
// The one rule above all: words he has sent are on the page until the file has them, or he took them back.
import { dateInText, localTimestamp } from '../../shared/diary-data';

/** One entry of the day's text. `talk`: an exchange (`**Me:**`, `**Assistant:**`, a marker with its id). `page`: anything else he wrote on that day. */
export interface DayEntry { kind: 'talk' | 'page'; xid: string | null; time: string | null;
  /** What stands behind the time in its heading: a topic of old days. */
  topic: string;
  /** The day it was really written, when that is another one (`### 09:41 — Added December 27, 2026`). */
  added: string | null;
  words: string; summary: string;
  /** The summary stands under her label. */
  hers: boolean;
  /** Exactly what stands in the file from his label to the marker: the server compares its hash before an edit. Empty where an edit isn't offered: without an id
   *  the server can't find the entry, and one from the old days would get another label by it. */
  block: string }

const MARKER = /^\s*<!--\s*xid:([0-9a-fA-F-]+)\s*-->\s*$/;
const TIME = /^#{2,3} (\d{1,2}:\d{2})(?:\s*[—–-]\s*(.*?))?\s*$/;
const ADDED = /^Added [A-Z][a-z]+ \d{1,2}, \d{4}$/;
const ME = '**Me:**';
const HIS = ['**Assistant:**', '**Claude:**'];
/** Her own label. An older release did not escape it in his words, so an older label in the same entry goes before it, as the Diary service reads it too. */
const HERS = '**Novie:**';
/** Old days have a part of the day where new ones have the time. It is shown as it stands; no time is made up for it. */
const PART = /^### (?:Morning|Noon|Afternoon|Evening|Night)(?:\s*[—–-].*)?\s*$/i;

// A line ends for the Diary service wherever Python's splitlines() ends one, not only at a newline.
const ESCAPED_HEADING = /([\n\r\v\f\u001c-\u001e\u0085\u2028\u2029])\\(?=#{1,6}(?:[ \t\n\r\v\f\u001c-\u001e\u0085\u2028\u2029]|$))/g;
const ESCAPED_LABEL = /(^|[\n\r\v\f\u001c-\u001e\u0085\u2028\u2029])\\\*\\\*(?=(?:Me|Assistant|Claude|Novie):\*\*)/g;
/** Undoes what the Diary puts before lines that look like its own structure (services/diary/agent/corpus.py escape_entry_text). */
export function plainEntryText(text: string): string {
  return text.replace(/<\\!--(?=\s*xid)/g, '<!--').replace(ESCAPED_HEADING, '$1').replace(ESCAPED_LABEL, '$1**');
}

/** The day's text, entry by entry, in the order of the file. */
export function readDay(text: string): DayEntry[] {
  const out: DayEntry[] = [];
  let time: string | null = null, topic = '', added: string | null = null;
  let part: 'page' | 'me' | 'his' = 'page';
  let page: string[] = [], me: string[] = [], his: string[] = [], block: string[] = [], old = false, hers = false;
  const flush = (xid: string | null) => {
    const free = page.join('\n').trim();
    if (free) out.push({ kind: 'page', xid: null, time, topic, added, words: free, summary: '', hers: false, block: '' });
    // One space after the label and the empty line under his words are the file's; every other blank is his.
    const words = me.join('\n').replace(/\n$/, ''), summary = his.join('\n').trim();
    if (part !== 'page' && (words.trim() || summary || xid)) out.push({ kind: 'talk', xid, time, topic, added, words: plainEntryText(words), summary: plainEntryText(summary), hers, block: xid && !old ? block.join('\n').trim() : '' });
    page = []; me = []; his = []; block = []; part = 'page'; old = false; hers = false;
  };
  const lines = text.split('\n');
  /** Any heading with his label right under it is one of the file's own (his own headings are escaped in there). */
  const heads = (i: number): boolean => { for (let j = i + 1; j < lines.length; j++) if (lines[j]!.trim()) return lines[j]!.startsWith(ME); return false; };
  /** Whether an older label follows in the same entry. */
  const older = (i: number): boolean => { for (let j = i + 1; j < lines.length && !MARKER.test(lines[j]!) && !lines[j]!.startsWith(ME); j++) if (HIS.some((l) => lines[j]!.startsWith(l))) return true; return false; };
  for (const [i, raw] of lines.entries()) {
    const line = raw.endsWith('\r') ? raw.slice(0, -1) : raw;
    const marker = MARKER.exec(line);
    if (marker) { flush(marker[1]!.toLowerCase()); continue; }
    const head = TIME.exec(line);
    if (head) { flush(null); time = head[1]!; topic = head[2] ?? ''; added = ADDED.test(topic) ? dateInText(topic) : null; if (added) topic = ''; continue; }
    if (PART.test(line) || (/^### \S/.test(line) && heads(i))) { flush(null); time = null; added = null; topic = line.slice(4).trim(); continue; }
    if (/^#{1,2} /.test(line) && dateInText(line)) { flush(null); time = null; topic = ''; added = null; continue; }
    if (line.startsWith(ME)) { flush(null); part = 'me'; me.push(line.slice(ME.length).replace(/^[ \t]/, '')); block.push(raw); continue; }
    if (part !== 'page') block.push(raw);
    const label = part === 'me' ? HIS.find((l) => line.startsWith(l)) ?? (line.startsWith(HERS) && !older(i) ? HERS : undefined) : undefined;
    if (label) { part = 'his'; old = label === '**Claude:**'; hers = label === HERS; his.push(line.slice(label.length).trimStart()); continue; }
    (part === 'me' ? me : part === 'his' ? his : page).push(line);
  }
  flush(null);
  return out;
}

/** The model works for somebody else. On an answer that is running: it waits for the model. On one that failed: it waited for as long as the server does. */
export const BUSY_MODEL = 'busyModel';
export type WordsState = 'sending' | 'saved' | 'queued' | 'unsaved';
/** `partial`: what is left of an answer from before his words were saved first; nobody can say how it ended, and it can't be asked again. */
/** `waiting`: nothing is written now and nobody has to watch: she sleeps, is locked, or asks for his OK; the record says why. */
export type AnswerState = 'none' | 'running' | 'waiting' | 'complete' | 'failed' | 'stopped' | 'partial';
export type SummaryState = 'none' | 'running' | 'saved' | 'failed' | 'gone';
/** Whose answer it is: the home model's or hers. */
export type Who = 'home' | 'novie';
/** What she asks to run. Command and reason are foreign text: plain text only. */
export interface Card { run: string; request: string; generation: number; command: string; reason: string; choices: ('once' | 'deny')[]; expires: string }
export type Outcome = 'once' | 'deny' | 'expired' | 'stopped';
const OUTCOMES: readonly Outcome[] = ['once', 'deny', 'expired', 'stopped'];

/** One message of his and what came of it. */
export interface Turn {
  id: string;
  /** `page`: written into the day's page, not said in the conversation: nobody answered it. */
  kind: 'talk' | 'page';
  time: string | null;
  topic: string;
  /** The day it was really written, when it isn't the day it stands in. */
  added: string | null;
  words: string;
  wordsState: WordsState;
  wordsCode: string | null;
  answer: string;
  answerState: AnswerState;
  answerCode: string | null;
  answerReason: string | null;
  shortened: boolean;
  /** Who answered, only as the server says it. */
  by: string | null;
  /** Who was asked. */
  who: Who;
  /** Until when it waits, as the server says it. */
  until: string | null;
  /** Her open question, and what became of the last one. */
  card: Card | null;
  outcome: Outcome | null;
  summary: string;
  summaryState: SummaryState;
  edited: boolean;
  /** Its record is from before: the server takes no request for it. */
  old: boolean;
  /** There is a record of it, or a line that is open now. */
  recorded: boolean;
  /** The entry as it stands in the file; empty while it isn't there, and then it can't be changed. */
  block: string;
}

/** What is known of an exchange beside the file: from its record, or from the line that is open now. */
export interface Exchange {
  id: string;
  message: string;
  /** The moment he pressed send, in his own time; the same on every try. */
  entryTime: string;
  startedAt: number;
  running: boolean;
  who: Who;
  card: Card | null;
  outcome: Outcome | null;
  /** null: a record from before his words were saved first; it says nothing about them. */
  words: { state: 'pending' | 'saved' | 'queued' | 'failed'; code: string | null } | null;
  answer: { state: AnswerState; by: string | null; shortened: boolean; code: string | null; reason: string | null; until?: string | null };
  summary: { state: SummaryState; text: string; edited: boolean; code: string | null };
  content: string;
}

/** A message of his that this tab still keeps. */
export interface Kept { id: string; day: string; words: string; at: number;
  /** The moment he pressed send, in his own time. Taken once, sent the same on every try. */
  entryTime: string; state: WordsState; code: string | null;
  /** Whom he asked with it. */
  who?: Who }

const text = (v: unknown): string => (typeof v === 'string' ? v : '');
const word = (v: unknown): string | null => (typeof v === 'string' && /^[a-z0-9_]{1,40}$/i.test(v) ? v : null);
const oneOf = <T extends string>(v: unknown, all: readonly T[], other: T): T => (all.includes(v as T) ? v as T : other);
const obj = (v: unknown): Record<string, unknown> => (v && typeof v === 'object' ? v as Record<string, unknown> : {});

const when = (v: unknown): string | null => (typeof v === 'string' && !Number.isNaN(Date.parse(v)) ? v : null);
/** Her question, only when it is whole: half a question must never stand over a button that allows something. */
export function readCard(raw: unknown): Card | null {
  const c = obj(raw), choices = Array.isArray(c.choices) ? c.choices.filter((x): x is 'once' | 'deny' => x === 'once' || x === 'deny') : [];
  return typeof c.run === 'string' && typeof c.request === 'string' && Number.isInteger(c.generation) && typeof c.command === 'string' && typeof c.reason === 'string' && when(c.expires)
    ? { run: c.run, request: c.request, generation: c.generation as number, command: c.command, reason: c.reason, choices, expires: c.expires as string } : null;
}
export const readOutcome = (v: unknown): Outcome | null => (OUTCOMES.includes(v as Outcome) ? v as Outcome : null);
/** A record as the server lists it, or null when it is none of a conversation. A part still under way in a record nothing runs for was interrupted. */
export function readExchange(raw: unknown): Exchange | null {
  const r = obj(raw);
  const id = text(r.id).toLowerCase();
  if (!id || (r.kind !== undefined && r.kind !== 'capture')) return null;
  const running = r.state === 'running', waits = r.state === 'waiting', content = text(r.content), outcome = readOutcome(obj(r.approval).result);
  const base = { who: r.by === 'novie' ? 'novie' as const : 'home' as const, card: outcome || !(running || waits) ? null : readCard(r.approval), outcome, id, message: text(r.message), entryTime: text(r.entryTime), startedAt: typeof r.startedAt === 'number' ? r.startedAt : 0, running, content };
  if (r.save !== 'words-first') {
    return { ...base, words: null, answer: { state: running ? 'running' : content.trim() && r.state === 'complete' ? 'complete' : content.trim() ? 'partial' : 'none', by: null, shortened: false, code: null, reason: null },
      summary: { state: 'none', text: '', edited: false, code: null } };
  }
  const w = obj(r.words), a = obj(r.answer), s = obj(r.summary);
  let words = oneOf(w.state, ['pending', 'saved', 'queued', 'failed'] as const, 'pending');
  let answer = oneOf(a.state, ['none', 'running', 'waiting', 'complete', 'failed', 'stopped'] as const, 'none');
  let summary = oneOf(s.state, ['none', 'running', 'saved', 'failed', 'gone'] as const, 'none');
  let wCode = word(w.code), aCode = word(a.code), sCode = word(s.code);
  // Hers can wait for days; the server goes on with it by itself.
  if (s.state === 'waiting') summary = 'failed';
  if (!running && !waits) {
    if (words === 'pending') { words = 'failed'; wCode = 'interrupted'; }
    if (answer === 'running') { answer = 'failed'; aCode = 'interrupted'; }
    if (summary === 'running') { summary = 'failed'; sCode = 'interrupted'; }
    // Every whole answer gets one: the server makes up for it by itself.
    if (summary === 'none' && answer === 'complete') summary = 'failed';
  }
  // An answer without a word is none, whatever it is called.
  if (answer === 'complete' && !content.trim()) { answer = 'failed'; aCode = aCode ?? 'modelFailed'; }
  return { ...base, words: { state: words, code: wCode }, answer: { state: answer, by: word(a.by), shortened: a.shortened === true, code: aCode, reason: word(a.reason), until: when(a.until) },
    summary: { state: summary, text: text(s.text), edited: s.edited === true, code: sCode } };
}

const blank = (id: string, kind: Turn['kind'], time: string | null, words: string): Turn => ({ id, kind, time, topic: '', added: null, words, wordsState: 'saved', wordsCode: null, answer: '', answerState: 'none', answerCode: null, answerReason: null,
  shortened: false, by: null, who: 'home', until: null, card: null, outcome: null, summary: '', summaryState: 'none', edited: false, old: false, recorded: false, block: '' });

function withExchange(turn: Turn, x: Exchange | undefined): Turn {
  if (!x) return turn;
  const answered = x.answer.state;
  return { ...turn, old: x.words === null, recorded: true, answer: x.content, answerState: answered === 'none' && x.running ? 'running' : answered, answerCode: x.answer.code, answerReason: x.answer.reason, shortened: x.answer.shortened, by: x.answer.by, who: x.who, until: x.answer.until ?? null, card: x.card, outcome: x.outcome,
    summary: turn.summary || x.summary.text, summaryState: turn.summary ? 'saved' : x.summary.state === 'saved' ? 'none' : x.summary.state, edited: x.summary.edited };
}

/** The time of day he pressed send, and the day when it isn't the one the words stand in. */
function sent(entryTime: string, at: number, day: string): Pick<Turn, 'time' | 'added'> {
  const told = /^(\d{4}-\d{2}-\d{2})T(\d{2}:\d{2})/.exec(entryTime) ?? (at > 0 ? /^(\d{4}-\d{2}-\d{2})T(\d{2}:\d{2})/.exec(localTimestamp(new Date(at))) : null);
  return { time: told?.[2] ?? null, added: told && told[1] !== day ? told[1]! : null };
}
const same = (a: string, b: string): boolean => a.replace(/\r\n/g, '\n').trim() === b.replace(/\r\n/g, '\n').trim();

/**
 * The day as he sees it. `entries` from the file in its order, then what the file doesn't have: words that wait on the server or in this tab.
 * `whole`: file and records were both read. Only then may an entry that the server calls saved, and the file doesn't have, count as deleted by him;
 * and never one that this tab still keeps.
 */
export function conversation(entries: readonly DayEntry[], exchanges: readonly Exchange[], kept: readonly Kept[], whole: boolean, day: string): Turn[] {
  const byId = new Map(exchanges.map((x) => [x.id, x]));
  const turns: Turn[] = [];
  const shown = new Set<string>();
  entries.forEach((e, i) => {
    const id = e.xid ?? `entry-${i}`;
    if (shown.has(id)) return;
    shown.add(id);
    const x = e.xid ? byId.get(e.xid) : undefined;
    const turn: Turn = { ...blank(id, e.kind, e.time, x && same(plainEntryText(x.message), e.words) ? x.message : e.words), topic: e.topic, added: e.added === day ? null : e.added, by: e.hers ? 'novie' : null, who: e.hers ? 'novie' : 'home', summary: e.summary, summaryState: e.summary ? 'saved' : 'none', block: e.block };
    turns.push(withExchange(turn, x));
  });
  const waiting: { at: number; turn: Turn }[] = [];
  for (const k of kept) {
    if (shown.has(k.id)) continue;
    shown.add(k.id);
    // What the server's record knows for certain counts more than what this tab last heard.
    const x = byId.get(k.id), sure = x?.words?.state === 'saved' || x?.words?.state === 'queued' ? x.words.state : null;
    waiting.push({ at: k.at, turn: withExchange({ ...blank(k.id, 'talk', null, k.words), ...sent(k.entryTime, k.at, day), who: k.who ?? 'home', wordsState: sure ?? k.state, wordsCode: sure ? null : k.code }, x) });
  }
  for (const x of exchanges) {
    if (shown.has(x.id) || !x.message.trim()) continue;
    // A record from before says nothing about the file. What is not in the file wasn't saved then; it is shown as what it is.
    if (x.words === null) continue;
    if (x.words.state === 'saved' && whole) continue; // he deleted it
    shown.add(x.id);
    const state: WordsState = x.words.state === 'saved' ? 'saved' : x.words.state === 'queued' ? 'queued' : x.words.state === 'failed' ? 'unsaved' : 'sending';
    waiting.push({ at: x.startedAt, turn: withExchange({ ...blank(x.id, 'talk', null, x.message), ...sent(x.entryTime, x.startedAt, day), wordsState: state, wordsCode: x.words.code }, x) });
  }
  return [...turns, ...waiting.sort((a, b) => a.at - b.at).map((w) => w.turn)];
}
