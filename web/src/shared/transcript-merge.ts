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

/** A user turn with the answers and versions of both copies. The entry itself when the other adds nothing. */
function withVariantsOf(entry: HistoryEntry, other: HistoryEntry): HistoryEntry {
  if (entry.role !== 'user' || (entry.answers === undefined && entry.branches === undefined && other.answers === undefined && other.branches === undefined)) return entry;
  const answers = unionVariants(entry.answers, other.answers);
  const branches = unionVariants(entry.branches, other.branches, true);
  const grew = (answers?.length ?? 0) !== (entry.answers?.length ?? 0) || (branches?.length ?? 0) !== (entry.branches?.length ?? 0) || (branches ?? []).some((b, n) => b !== entry.branches?.[n]);
  if (!grew) return entry;
  return { ...entry, ...(answers !== undefined ? { answers, answer: entry.answer ?? other.answer } : {}), ...(branches !== undefined ? { branches, branch: entry.branch ?? other.branch } : {}) };
}

/** `winner`'s shared start with the answers and versions `other` holds for the same turns. */
function shareVariants(winner: HistoryEntry[], other: HistoryEntry[], shared: number): HistoryEntry[] {
  const out = winner.map((entry, i) => (i < shared ? withVariantsOf(entry, other[i]) : entry));
  return out.every((entry, i) => entry === winner[i]) ? winner : out;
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

/** The same message, as far as it says when it was sent (`at`, #3867): two user messages with different times are two. */
export const sameSent = (a: Pick<HistoryEntry, 'role' | 'content' | 'at'>, b: Pick<HistoryEntry, 'role' | 'content' | 'at'>): boolean =>
  a.role === b.role && a.content === b.content && (a.role !== 'user' || !a.at || !b.at || a.at === b.at);

/** #4581: `ours` from the entry at which `theirs`, a server copy whose oldest entries were archived, begins. Messages can
 *  repeat ("ok", "Done."), so the place is the one where the two copies stay equal for longest, the earliest on a tie.
 *  `ours` itself when that is its first entry, or when the server's first entry is not in it.
 *  To be merged only for a chat known to have an archive: messages without a time are told apart by text alone, and a turn
 *  edited on another device to a text that ours holds later then looks the same as a cut.
 *  `had` says whether the server is known to have had a message. No message of the person that it may never have had (its save
 *  failed) is left out: `ours` stays whole then. Without `had`, one of the person's messages must be among the equal ones, since
 *  a reply alone ("Done.") says little about where the copy begins. */
export function fromServerStart(theirs: HistoryEntry[], ours: HistoryEntry[], had?: (message: HistoryEntry) => boolean): HistoryEntry[] {
  let start = 0;
  let longest = 0;
  for (let k = 0; k + longest < ours.length; k++) {
    let run = 0;
    while (run < theirs.length && k + run < ours.length && sameSent(theirs[run], ours[k + run])) run++;
    if (run > longest) { longest = run; start = k; }
  }
  if (start === 0) return ours;
  const byPerson = (e: HistoryEntry) => e.role === 'user';
  const safe = had ? ours.slice(0, start).filter(byPerson).every(had) : ours.slice(start, start + longest).some(byPerson);
  return safe ? ours.slice(start) : ours;
}

/** A saved reply as one stored answer of its turn (the same fields as answerOf in transcript-variants.ts). */
function answerFrom(e: HistoryEntry): ReplyVariant {
  const v = {
    content: e.content, reasoning: e.reasoning, reasoningMs: e.reasoningMs, toolCalls: e.toolCalls, stats: e.stats, warning: e.warning, senderLabel: e.model,
    routingDecision: e.routingDecision, routeFallbacks: e.routeFallbacks, sources: e.sources, stopped: e.stopped, ui: e.ui,
  };
  return Object.fromEntries(Object.entries(v).filter(([, value]) => value !== undefined)) as unknown as ReplyVariant;
}

/** #4639: the turn `user` once the merge shows `shown` and leaves out `dropped`, the other copy's reply to it. A turn that keeps
 *  answers or versions keeps that reply as an answer too: the server appends a regenerated reply without storing it as one.
 *  Not a failed or empty reply, nor the server's cut-off copy of the reply that is shown (#1784). */
function withDropped(user: HistoryEntry, shown: HistoryEntry, dropped: HistoryEntry): HistoryEntry {
  if (user.role !== 'user' || (user.answers === undefined && user.branches === undefined)) return user;
  if (dropped.failure || !dropped.content.trim() || dropped.content === shown.content) return user;
  if (serverKept(dropped) && (shown.content.startsWith(dropped.content) || dropped.content.startsWith(shown.content))) return user;
  const answers = user.answers ?? [answerFrom(shown)];
  if (answers.some((v) => v.content === dropped.content)) return user;
  return { ...user, answers: [...answers, answerFrom(dropped)], answer: user.answer ?? 0 };
}

/** #4639: each turn's `answer` names the answer shown under it. The next save writes the shown answer into that place, so a
 *  pointer the other copy left at another answer would have that one overwritten. A shown answer that is not stored yet gets a
 *  free place. The list itself when every pointer is right. */
function pointedAtShown(list: HistoryEntry[]): HistoryEntry[] {
  let changed = false;
  const out = list.map((user, i) => {
    const shown = list[i + 1];
    if (user.role !== 'user' || !user.answers || shown?.role !== 'assistant') return user;
    const slot = user.answer ?? 0;
    if (user.answers[slot]?.content === shown.content) return user;
    const stored = user.answers.findIndex((v) => v.content === shown.content);
    const answer = stored >= 0 ? stored : Math.max(slot, user.answers.length);
    if (answer === slot) return user;
    changed = true;
    return { ...user, answer };
  });
  return changed ? out : list;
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

/** Merge the server's copy of a transcript with ours after a concurrent save. The shared start is
 *  kept once; if one copy extends the other it wins; otherwise the other device's later turns come
 *  first, then ours, so no user turn either device wrote is lost.
 *
 *  Roles must keep alternating, because the transcript is replayed to the model and strict chat
 *  templates reject two assistant turns in a row. When both devices answered the same user turn
 *  (the other device's turns end in an answer and ours start with one), only one answer is kept:
 *  if the other device wrote nothing but that answer, the longer of the two (ours on a tie, as the
 *  newer); if it went on to further turns, its answer stays and ours, which answered an earlier
 *  question than the one now above it, is dropped. A turn that keeps its answers keeps that one too (withDropped). */
export function mergeTranscripts(theirs: HistoryEntry[], ours: HistoryEntry[]): HistoryEntry[] {
  return pointedAtShown(mergeCopies(theirs, ours));
}

function mergeCopies(theirs: HistoryEntry[], ours: HistoryEntry[]): HistoryEntry[] {
  let shared = 0;
  while (shared < theirs.length && shared < ours.length && same(theirs[shared], ours[shared])) shared++;
  if (shared === theirs.length) return shareVariants(ours, theirs, shared);
  if (shared === ours.length) return shareVariants(theirs, ours, shared);
  const tail = theirs.slice(shared);
  const mine = ours.slice(shared);
  const start = shareVariants(theirs.slice(0, shared), ours, shared);
  const turn = start[shared - 1];
  // A turn that keeps its answers holds both replies, whatever the other device wrote behind it (its last message may still wait for a reply).
  const bothKept = tail[0].role === 'assistant' && (turn?.answers !== undefined || turn?.branches !== undefined);
  if (mine[0].role === 'assistant' && (bothKept || tail[tail.length - 1].role === 'assistant')) {
    const shown = tail.length === 1 ? shownReply(tail[0], mine[0]) : tail[0];
    const before = turn && shown.role === 'assistant' ? [...start.slice(0, -1), withDropped(turn, shown, shown === mine[0] ? tail[0] : mine[0])] : start;
    return [...before, shown, ...tail.slice(1), ...mine.slice(1)];
  }
  return [...start, ...tail, ...mine];
}

/** A merge that was held back while a reply streamed (#1515). `ours` is the transcript that merge was
 *  built from; `merged` already contains those turns. */
export interface DeferredMerge { merged: HistoryEntry[]; ours: HistoryEntry[] }

/** Fold a held-back merge into the transcript as it is now. The turns added since `ours` sit after it, so
 *  they are appended to `merged` as they are. Merging `merged` with `current` again would write the turns
 *  of `ours` a second time, because `merged` already holds them.
 *  #4638: a reply to the last turn of `ours` goes right behind that turn, also when `merged` holds newer turns or the server's
 *  copy of the reply by then. Turns at the end of `ours` that a Regenerate or an Edit replaced since are replaced in `merged`
 *  too, and a new answer to the last turn also when `merged` holds other turns behind it. `live` is the entry of `current` still
 *  being written; it is the one shown. Falls back to a plain merge when another turn changed that `merged` holds turns behind. */
export function foldDeferredMerge(deferred: DeferredMerge, current: HistoryEntry[], live?: HistoryEntry): HistoryEntry[] {
  const { merged, ours } = deferred;
  let kept = 0;
  while (kept < ours.length && kept < current.length && same(ours[kept], current[kept])) kept++;
  const replaced = ours.slice(kept);
  const end = merged.length - replaced.length;
  const last = end >= 0 && replaced.every((entry, i) => same(entry, merged[end + i]));
  const onlyReply = replaced.length === 1 && replaced[0].role === 'assistant' && current[kept - 1]?.role === 'user';
  if (!last && !onlyReply) return mergeTranscripts(merged, current);
  const head = last ? merged.slice(0, end) : merged;
  const [first, ...rest] = current.slice(kept);
  const asked = current[kept - 1];
  let at = asked?.role === 'user' ? head.length - 1 : -1;
  while (at >= 0 && !same(head[at], asked)) at--;
  if (at < 0) return [...head, ...current.slice(kept)];
  // Regenerate changes only what the turn keeps (its answers), so the turn is taken as it is now.
  const turn = withVariantsOf(asked, head[at]);
  if (first?.role !== 'assistant') return pointedAtShown([...head.slice(0, at), turn, ...head.slice(at + 1), ...current.slice(kept)]);
  const there = head[at + 1]?.role === 'assistant' ? head[at + 1] : undefined;
  // An answer the turn already keeps is the one that this reply replaced.
  const older = !!there && !!asked.answers?.some((v) => v.content === there.content);
  const shown = !there || first === live || older ? first : shownReply(there, first);
  const left = shown === first ? there : first;
  return pointedAtShown([...head.slice(0, at), left ? withDropped(turn, shown, left) : turn, shown, ...head.slice(there ? at + 2 : at + 1), ...rest]);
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
