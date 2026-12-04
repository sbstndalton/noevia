import { decideToolApproval, fetchPermittedTools, saveChatHistory, startCodeTask, streamChat } from '../../shared/api';
import { turnBoxesFor, type PermittedBox } from '../../shared/tool-catalogue';
import { chosenWebChip, webSaved, WEB_BOX } from './web-chip';
import { parseAnsweredBy, parseOverflow } from '../../shared/answered-by';
import { turnImageIdsToSend } from '../../shared/turn-images';
import { storablePin } from '../../shared/skill-pin-store';
import type { SkillPin } from '../../shared/api-contract';
import { notifyIfAway } from '../../shared/notify';
import { declinedNames, modelHistory } from '../../shared/applied-writes';
import { deriveChatTitle, titleAfterSend, adoptGeneratedTitle } from '../../shared/chat-title';
import { STOPPED_SENDER, CODE_TASK_SENDER } from '../../shared/chat-labels';
import { WIRE_CODE_TASK_MODE } from '../../shared/legacy-wire-names';
import { codeTaskStartFailure, failedReply, failureCopy, isChatModelRefusal } from '../../shared/failure-copy';
import { startFailureText } from '../lib/task-start-failure';
import { t as sharedT } from '../../shared/i18n';
import '../i18n/chat';
import { t } from '../i18n';
import type { ResendOutcome } from '../../shared/regenerate';
import { finishedToolCall, pendingToolCall, resultSlot, settleReply } from '../../shared/tool-call-state';
import { mergeTranscripts } from '../../shared/transcript-merge';
import { declineOnStop } from '../../shared/stop-approvals';
import { contextMeterFromEvent, utf8Bytes } from '../../shared/context-meter';
import { isRouteTarget } from '../../shared/route-target';
import { fallbacksFromMeta, staleRolesOf } from '../../shared/route-fallbacks';
import { staleRolesSentence } from '../lib/route-fallback-note';
import { replyExtrasFromUsage } from '../lib/reply-stats';
import {
  answersBeforeRegenerate, branchesBeforeEdit, entriesFor, messageFromEntry, withStoredAnswers,
  type VariantSource,
} from '../../shared/transcript-variants';
import type { ChatMeta, Message, ReplyPause, ToolCallView } from '../../shared/types';
import { metaFields, requestFields, type ChatModelChoice } from '../lib/chat-model-choice';
import { markChatStreaming, registerChatStreamClearer, resetStreamingState } from './streaming-state';
import type { ChatRow } from './workspace';

