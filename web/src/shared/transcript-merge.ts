import type { HistoryEntry, ReplyVariant, TurnBranch } from './types';

const same = (a: HistoryEntry, b: HistoryEntry) => a.role === b.role && a.content === b.content;

/** #1616: the chat that followed a version of a turn, compared by role and text. */
function sameTail(a: readonly HistoryEntry[], b: readonly HistoryEntry[]): boolean {
  return a.length === b.length && a.every((e, i) => same(e, b[i]));
}
function tailPrefix(shorter: readonly HistoryEntry[], longer: readonly HistoryEntry[]): boolean {
  return shorter.length <= longer.length && shorter.every((e, i) => same(e, longer[i]));
}
/** Two stored versions of a turn are one version when the text is equal and one chat is the start of the other
 *  (a tab that only went on chatting). `exact` asks for the same chat. Edit & re-run with unchanged text makes
 *  two versions with the same text and different chats; those are different versions. */
export function sameBranch(a: TurnBranch, b: TurnBranch, exact = false): boolean {
  if (a.content !== b.content) return false;
  const x = a.tail ?? [];
  const y = b.tail ?? [];
  return exact ? sameTail(x, y) : tailPrefix(x, y) || tailPrefix(y, x);
}

/** #1517: two copies of one turn each hold the answers or versions that tab made (Regenerate, Edit & re-run).
 *  The union keeps `first`'s order, so its `answer`/`branch` pointer still points at the same one, then adds
 *  what only `second` has. Answers are told apart by their text. Versions (`versions`, #1616) by the text of the
 *  turn and the chat after it: the same text with a chat that continues the other is one version (the longer
 *  chat is kept, in the place of the shorter), the same text with a different chat is another version. */
export function unionVariants<T extends { content: string }>(first: readonly T[] | undefined, second: readonly T[] | undefined, versions = false): T[] | undefined {
  if (first === undefined && second === undefined) return undefined;
  const out = [...(first ?? [])];
  if (!versions) {
    const seen = new Set(out.map((v) => v.content));
    for (const v of second ?? []) if (!seen.has(v.content)) { seen.add(v.content); out.push(v); }
    return out;
  }
  const taken = new Set<number>();
  const asBranch = (v: T) => v as unknown as TurnBranch;
  for (const v of second ?? []) {
    const find = (exact: boolean) => out.findIndex((o, i) => !taken.has(i) && sameBranch(asBranch(o), asBranch(v), exact));
    let i = find(true);
    if (i < 0) i = find(false);
    if (i < 0) { out.push(v); taken.add(out.length - 1); continue; }
    taken.add(i);
    if ((asBranch(v).tail ?? []).length > (asBranch(out[i]).tail ?? []).length) out[i] = v;
  }
  return out;
}

/** #1784: a reply core kept for a client that went away (chat-interrupted-turn.cjs). */
function serverKept(e: HistoryEntry): boolean {
  return e.role === 'assistant' && e.interrupted === true;
}

/** #1784 review: a reply this tab settled itself: the person stopped it, or it finished cleanly. A failed reply
 *  (`error`, App.tsx failedReply) or the bare record of changes a failed or cut-off reply saved (no text, a
 *  `stopped` pause: applied-writes.ts appliedRecord) is not. */
function settledHere(e: HistoryEntry): boolean {
  if (e.role !== 'assistant' || serverKept(e)) return false;
  if (e.stopped === true) return true;
  if ((e as { error?: unknown }).error || e.failure) return false;
  return !(e.paused?.reason === 'stopped' && !e.content.trim());
}

/** A saved reply as one stored answer of its turn (the same fields as answerOf in transcript-variants.ts). */
function answerFrom(e: HistoryEntry): ReplyVariant {
  const v = {
    content: e.content, reasoning: e.reasoning, reasoningMs: e.reasoningMs, toolCalls: e.toolCalls, stats: e.stats, warning: e.warning, senderLabel: e.model,
    routingDecision: e.routingDecision, routeFallbacks: e.routeFallbacks, sources: e.sources, stopped: e.stopped, ui: e.ui,
  };
  return Object.fromEntries(Object.entries(v).filter(([, value]) => value !== undefined)) as unknown as ReplyVariant;
}

/** Of two copies' replies to the same turn, the one that is shown. */
function shownReply(theirs: HistoryEntry, ours: HistoryEntry): HistoryEntry {
  // #1784: the server keeps a reply whose client went away as `interrupted` (core #679). When this tab
  // settled the same reply itself, by the person's Stop or by finishing cleanly, its own copy is the answer:
  // the server's copy can hold text the engine produced after Stop that was never shown, and would replace
  // the quiet Stopped note with the interrupted one. A copy cut short by a dropped connection (an error, or
  // only the record of saved changes) is not settled: the longer copy still wins.
  // #2116: a reply that failed is only the record of the failure and any text it had streamed in. When exactly one copy
  // failed, the other one is the answer, however long the failed copy's partial text is.
  if (!!theirs.failure !== !!ours.failure) return theirs.failure ? ours : theirs;
  if (serverKept(theirs) && settledHere(ours)) return ours;
  return theirs.content.length > ours.content.length ? theirs : ours;
}

// ── Two copies of one chat (#4581, #4638, #4639) ──
//
// A chat is read as turns: a message of the person and the reply to it. A turn is known by the mark of its message, never by its place or its
// text, so the same turn of two copies becomes one and a second "ok" stays a second one. What differs inside a turn is kept in it: other
// answers as answers, other versions (Edit & re-run) as versions, each with the chat that followed it. Merging a copy that is in already changes nothing.

type Marked = { content: string; mid?: string; at?: number };
interface Turn { user?: HistoryEntry; replies: HistoryEntry[] }
/** One version of a turn: `tail` is all that followed it. */
type Version = TurnBranch;

/** The mark of a message whose turn has none and that was sent before messages had a time: only its text tells which one it is. */
export const UNDATED = 'undated';
/** The mark of a message, or undefined. A message saved before marks existed is known by the time it was sent. */
export function markOf(e: Marked): string | undefined {
  if (e.mid) return e.mid === UNDATED ? undefined : e.mid;
  return e.at ? `t${e.at}` : undefined;
}
/** The mark a message keeps when it is sent again (Regenerate, Retry), since that gives it a new time. */
export const keptMark = (e: Marked): string => markOf(e) ?? UNDATED;

function sameMessage(a: Marked, b: Marked): boolean {
  const x = markOf(a), y = markOf(b);
  if (x === undefined || y === undefined) return x === y && a.content === b.content;
  // A page from before marks saves a message without its mark; the time and the text are still there.
  return x === y || (!(a.mid && b.mid) && !!a.at && a.at === b.at && a.content === b.content);
}

function turnsOf(list: readonly HistoryEntry[]): Turn[] {
  const turns: Turn[] = [];
  for (const e of list) {
    if (e.role === 'user') turns.push({ user: e, replies: [] });
    else if (turns.length) turns[turns.length - 1].replies.push(e);
    else turns.push({ replies: [e] });
  }
  return turns;
}
const entriesOf = (turns: readonly Turn[]): HistoryEntry[] => turns.flatMap((t) => (t.user ? [t.user, ...t.replies] : t.replies));

/** The versions of a turn; the one shown is followed by `rest`, whatever its stored copy says. */
function versionsOf(user: HistoryEntry, rest: HistoryEntry[]): { list: Version[]; live: number } {
  const shown: Version = {
    content: user.content, ...(user.skill ? { skill: user.skill } : {}), ...(Array.isArray(user.files) && user.files.length ? { files: user.files as string[] } : {}), ...(user.answers !== undefined ? { answers: user.answers, answer: user.answer ?? 0 } : {}),
    ...(user.mid ? { mid: user.mid } : {}), ...(user.at ? { at: user.at } : {}), tail: rest,
  };
  if (user.branches === undefined) return { list: [shown], live: 0 };
  const live = user.branch ?? 0;
  const list = [...user.branches] as Version[];
  list[live] = shown;
  return { list: list.filter(Boolean), live: list.slice(0, live).filter(Boolean).length };
}

/** A version as a chat of its own: its question, then what followed. */
function chatOf({ tail, ...message }: Version): Turn[] {
  return turnsOf([{ role: 'user', ...message }, ...(tail ?? [])]);
}
/** A version whose chat was merged: `chat` starts with its question. */
function withChat(v: Version, [asked, ...rest]: Turn[]): Version {
  const { answers, answer } = asked.user!;
  return { ...v, ...(answers !== undefined ? { answers, answer } : {}), tail: synced(entriesOf([{ replies: asked.replies }, ...rest])) };
}