export const uid = () => `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
const TOOL_RESULT_LIMIT = 4000;

/** `files` and `turnImageIds` are the message's attachments (shown on it, and the pictures the model looks at). */
export interface Turn { resend?: ResendOutcome; variantOf?: VariantSource; files?: string[]; turnImageIds?: string[]; /** C27: a one-line note shown with the reply (a Task that fell back to Chat). */ notice?: string | null; /** C28: one reviewed skill version for this message (`skill_<id>@<sha256>`); Retry, Regenerate and Edit send the same one again. */ skill?: SkillPin }

export interface ChatStreamSnapshot {
  messages: Message[];
  streaming: boolean;
  saveError: string | null;
}

interface ChatStreamEntry {
  chatId: string;
  controller: AbortController | null;
  runToken: symbol | null;
  messages: Message[];
  streaming: boolean;
  streamingReplyId: string | null;
  revision: string | null;
  saveQueue: Promise<void>;
  pendingSaves: number;
  saveError: string | null;
}

type UpsertChatFn = (projectId: string | null, chatId: string, make: (existing: ChatMeta | undefined) => ChatMeta) => Promise<void>;
type PatchChatFn = (chat: ChatRow, patch: Partial<ChatMeta>) => Promise<void>;

// Module-level background stream registry keyed by chatId so streams and their history saves outlive Chat unmounts and chat switches.
const entries = new Map<string, ChatStreamEntry>();
const snapshots = new Map<string, ChatStreamSnapshot>();
const listeners = new Map<string, Set<() => void>>();
const viewers = new Map<string, number>();
// #311: chats the server refused to save more of (413). Nothing more is saved or sent in them for the rest of
// this page's life; the chat view offers a new chat instead. A reload forgets this, and the next save is refused again.
const tooLong = new Set<string>();

// A reload or tab close aborts every in-flight request; that is not a network failure and must not be written into the chat as one.
let pageUnloading = false;
const attachedWindows = typeof WeakSet !== 'undefined' ? new WeakSet<Window>() : null;

function handlePageHide(): void {
  pageUnloading = true;
  for (const entry of entries.values()) {
    entry.controller?.abort();
  }
}

function handlePageShow(): void {
  pageUnloading = false;
}

export function ensurePageHideListener(): void {
  if (typeof window === 'undefined') return;
  if (attachedWindows) {
    if (attachedWindows.has(window)) return;
    attachedWindows.add(window);
    pageUnloading = false;
  }
  window.addEventListener('pagehide', handlePageHide);
  window.addEventListener('pageshow', handlePageShow);
}
ensurePageHideListener();

function notifyListeners(chatId: string): void {
  const subs = listeners.get(chatId);
  if (!subs) return;
  for (const fn of subs) fn();
}

function emitEntry(entry: ChatStreamEntry): void {
  if (entries.get(entry.chatId) !== entry) return;
  snapshots.set(entry.chatId, {
    messages: entry.messages,
    streaming: entry.streaming,
    saveError: entry.saveError,
  });
  notifyListeners(entry.chatId);
}

function maybeDropEntry(chatId: string, expected?: ChatStreamEntry): void {
  const entry = entries.get(chatId);
  if (!entry || (expected && entry !== expected)) return;
  if (entry.streaming || entry.pendingSaves > 0 || entry.saveError !== null) return;
  if ((viewers.get(chatId) ?? 0) > 0) return;
  entries.delete(chatId);
  snapshots.delete(chatId);
  notifyListeners(chatId);
}

export function subscribeChatStream(chatId: string, listener: () => void): () => void {
  let set = listeners.get(chatId);
  if (!set) { set = new Set(); listeners.set(chatId, set); }
  set.add(listener);
  return () => {
    const cur = listeners.get(chatId);
    if (!cur) return;
    cur.delete(listener);
    if (cur.size === 0) listeners.delete(chatId);
  };
}

export function getChatStreamSnapshot(chatId: string): ChatStreamSnapshot | null {
  return snapshots.get(chatId) ?? null;
}

/** #311: the server will not save more of this chat; it takes no more messages. */
export function isChatTooLong(chatId: string): boolean {
  return tooLong.has(chatId);
}

function markTooLong(chatId: string): void {
  if (tooLong.has(chatId)) return;
  tooLong.add(chatId);
  notifyListeners(chatId);
}

export function hasChatStream(chatId: string): boolean {
  return entries.has(chatId);
}

export function isChatStreaming(chatId: string): boolean {
  return entries.get(chatId)?.streaming ?? false;
}

export function getChatStreamMessages(chatId: string): Message[] | null {
  return entries.get(chatId)?.messages ?? null;
}

export function retainChatViewer(chatId: string): void {
  viewers.set(chatId, (viewers.get(chatId) ?? 0) + 1);
}

export function releaseChatViewer(chatId: string): void {
  const next = (viewers.get(chatId) ?? 0) - 1;
  if (next > 0) viewers.set(chatId, next);
  else viewers.delete(chatId);
  maybeDropEntry(chatId);
}

function patchEntryReply(entry: ChatStreamEntry, id: string, patch: Partial<Message> | ((m: Message) => Message)): void {
  if (entries.get(entry.chatId) !== entry) return;
  entry.messages = entry.messages.map((m) => (m.id === id ? (typeof patch === 'function' ? patch(m) : { ...m, ...patch }) : m));
  emitEntry(entry);
}

export function patchChatStreamReply(chatId: string, id: string, patch: Partial<Message> | ((m: Message) => Message)): void {
  const entry = entries.get(chatId);
  if (!entry) return;
  patchEntryReply(entry, id, patch);
}

export function replaceChatStreamMessages(chatId: string, messages: Message[]): void {
  const entry = entries.get(chatId);
  if (!entry) return;
  entry.messages = messages;
  emitEntry(entry);
}

export function adoptChatStream(chatId: string, messages: Message[], revision: string | null): void {
  const entry = entries.get(chatId);
  if (!entry) return;
  entry.revision = revision;
  entry.messages = messages;
  emitEntry(entry);
}

/** Shared history save loop with 3-attempt revision-conflict merge. A chat the server called too long (413) is marked
 *  so and is not saved again: every later save would send the same transcript and be refused the same way. */
export async function runTranscriptSave(opts: {
  chatId: string;
  messages: Message[];
  getRevision: () => string | null;
  setRevision: (rev: string | null) => void;
  onMerged: (msgs: Message[]) => void;
  onError: (err: string | null) => void;
  isCancelled?: () => boolean;
}): Promise<void> {
  let next = entriesFor(opts.messages);
  for (let attempt = 0; attempt < 3; attempt++) {
    if (opts.isCancelled?.() || tooLong.has(opts.chatId)) return;
    const result = await saveChatHistory(opts.chatId, next, opts.getRevision());
    if (opts.isCancelled?.()) return;
    if (result.ok) { opts.setRevision(result.revision); opts.onError(null); return; }
    if ('tooLong' in result) { opts.onError(null); markTooLong(opts.chatId); return; }
    // Another device saved first: merge (nothing either side wrote is dropped) and save that.
    opts.setRevision(result.conflict.revision);
    const merged = mergeTranscripts(result.conflict.history, next);
    if (merged !== next) {
      next = merged;
      opts.onMerged(withStoredAnswers(merged.map((h) => messageFromEntry(h, uid())), uid));
    }
  }
  // Three conflicts in a row: nothing was saved. Throwing reaches the save error line below.
  throw new Error('conflict');
}

function persistEntry(entry: ChatStreamEntry, msgs: Message[]): void {
  if (entries.get(entry.chatId) !== entry) return;
  entry.pendingSaves += 1;
  entry.saveQueue = entry.saveQueue
    .then(() => {
      if (entries.get(entry.chatId) !== entry) return;
      return runTranscriptSave({
        chatId: entry.chatId,
        messages: msgs,
        getRevision: () => entry.revision,
        setRevision: (rev) => { entry.revision = rev; },
        onMerged: (merged) => {
          if (entries.get(entry.chatId) !== entry) return;
          const liveReply = entry.streaming && entry.streamingReplyId
            ? entry.messages.find((m) => m.id === entry.streamingReplyId)
            : undefined;
          entry.messages = liveReply ? [...merged, liveReply] : merged;
          emitEntry(entry);
        },
        onError: (err) => {
          if (entries.get(entry.chatId) !== entry) return;
          if (entry.saveError !== err) { entry.saveError = err; emitEntry(entry); }
        },
        isCancelled: () => entries.get(entry.chatId) !== entry,
      });
    })
    .catch(() => {
      if (entries.get(entry.chatId) !== entry) return;
      entry.saveError = t('chat.saveFailed');
      emitEntry(entry);
    })
    .finally(() => {
      entry.pendingSaves -= 1;
      maybeDropEntry(entry.chatId, entry);
    });
}

export function persistChatStream(chatId: string, msgs: Message[]): void {
  const entry = entries.get(chatId);
  if (!entry) return;
  persistEntry(entry, msgs);
}

function acquireEntry(
  chatId: string,
  initialMessages: Message[],
  controller: AbortController | null,
  runToken: symbol,
  streamingReplyId: string | null,
  initialRevision: string | null,
  initialSaveQueue: Promise<void>,
): ChatStreamEntry {
  const existing = entries.get(chatId);
  if (existing) {
    existing.controller = controller;
    existing.runToken = runToken;
    existing.messages = initialMessages;
    existing.streaming = true;
    existing.streamingReplyId = streamingReplyId;
    existing.saveError = null;
    return existing;
  }
  const entry: ChatStreamEntry = {
    chatId,
    controller,
    runToken,
    messages: initialMessages,
    streaming: true,
    streamingReplyId,
    revision: initialRevision,
    saveQueue: initialSaveQueue,
    pendingSaves: 0,
    saveError: null,
  };
  entries.set(chatId, entry);
  return entry;
}

export async function startChatStream(opts: {
  chatId: string;
  home: string | null;
  getChat: () => ChatRow | null;
  modelChoice: ChatModelChoice | null;
  text: string;
  base?: Message[];
  turn?: Turn;
  fallbackMessages: Message[];
  initialRevision: string | null;
  initialSaveQueue: Promise<void>;
  getLatestInitialRevision?: () => string | null;
  upsertChat: UpsertChatFn;
  patchChat: PatchChatFn;
}): Promise<void> {
  ensurePageHideListener();
  const { chatId, home, text, turn = {} } = opts;
  // A stream in flight (its entry registered below, before any await) blocks a second send; the render-time `streaming` is stale here.
  // #311: a chat the server will not save more of takes no more messages.
  if (isChatStreaming(chatId) || tooLong.has(chatId)) return;
  const existingEntry = entries.get(chatId);
  const before = opts.base ?? existingEntry?.messages ?? opts.fallbackMessages;
  const variantFields = turn.variantOf?.kind === 'answer' ? answersBeforeRegenerate(turn.variantOf.user, turn.variantOf.reply)
    : turn.variantOf?.kind === 'branch' ? branchesBeforeEdit(turn.variantOf.user, turn.variantOf.tail) : {};
  const sentImages = turnImageIdsToSend(turn.turnImageIds);
  // The attachments stay on the message in this session, so Retry, Regenerate and Edit send them again.
  const sentPin = storablePin(turn.skill);
  const userMsg: Message = { id: uid(), role: 'user', content: text, ...(sentPin ? { skill: sentPin } : {}), ...(sentImages.length ? { turnImageIds: sentImages } : {}), ...(turn.files?.length ? { files: turn.files } : {}), ...variantFields };
  const history = modelHistory(before);
  const replyId = uid();
  const controller = new AbortController();
  const runToken = Symbol('chat-stream');
  const initialMessages: Message[] = [...before, userMsg, { id: replyId, role: 'assistant', content: '', reasoning: '', toolCalls: [], ...(turn.notice ? { warning: turn.notice } : {}) }];
  const entry = acquireEntry(chatId, initialMessages, controller, runToken, replyId, opts.initialRevision, opts.initialSaveQueue);
  if (!existingEntry && opts.getLatestInitialRevision) {
    const getRev = opts.getLatestInitialRevision;
    entry.saveQueue = entry.saveQueue.then(() => {
      if (entries.get(chatId) !== entry) return;
      const r = getRev();
      if (r !== null) entry.revision = r;
    });
  }
  markChatStreaming(chatId, true);
  emitEntry(entry);
  persistEntry(entry, [...before, userMsg]);
  const isCurrentRun = (): boolean => entries.get(chatId) === entry && entry.runToken === runToken;
  const sentAt = Date.now();
  const prior = entry.messages;
  // #223: the chat's own model choice, read now so a pick made while an earlier turn streams applies from this turn.
  const modelPick = opts.modelChoice;
  const startedAt = Date.now();
  let acc = '';
  let reasoning = '';
  let settled = false;
  const tools: ToolCallView[] = [];
  const settle = () => {
    if (settled || !isCurrentRun()) return;
    settled = true;
    entry.streaming = false;
    if (entry.controller === controller) entry.controller = null;
    if (entry.streamingReplyId === replyId) entry.streamingReplyId = null;
    markChatStreaming(chatId, false);
    entry.messages = entry.messages.map((m) => (m.id === replyId ? settleReply({ ...m, processingStatus: undefined }) : m));
    emitEntry(entry);
    persistEntry(entry, entry.messages);
  };
  try {
    await opts.upsertChat(home, chatId, (meta) => meta
      ? { ...meta, ...(modelPick ? metaFields(modelPick, meta) : {}), title: titleAfterSend(meta.title, prior, opts.base, text), preview: text.slice(0, 200), updatedAt: sentAt }
      : { id: chatId, title: deriveChatTitle(text), preview: text.slice(0, 200), updatedAt: sentAt, createdAt: sentAt, ...(modelPick ? metaFields(modelPick, undefined) : {}) }).catch(() => undefined);
    if (!isCurrentRun()) return;
    if (controller.signal.aborted) throw Object.assign(new Error('aborted'), { name: 'AbortError' });

    // noevia-rs#924: the composer's Web chip, sent on every turn. It starts as the saved setting (web search in the project's or home's
    // saved tools list) unless the person changed it in this chat. ON also adds the web-search toolbox for this turn, when the server
    // offers it to this account; OFF tells the server to leave web search out even where it is saved. A list that cannot be read counts as OFF.
    let boxes: PermittedBox[] = [];
    try { const r = await fetchPermittedTools(home, 'chat'); if (Array.isArray(r?.boxes)) boxes = r.boxes; } catch { /* the reply still goes out, without web search */ }
    if (!isCurrentRun()) return;
    if (controller.signal.aborted) throw Object.assign(new Error('aborted'), { name: 'AbortError' });
    const webChip = chosenWebChip(chatId) ?? webSaved(boxes);
    const turnToolboxes = webChip ? turnBoxesFor(text, boxes, [WEB_BOX]) : [];
    for await (const ev of streamChat({ spaceId: home || 'free', message: text, history, projectId: home, chatId, mode: 'chat', turnImageIds: sentImages, webChip,
      ...(turnToolboxes.length ? { turnToolboxes } : {}),
      ...(turn.skill ? { skill: turn.skill } : {}),
      ...requestFields(modelPick),
      ...(turn.resend ? { resend: turn.resend } : {}) }, controller.signal)) {
      if (!isCurrentRun()) break;
      if (settled && ev.type !== 'title') continue;
      // #778: where this reply was served (this device or the cloud) and why. Its own check, since the same event also names the model.
      if (ev.type === 'meta' && isRouteTarget(ev.routing)) {
        patchEntryReply(entry, replyId, { routeTarget: { route: ev.routing.route, reason: ev.routing.reason, ...(typeof ev.routing.detail === 'string' ? { detail: ev.routing.detail } : {}) }, routePending: undefined });
      }
      // Plan 2026-12-03 §2.3: the reply's own `answeredBy` may also ride on its meta event.
      if (ev.type === 'meta' && ev.answeredBy !== undefined) { const by = parseAnsweredBy(ev.answeredBy); if (by) patchEntryReply(entry, replyId, { answeredBy: by }); }
      if (ev.type === 'status' && ev.text) patchEntryReply(entry, replyId, { processingStatus: ev.text });
      else if (ev.type === 'meta' && ev.model) {
        // #3505: roles whose saved model is gone answered with another model; read defensively (an older server sends none).
        const fallbacks = fallbacksFromMeta(ev);
        patchEntryReply(entry, replyId, { senderLabel: ev.route ? `Auto (${ev.route}) · ${ev.model}` : ev.model, routingDecision: ev.routingDecision, ...(fallbacks.length ? { routeFallbacks: fallbacks } : {}) });
      }
      else if (ev.type === 'route_pending' && typeof ev.id === 'string') patchEntryReply(entry, replyId, { routePending: { id: ev.id, flag: (typeof ev.flag === 'string' ? ev.flag : 'unavailable') as NonNullable<Message['routePending']>['flag'] } });
      else if (ev.type === 'warning' && ev.text) patchEntryReply(entry, replyId, { warning: ev.text });
      else if (ev.type === 'reasoning' && ev.text) { reasoning += ev.text; patchEntryReply(entry, replyId, { reasoning, processingStatus: undefined }); }
      else if (ev.type === 'preamble' && ev.text) {
        const at = acc.lastIndexOf(ev.text);
        if (at >= 0) acc = acc.slice(0, at) + acc.slice(at + ev.text.length);
        reasoning += (reasoning ? '\n\n' : '') + ev.text.trim();
        patchEntryReply(entry, replyId, { content: acc.trimStart(), reasoning });
      } else if (ev.type === 'delta' && ev.text) { acc += ev.text; patchEntryReply(entry, replyId, { content: acc, processingStatus: undefined }); }
      else if (ev.type === 'tool') {
        const at = typeof ev.index === 'number' ? ev.index : tools.length;
        tools[at] = { name: ev.name || 'tool', args: ev.args || '', status: 'running' };
        patchEntryReply(entry, replyId, { toolCalls: tools.filter(Boolean).map((c) => ({ ...c })) });
      } else if (ev.type === 'tool_pending') {
        notifyIfAway(t('chat.notify.approvalTitle'), t('chat.notify.approvalBody'), `approval-${chatId}`, 'approvalNeeded');
        const at = typeof ev.index === 'number' ? ev.index : Math.max(0, tools.length - 1);
        tools[at] = pendingToolCall(ev);
        patchEntryReply(entry, replyId, { toolCalls: tools.filter(Boolean).map((c) => ({ ...c })) });
      } else if (ev.type === 'tool_result' && ev.name) {
        const done = resultSlot(tools, typeof ev.index === 'number' ? ev.index : undefined, ev.name);
        const chip = finishedToolCall(done >= 0 ? tools[done] : undefined, { name: ev.name, text: ev.text, applied: ev.applied === true, target: ev.target, declined: ev.declined === true, notRun: ev.notRun === true, public: ev.public === true }, TOOL_RESULT_LIMIT);
        if (done >= 0) tools[done] = chip; else tools.push(chip);
        patchEntryReply(entry, replyId, { toolCalls: tools.filter(Boolean).map((c) => ({ ...c })) });
      } else if (ev.type === 'context') {
        // The server's measure of how full the chat's memory is, kept on this reply for the context meter (never saved).
        const meter = contextMeterFromEvent(ev);
        if (meter) patchEntryReply(entry, replyId, (m) => ({ ...m, contextMeter: { meter, replyBytes: utf8Bytes(m.content) } }));
      } else if (ev.type === 'route_remembered') {
        // The chat's routing flags the server just saved (#778): kept on this chat, so the next message sees them.
        const patch: Partial<ChatMeta> = {};
        if (typeof ev.forceLocal === 'boolean') patch.forceLocal = ev.forceLocal;
        if (typeof ev.allowCloud === 'boolean') patch.allowCloud = ev.allowCloud;
        if (Object.keys(patch).length && isCurrentRun()) {
          const row = opts.getChat();
          if (row) void opts.patchChat(row, patch).catch(() => undefined);
          else void opts.upsertChat(home, chatId, (meta) => ({ ...(meta ?? { id: chatId, title: deriveChatTitle(text), updatedAt: sentAt }), ...patch })).catch(() => undefined);
        }
      } else if (ev.type === 'tools_scope') patchEntryReply(entry, replyId, { toolScope: ev.text || undefined, toolScopeBoxes: ev.boxes });
      else if (ev.type === 'skills_scope') patchEntryReply(entry, replyId, { skillScope: ev.text || undefined });
      else if (ev.type === 'answered_by') { const by = parseAnsweredBy(ev.answeredBy); if (by) patchEntryReply(entry, replyId, { answeredBy: by }); }
      else if (ev.type === 'overflow') { const notice = parseOverflow(ev); if (notice) patchEntryReply(entry, replyId, { overflow: notice }); }
      else if (ev.type === 'telemetry') {
        // The first word's wait arrives before the usage totals do; the speed line shows it as soon as it is known.
        const first = typeof ev.timeToFirstToken === 'number' && Number.isFinite(ev.timeToFirstToken) && ev.timeToFirstToken >= 0 ? ev.timeToFirstToken : null;
        if (first !== null) patchEntryReply(entry, replyId, (m) => ({ ...m, replyExtras: { firstTokenSeconds: first, mtpRate: m.replyExtras?.mtpRate ?? null } }));
      } else if (ev.type === 'ui' && typeof ev.uiId === 'string') patchEntryReply(entry, replyId, { ui: { uiId: ev.uiId, spec: ev.spec } });
      else if (ev.type === 'sources' && Array.isArray(ev.sources)) patchEntryReply(entry, replyId, { sources: ev.sources });
      else if (ev.type === 'usage') {
        const extras = replyExtrasFromUsage(ev);
        if (extras) patchEntryReply(entry, replyId, { replyExtras: extras });
        patchEntryReply(entry, replyId, { stats: { promptTokens: ev.promptTokens ?? undefined, completionTokens: ev.completionTokens ?? undefined, totalTokens: ev.totalTokens ?? undefined, tokensPerSecond: ev.tokensPerSecond ?? undefined, elapsedMs: Date.now() - startedAt } });
      } else if (ev.type === 'paused') {
        const applied = typeof ev.applied === 'number' && Number.isInteger(ev.applied) && ev.applied >= 0 ? ev.applied : 0;
        const pause: ReplyPause = ev.reason === 'declined' ? { reason: 'declined', applied, declined: declinedNames(ev.declined) }
          : ev.reason === 'sensitive-tool-result' ? { reason: 'sensitive', applied } : { reason: 'supervision', applied };
        patchEntryReply(entry, replyId, { paused: pause });
      } else if (ev.type === 'title' && typeof ev.title === 'string') {
        if (!isCurrentRun()) continue;
        const first = before.find((m) => m.role === 'user')?.content ?? text;
        const generated = ev.title;
        const row = opts.getChat();
        if (row) {
          const title = adoptGeneratedTitle(row.title, first, generated);
          if (title) void opts.patchChat(row, { title }).catch(() => undefined);
        } else {
          void opts.upsertChat(home, chatId, (meta) => {
            const title = meta ? adoptGeneratedTitle(meta.title, first, generated) : null;
            return { ...(meta ?? { id: chatId, title: deriveChatTitle(text), updatedAt: sentAt }), ...(title ? { title } : {}) };
          }).catch(() => undefined);
        }
      } else if (ev.type === 'error') {
        throw Object.assign(new Error(ev.text || t('chat.generationFailed')), typeof ev.code === 'string' ? { code: ev.code } : {});
      } else if (ev.type === 'done') {
        settle();
        if (isCurrentRun() && !controller.signal.aborted) notifyIfAway(t('chat.notify.readyTitle'), t('chat.notify.readyBody'), `reply-${chatId}`, 'replyFinished');
      }
    }
  } catch (err) {
    if (!settled && isCurrentRun()) {
      if (pageUnloading) {
        // The page is going away mid-reply: keep the partial text and mark it cut off (Continue / Retry), not a network error.
        patchEntryReply(entry, replyId, (m) => ({ ...m, interrupted: true }));
      } else if (controller.signal.aborted) {
        // Stop: keep what streamed in, marked stopped, never an error (#1784).
        // The stored sender stays the language-neutral token; the sender line words it when drawn (senderLabelText).
        patchEntryReply(entry, replyId, (m) => (m.content ? { ...m, stopped: true } : { ...m, stopped: true, senderLabel: STOPPED_SENDER }));
      } else {
        // #3505: the 409 `auto_roles_stale` (every Automatic role names a model that is gone) is worded here, in the interface language, with a way to the roles.
        const stale = staleRolesOf(err);
        patchEntryReply(entry, replyId, (m) => (stale ? failedReply(m, staleRolesSentence(stale.missing), 'auto-roles') : failedReply(m, failureCopy(err, sharedT, Boolean(m.content.trim())), isChatModelRefusal(err) && modelPick ? 'chat-model' : undefined)));
        notifyIfAway(t('chat.notify.failedTitle'), t('chat.notify.failedBody'), `reply-${chatId}`, 'replyFinished');
      }
    }
  } finally {
    settle();
  }
}

/** Stop: start a deny post for each approval card the streaming reply waits on (not for one whose answer is already on its way),
 *  mark those cards declined, abort the stream, and settle the stopped reply immediately so an immediate Send/Retry cannot race with it. */
export function stopChatStream(chatId: string): void {
  const entry = entries.get(chatId);
  if (!entry || !entry.streaming) return;
  const replyId = entry.streamingReplyId;
  const declined = replyId ? declineOnStop(entry.messages.find((m) => m.id === replyId), (id) => decideToolApproval(id, 'deny')) : [];
  if (replyId && declined.length) {
    patchEntryReply(entry, replyId, (m) => ({ ...m, toolCalls: m.toolCalls?.map((c) => (c.approvalId && declined.includes(c.approvalId) ? { ...c, status: 'denied' as const } : c)) }));
  }
  const ctrl = entry.controller;
  entry.runToken = null;
  entry.controller = null;
  entry.streamingReplyId = null;
  entry.streaming = false;
  markChatStreaming(chatId, false);
  if (replyId) {
    entry.messages = entry.messages.map((m) => {
      if (m.id !== replyId) return m;
      const stopped = m.content ? { ...m, stopped: true } : { ...m, stopped: true, senderLabel: STOPPED_SENDER };
      return settleReply({ ...stopped, processingStatus: undefined });
    });
  }
  emitEntry(entry);
  persistEntry(entry, entry.messages);
  ctrl?.abort();
}

/** C27: a Task turn. Starts a code task through /api/chat (the server guards administrator, harness switch and project) and shows it as a
 *  task card in the reply. A refusal is a failed reply with Retry; it is never quietly run as a Chat turn. */
export async function startTaskTurn(opts: {
  chatId: string;
  projectId: string;
  text: string;
  repository: string;
  base?: Message[];
  fallbackMessages: Message[];
  initialRevision: string | null;
  initialSaveQueue: Promise<void>;
  getLatestInitialRevision?: () => string | null;
  upsertChat: UpsertChatFn;
}): Promise<void> {
  ensurePageHideListener();
  const { chatId, projectId, text, repository } = opts;
  if (isChatStreaming(chatId) || tooLong.has(chatId)) return;
  const existingEntry = entries.get(chatId);
  const before = opts.base ?? existingEntry?.messages ?? opts.fallbackMessages;
  const replyId = uid();
  const runToken = Symbol('task-turn');
  const initialMessages: Message[] = [...before, { id: uid(), role: 'user', content: text }, { id: replyId, role: 'assistant', content: '', senderLabel: CODE_TASK_SENDER, processingStatus: t('chat.taskStarting') }];
  const entry = acquireEntry(chatId, initialMessages, null, runToken, null, opts.initialRevision, opts.initialSaveQueue);
  if (!existingEntry && opts.getLatestInitialRevision) {
    const getRev = opts.getLatestInitialRevision;
    entry.saveQueue = entry.saveQueue.then(() => {
      if (entries.get(chatId) !== entry) return;
      const r = getRev();
      if (r !== null) entry.revision = r;
    });
  }
  const isCurrentRun = (): boolean => entries.get(chatId) === entry && entry.runToken === runToken;
  markChatStreaming(chatId, true);
  emitEntry(entry);
  const sentAt = Date.now();
  await opts.upsertChat(projectId, chatId, (meta) => meta
    ? { ...meta, preview: text.slice(0, 200), updatedAt: sentAt, mode: WIRE_CODE_TASK_MODE }
    : { id: chatId, title: deriveChatTitle(text), preview: text.slice(0, 200), updatedAt: sentAt, createdAt: sentAt, mode: WIRE_CODE_TASK_MODE }).catch(() => undefined);
  if (!isCurrentRun()) return;
  persistEntry(entry, entry.messages.slice(0, -1));
  let patch: Partial<Message>;
  try {
    const task = await startCodeTask({ projectId, chatId, repository, message: text });
    const repo = task.repository || repository;
    patch = { content: task.branch ? t('chat.taskStartedBranch', { repo, branch: task.branch }) : t('chat.taskStarted', { repo }), coworkTask: { projectId, taskId: task.taskId, repository: repo }, processingStatus: undefined };
  } catch (err) {
    patch = codeTaskStartFailure(startFailureText(err), repository);
  }
  if (!isCurrentRun()) return;
  entry.streaming = false;
  markChatStreaming(chatId, false);
  patchEntryReply(entry, replyId, patch);
  persistEntry(entry, entry.messages);
}

/** Cancel and remove a single chat's stream/entry (used when a chat is deleted mid-stream). */
export function cancelChatStream(chatId: string): void {
  tooLong.delete(chatId);
  const entry = entries.get(chatId);
  const hadSnapshot = snapshots.has(chatId);
  if (entry) {
    entry.runToken = null;
    entry.streaming = false;
    entries.delete(chatId);
    snapshots.delete(chatId);
    markChatStreaming(chatId, false);
    entry.controller?.abort();
    notifyListeners(chatId);
    return;
  }
  if (hadSnapshot) {
    snapshots.delete(chatId);
    markChatStreaming(chatId, false);
    notifyListeners(chatId);
    return;
  }
  markChatStreaming(chatId, false);
}

/** Clear all entries and snapshots and abort all active streams (used on sign-out, 401 and account switch). */
export function clearChatStreams(): void {
  const active = [...entries.entries()];
  const toNotify = new Set<string>([...entries.keys(), ...snapshots.keys(), ...tooLong]);
  entries.clear();
  snapshots.clear();
  tooLong.clear();
  for (const [chatId, entry] of active) {
    entry.runToken = null;
    entry.streaming = false;
    entry.controller?.abort();
    markChatStreaming(chatId, false);
  }
  resetStreamingState();
  for (const chatId of toNotify) {
    notifyListeners(chatId);
  }
}
registerChatStreamClearer(clearChatStreams);

/** For tests. */
export function resetChatStreams(): void {
  clearChatStreams();
  listeners.clear();
  viewers.clear();
  pageUnloading = false;
}