function sameTurn(a: Turn, b: Turn): boolean {
  if (!a.user || !b.user) return false;
  if (sameMessage(a.user, b.user)) return true;
  if (!a.user.branches && !b.user.branches) return false;
  const x = versionsOf(a.user, []).list, y = versionsOf(b.user, []).list;
  return x.some((v) => y.some((w) => sameMessage(v, w)));
}

/** Versions without a mark are told apart by the text and the reply that followed (the same text edited in twice makes two, #1616). */
function sameVersion(a: Version, b: Version): boolean {
  if (!sameMessage(a, b)) return false;
  if (markOf(a) !== undefined) return true;
  const x = (a.tail ?? []).slice(0, 1).filter((e) => e.role === 'assistant'), y = (b.tail ?? []).slice(0, 1).filter((e) => e.role === 'assistant');
  // The reply may have been answered anew or switched since: then it is among the other one's answers.
  const among = (e: HistoryEntry, v: Version) => !!v.answers?.some((k) => k?.content === e.content);
  const shared = !!a.answers?.some((v) => !!v?.content && b.answers?.some((k) => k?.content === v.content));
  return shared || !x.length || !y.length || same(x[0], y[0]) || among(x[0], b) || among(y[0], a);
}

function lastWhere<T>(list: readonly T[], test: (item: T) => boolean): number {
  let i = list.length - 1;
  while (i >= 0 && !test(list[i])) i--;
  return i;
}

const COMPARE_MAX = 4_000_000;
/** Which turn of `theirs` each turn of `ours` is; -1 for none. Marks decide. Turns without one (sent before December 14) are compared by text,
 *  in their order. Past COMPARE_MAX comparisons those that don't line up are kept from both copies. */
function matchTurns(theirs: Turn[], ours: Turn[]): number[] {
  const found = ours.map(() => -1);
  const byMark = new Map<string, number>();
  theirs.forEach((t, i) => { if (t.user) for (const v of versionsOf(t.user, []).list) { const m = markOf(v); if (m && !byMark.has(m)) byMark.set(m, i); } });
  const byTime = new Map<number, number>();
  theirs.forEach((t, i) => { if (t.user?.at && !byTime.has(t.user.at)) byTime.set(t.user.at, i); });
  let last = -1;
  ours.forEach((o, i) => {
    if (!o.user) return;
    let hit = -1;
    for (const v of versionsOf(o.user, []).list) { const m = markOf(v); if (m && byMark.has(m)) { hit = byMark.get(m)!; break; } }
    if (hit < 0 && o.user.at) { const at = byTime.get(o.user.at) ?? -1; if (at >= 0 && sameTurn(theirs[at], o)) hit = at; }
    if (hit > last) { found[i] = hit; last = hit; }
  });
  const plain = (list: Turn[]) => list.map((t, i) => ({ t, i })).filter(({ t }) => t.user && versionsOf(t.user, []).list.some((v) => markOf(v) === undefined));
  const free = new Set(found);
  const x = plain(theirs).filter(({ i }) => !free.has(i)), y = plain(ours).filter(({ i }) => found[i] < 0);
  // The ends first, since an archived chat loses its start only; then the starts; in between the longest run of turns in the same order.
  const pair = (m: number, n: number) => sameTurn(x[m].t, y[n].t);
  let m1 = x.length, n1 = y.length, m0 = 0, n0 = 0;
  while (m1 > 0 && n1 > 0 && pair(m1 - 1, n1 - 1)) found[y[--n1].i] = x[--m1].i;
  while (m0 < m1 && n0 < n1 && pair(m0, n0)) found[y[n0++].i] = x[m0++].i;
  const rows = m1 - m0, cols = n1 - n0;
  if (rows > 0 && cols > 0 && rows * cols <= COMPARE_MAX) {
    const run = Array.from({ length: rows + 1 }, () => new Uint32Array(cols + 1));
    for (let r = 1; r <= rows; r++) for (let c = 1; c <= cols; c++) run[r][c] = pair(m0 + r - 1, n0 + c - 1) ? run[r - 1][c - 1] + 1 : Math.max(run[r - 1][c], run[r][c - 1]);
    for (let r = rows, c = cols; r > 0 && c > 0;) {
      if (pair(m0 + r - 1, n0 + c - 1) && run[r][c] === run[r - 1][c - 1] + 1) { found[y[n0 + --c].i] = x[m0 + --r].i; } else if (run[r - 1][c] >= run[r][c - 1]) r -= 1; else c -= 1;
    }
  }
  // The archiving can part a question from its reply: that copy then starts with the reply, which stands before the first turn both have.
  if (theirs[0] && !theirs[0].user) {
    const next = found.indexOf(1);
    const at = next >= 0 ? next - 1 : lastWhere(ours, (o) => holds(o, theirs[0].replies));
    if (at >= 0 && found[at] < 0 && holds(ours[at], theirs[0].replies)) found[at] = 0;
  }
  if (ours[0] && !ours[0].user && found[0] < 0) {
    const next = found.length > 1 ? found[1] : -1;
    const at = next >= 0 ? next - 1 : lastWhere(theirs, (t) => holds(t, ours[0].replies));
    if (at >= 0 && !found.includes(at) && holds(theirs[at], ours[0].replies)) found[0] = at;
  }
  // Keep the order of both copies.
  let top = -1;
  return found.map((f) => { if (f < 0) return f; if (f <= top) return -1; top = f; return f; });
}
/** The turn has these replies, shown or among its answers. */
const holds = (turn: Turn, replies: HistoryEntry[]): boolean => replies.length > 0 && replies.every((e) => textsOf(turn.user && { ...turn.user, branches: undefined }, turn.replies).includes(e.content));

/** The turn is being answered (again): its message is there without a reply, and it was sent later than the other copy's or waits for a new answer. */
function awaited(turn: Turn, other: Turn): boolean {
  const u = turn.user;
  if (!u || turn.replies.length) return false;
  return (u.answers !== undefined && (u.answer ?? 0) >= u.answers.length) || (u.at ?? 0) > (other.user?.at ?? 0);
}

/** One turn out of both copies' replies and answers. `last`: nothing follows it in either copy. */
function mergeReplies(theirs: Turn, ours: Turn, user: HistoryEntry, last: boolean, live?: HistoryEntry): Turn {
  // The order stays as it is when one copy has all of the other's.
  const all = unionVariants(ours.user?.answers, theirs.user?.answers) ?? [];
  const kept: ReplyVariant[] = [...(all.length === (ours.user?.answers?.length ?? 0) ? all : unionVariants(theirs.user?.answers, ours.user?.answers)!)];
  const has = (list: ReplyVariant[] | undefined, e: HistoryEntry) => !!list?.some((v) => v?.content === e.content);
  const t = theirs.replies[theirs.replies.length - 1], o = ours.replies[ours.replies.length - 1];
  const versioned = theirs.user?.answers !== undefined || ours.user?.answers !== undefined;
  // One sending of a message makes one reply, so two copies of it are that reply, one of them cut short or still without its end.
  // Only a shorter start of the other one is told apart as such; two different texts are both kept.
  const partly = !!t && !!o && (t.content.startsWith(o.content) || o.content.startsWith(t.content));
  const oneRun = partly && !!theirs.user?.at && theirs.user.at === ours.user?.at && !has(theirs.user.answers, o) && !has(ours.user.answers, t);
  const cut = (e: HistoryEntry, by: HistoryEntry) => !!e.failure || !e.content.trim() || ((serverKept(e) || serverKept(by)) && (e.content.startsWith(by.content) || by.content.startsWith(e.content)));
  let shown: HistoryEntry | undefined;
  let left: HistoryEntry | undefined;
  if (t && o) {
    if (o === live) shown = o;
    else if (same(t, o) || oneRun || cut(t, o) || cut(o, t)) shown = has(ours.user?.answers, t) && !has(theirs.user?.answers, o) ? o : shownReply(t, o);
    else shown = versioned ? o : shownReply(t, o);
    left = shown === o ? t : o;
    if (oneRun || same(t, o)) { const n = left === shown ? -1 : kept.findIndex((v) => v?.content === left!.content); if (n >= 0 && left.content !== shown.content) kept.splice(n, 1); left = undefined; }
  } else if (t) { if (awaited(ours, theirs)) left = t; else shown = t; }
  else if (o) { if (last && awaited(theirs, ours) && o !== live) left = o; else shown = o; }
  const extra = [...theirs.replies.slice(0, -1), ...ours.replies.slice(0, -1)].filter((e) => !(shown && same(e, shown)));
  const worth = (e: HistoryEntry) => !!e.content.trim() && !e.failure && !(shown && e !== shown && cut(e, shown)) && !(!shown && (e.stopped || serverKept(e)));
  const others = [...(left ? [left] : []), ...extra].filter((e) => worth(e) && !has(kept, e));
  if (!versioned && !others.length) return { user, replies: shown ? [shown] : [] };
  if (!versioned && shown && worth(shown) && !has(kept, shown)) kept.push(answerFrom(shown));
  for (const e of others) if (!has(kept, e)) kept.push(answerFrom(e));
  // `answer` names the answer shown (#4639): the next save writes what is shown into that place.
  let place = shown?.content.trim() ? kept.findIndex((v) => v?.content === shown!.content) : -1;
  const mine = ours.user?.answers?.[ours.user.answer ?? 0];
  if (place >= 0 && mine && shown === o && mine.content === shown.content) { const at = kept.lastIndexOf(mine); if (at >= 0) place = at; }
  if (place < 0 && shown && worth(shown) && shown !== live) { kept.push(answerFrom(shown)); place = kept.length - 1; }
  const answer = place >= 0 ? place : kept.length;
  const asBefore = user.answer === answer && user.answers?.length === kept.length && kept.every((v, n) => v === user.answers![n] || (!!v && v.content === user.answers![n]?.content));
  return { user: asBefore ? user : { ...user, answers: kept, answer }, replies: shown ? [shown] : [] };
}

/** All that a turn holds in words: its replies, answers and versions. */
export const textsOf = (user: HistoryEntry | undefined, replies: readonly HistoryEntry[]): string[] =>
  [...replies.map((e) => e.content), ...(user?.answers ?? []).map((v) => v?.content ?? ''), ...(user?.branches ?? []).map((v) => v?.content ?? '')].filter(Boolean);

/** `gone`: the turn is in the chat's archive, with every one of these texts of it. Such turns are left out at the start.
 *  `live`: the reply still being written; it is the one shown. */
export interface MergeOptions { gone?: (message: HistoryEntry, texts: string[]) => boolean; live?: HistoryEntry }

/** After an archiving one copy can start in the middle of the other's: with a turn that the other holds only in an earlier version of a question that is
 *  archived by now. Where that is: the turn and its version. */
function insideVersion(start: Turn | undefined, list: Turn[]): { turn: number; version: number } | null {
  if (!start) return null;
  const isStart = (t: Turn) => (start.user ? sameTurn(t, start) : holds(t, start.replies));
  for (let turn = 0; turn < list.length; turn++) {
    const u = list[turn].user;
    if (!u?.branches) continue;
    const { list: versions, live } = versionsOf(u, []);
    const version = versions.findIndex((v, n) => n !== live && chatOf(v).some((t) => isStart(t) || insideVersion(start, [t]) !== null));
    if (version >= 0) return { turn, version };
  }
  return null;
}

/** `list` with one version's chat put through `merge`; `show` makes that version the one shown. */
function withinVersion(list: Turn[], at: { turn: number; version: number }, merge: (chat: Turn[]) => Turn[], show: boolean): Turn[] {
  const { user, replies } = list[at.turn];
  const versions = versionsOf(user!, entriesOf([{ replies }, ...list.slice(at.turn + 1)]));
  const v = withChat(versions.list[at.version], merge(chatOf(versions.list[at.version])));
  const next = versions.list.map((w, n) => (n === at.version ? v : w));
  if (!show) return list.map((t, n) => (n === at.turn ? { ...t, user: { ...user!, branches: next, branch: versions.live } } : t));
  const [shown, ...rest] = chatOf(v);
  return [...list.slice(0, at.turn), { ...shown, user: { ...shown.user!, branches: next, branch: at.version } }, ...rest];
}

/** A message sent again has a new time. The later one stays: by it the server knows which message a reply it keeps belongs to. */
const lastSent = (a: HistoryEntry, b: HistoryEntry): { at?: number } => { const at = Math.max(a.at ?? 0, b.at ?? 0); return at ? { at } : {}; };

/** The turn is in the archive as it is here. One that is being answered anew is not. */
function isGone(turn: Turn, opts: MergeOptions): boolean {
  const u = turn.user;
  if (!u || !opts.gone || (u.answers !== undefined && (u.answer ?? 0) >= u.answers.length) || turn.replies.some((e) => e === opts.live)) return false;
  return opts.gone(u, textsOf(u, turn.replies));
}

function mergeTurns(theirs: Turn[], ours: Turn[], opts: MergeOptions): Turn[] {
  const match = matchTurns(theirs, ours);
  if (match.every((m) => m < 0)) {
    const inside = { live: opts.live }; // the chat inside a version is whole, whatever is archived
    const inOurs = insideVersion(theirs[0], ours);
    if (inOurs) {
      const kept = ours.filter((o, i) => i >= inOurs.turn || !isGone(o, opts));
      return withinVersion(kept, { ...inOurs, turn: inOurs.turn - (ours.length - kept.length) }, (chat) => mergeTurns(theirs, chat, inside), false);
    }
    const inTheirs = insideVersion(ours[0], theirs);
    if (inTheirs) return withinVersion(theirs, inTheirs, (chat) => mergeTurns(chat, ours, inside), true);
  }
  const out: Turn[] = [];
  const first = match.findIndex((m) => m >= 0), lastMatch = lastWhere(match, (m) => m >= 0);
  let t = 0;
  for (let i = 0; i < ours.length; i++) {
    const m = match[i];
    if (m < 0) {
      if (theirs.length && (first < 0 || i < first) && opts.gone && (ours[i].user ? isGone(ours[i], opts) : first >= 0)) continue;
      // The other device's new turns come first, then ours.
      if (first >= 0 && i > lastMatch) { while (t < theirs.length) out.push(theirs[t++]); }
      out.push(ours[i]);
      continue;
    }
    while (t < m) out.push(theirs[t++]);
    t = m + 1;
    const a = theirs[m], b = ours[i];
    if (!a.user || !b.user) {
      // A question that is archived stays there, unless it was answered anew here.
      const asked = isGone(b, opts) ? undefined : b.user;
      out.push(asked ? mergeReplies({ user: { role: 'user', content: asked.content, at: asked.at }, replies: a.replies }, b, asked, m === theirs.length - 1 && i === ours.length - 1, opts.live) : a);
      continue;
    }
    const last = m === theirs.length - 1 && i === ours.length - 1;
    if (!a.user.branches && !b.user.branches) {
      const adds = Object.keys(a.user).some((k) => !(k in b.user!)) || (a.user.at ?? 0) > (b.user.at ?? 0);
      out.push(mergeReplies(a, b, adds ? { ...a.user, ...b.user, ...lastSent(a.user, b.user) } : b.user, last, opts.live));
      continue;
    }
    const restA = theirs.slice(m + 1), restB = ours.slice(i + 1);
    const x = versionsOf(a.user, entriesOf([{ replies: a.replies }, ...restA])), y = versionsOf(b.user, entriesOf([{ replies: b.replies }, ...restB]));
    const oneVersion = sameVersion(x.list[x.live], y.list[y.live]);
    // Of two versions, ours is the one shown, and nothing of theirs belongs to it.
    const versions = mergeVersions(x, y, oneVersion, opts);
    const user: HistoryEntry = { ...(oneVersion ? a.user : {}), ...b.user, ...(oneVersion ? lastSent(a.user, b.user) : {}), branches: versions.list, branch: versions.live };
    if (!oneVersion) {
      // The other copy may hold ours among its versions, with turns that came since.
      const { answers, answer, tail } = versions.list[versions.live];
      return [...out, ...turnsOf([{ ...user, ...(answers !== undefined ? { answers, answer } : {}) }, ...tail])];
    }
    out.push(mergeReplies(a, b, user, last, opts.live));
  }
  if (first < 0 && !out.length) return theirs;
  // Nothing in common: theirs, then ours.
  return first < 0 ? [...theirs, ...out] : [...out, ...theirs.slice(t)];
}

function mergeVersions(x: { list: Version[]; live: number }, y: { list: Version[]; live: number }, oneVersion: boolean, opts: MergeOptions): { list: Version[]; live: number } {
  const list = [...x.list];
  const taken = new Set<number>();
  let live = -1;
  // The two are the same version, so their questions are one, whatever each copy knows it by.
  const one = (v: Version): Turn[] => { const [asked, ...rest] = chatOf(v); return [{ ...asked, user: { ...asked.user!, mid: 'one' } }, ...rest]; };
  const join = (a: Version, b: Version): Version => withChat({ ...a, ...b }, mergeTurns(one(a), one(b), { live: opts.live }));
  if (oneVersion) { taken.add(x.live); live = x.live; list[x.live] = y.list[y.live]; }
  y.list.forEach((v, n) => {
    if (oneVersion && n === y.live) return;
    const exact = (a: Version) => sameVersion(a, v) && sameTail(a.tail ?? [], v.tail ?? []);
    let i = list.findIndex((a, k) => !taken.has(k) && exact(a));
    if (i < 0) i = list.findIndex((a, k) => !taken.has(k) && sameVersion(a, v));
    if (i < 0) { i = list.length; list.push(v); } else list[i] = join(list[i], v);
    taken.add(i);
    if (n === y.live) live = i;
  });
  return { list, live };
}

/** The stored copy of each turn's shown version, brought up to date with what follows the turn. */
function synced(list: HistoryEntry[]): HistoryEntry[] {
  const out = [...list];
  for (let i = out.length - 1; i >= 0; i--) {
    const e = out[i];
    if (e.role !== 'user' || !e.branches) continue;
    const { list: versions, live } = versionsOf(e, out.slice(i + 1));
    out[i] = { ...e, branches: versions, branch: live };
  }
  return out;
}

/** Merge the server's copy of a chat with ours. Every message, answer and version of both is in the result once, each answer with its question.
 *  What this page shows stays shown; the other device's new turns come before ours. */
export function mergeTranscripts(theirs: HistoryEntry[], ours: HistoryEntry[], opts: MergeOptions = {}): HistoryEntry[] {
  const merged = synced(entriesOf(mergeTurns(turnsOf(theirs), turnsOf(ours), opts)));
  for (const list of [ours, theirs]) if (merged.length === list.length && merged.every((e, i) => e === list[i])) return list;
  return merged;
}

/** #4581: whether `theirs` lacks turns at the start that the server is known to have had: they were archived, or the chat was changed by a page
 *  that cannot say so. The caller asks the server which. */
export function lacksStart(theirs: HistoryEntry[], ours: HistoryEntry[], had: (message: HistoryEntry) => boolean): boolean {
  const mine = turnsOf(ours), stored = turnsOf(theirs);
  const match = matchTurns(stored, mine);
  const first = match.findIndex((m) => m >= 0);
  // A copy that starts with a reply lacks the question of that one, too.
  const upTo = first < 0 ? mine.length : match[first] === 0 && !stored[0].user ? first + 1 : first;
  return mine.slice(0, upTo).some((t) => !!t.user && had(t.user));
}

/** #1516: true when the saved copy is the transcript on screen plus newer turns (another tab added them).
 *  A copy that diverges, or that is no longer than what is shown, is not adopted. */
export function savedCopyExtends(shown: HistoryEntry[], saved: HistoryEntry[]): boolean {
  return saved.length > shown.length && shown.every((entry, i) => same(entry, saved[i]));
}

/** #2580: true when the saved copy is the transcript on screen with its last reply, shown here as a bare blank (no
 *  text, not stopped, paused or failed), now written: another tab ran that turn. Later turns may follow it. Only
 *  for a chat this tab saw waiting for an approval in another tab; anywhere else a blank stays as it is. */
export function savedCopyFillsReply(shown: HistoryEntry[], saved: HistoryEntry[]): boolean {
  const n = shown.length;
  if (n === 0 || saved.length < n) return false;
  const written = saved[n - 1];
  const done = written.role === 'assistant' && (!!written.content.trim() || !!written.paused || written.stopped === true || !!written.failure);
  return bareBlankReply(shown[n - 1]) && done && shown.slice(0, -1).every((entry, i) => same(entry, saved[i]));
}

/** #2580: a reply with nothing in it yet: no text, and not stopped, paused or failed (those are finished blanks). */
export function bareBlankReply(entry: HistoryEntry | undefined): boolean {
  return !!entry && entry.role === 'assistant' && !entry.content.trim() && !entry.stopped && !entry.paused && !entry.failure;
}
