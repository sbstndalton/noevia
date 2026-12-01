import { useCallback, useEffect, useRef, useState } from 'react';
import { decideRoute, decideToolApproval, fetchChatHistoryRevision, fetchPermittedTools, saveChatHistory, startCodeTask, streamChat } from '../../shared/api';
import { turnBoxesFor } from '../../shared/tool-catalogue';
import { turnImageIdsToSend } from '../../shared/turn-images';
import { storablePin } from '../../shared/skill-pin-store';
import type { SkillPin } from '../../shared/api-contract';
import { notifyIfAway } from '../../shared/notify';
import { readPref } from '../lib/persist';
import { declinedNames, editBase, modelHistory, rerunBase } from '../../shared/applied-writes';
import { deriveChatTitle, titleAfterSend, adoptGeneratedTitle } from '../../shared/chat-title';
import { STOPPED_SENDER, CODE_TASK_SENDER } from '../../shared/chat-labels';
import { WIRE_CODE_TASK_MODE } from '../../shared/legacy-wire-names';
import { codeTaskStartFailure, failedReply, failureCopy, isChatModelRefusal } from '../../shared/failure-copy';
import { startFailureText } from '../lib/task-start-failure';
import { t as sharedT } from '../../shared/i18n';
import '../i18n/chat';
import { t } from '../i18n';
import { planRegenerate, resendOutcome, type ResendOutcome } from '../../shared/regenerate';
import { finishedToolCall, pendingToolCall, resultSlot, settleReply } from '../../shared/tool-call-state';
import { mergeTranscripts } from '../../shared/transcript-merge';
import { answerInFlight, declineOnStop, declinedOnStop } from '../../shared/stop-approvals';
import { contextMeterFromEvent, utf8Bytes } from '../../shared/context-meter';
import { isRouteTarget } from '../../shared/route-target';
import { fallbacksFromMeta, staleRolesOf } from '../../shared/route-fallbacks';
import { staleRolesSentence } from '../lib/route-fallback-note';
import { replyExtrasFromUsage } from '../lib/reply-stats';
import {
  answersBeforeRegenerate, branchesBeforeEdit, entriesFor, messageFromEntry, selectAnswer, selectBranch, withStoredAnswers,
  type VariantSource,
} from '../../shared/transcript-variants';
import type { ChatMeta, HistoryEntry, Message, ReplyPause, ToolCallView } from '../../shared/types';
import { metaFields, requestFields, type ChatModelChoice } from '../lib/chat-model-choice';
import { useOpenApprovals } from './open-approvals';
import { markChatStreaming } from './streaming-state';
import type { ChatRow } from './workspace';
import { useWorkspace } from './workspace';

// Phase 2 chat: the legacy send path (POST /api/chat, SSE) and transcript store (GET/POST
// /api/chats/:id/history), with the legacy pure helpers for Regenerate / Edit & re-run variants,
// Retry, saved-change records and failure copy. One open chat at a time.

export const uid = () => `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
const TOOL_RESULT_LIMIT = 4000;

/** `files` and `turnImageIds` are the message's attachments (shown on it, and the pictures the model looks at). */
interface Turn { /** C11: toolsets added for this message only, from the composer's Tools list. */ toolboxes?: string[]; resend?: ResendOutcome; variantOf?: VariantSource; files?: string[]; turnImageIds?: string[]; /** C27: a one-line note shown with the reply (a Task that fell back to Chat). */ notice?: string | null; /** C28: one reviewed skill version for this message (`skill_<id>@<sha256>`); Retry, Regenerate and Edit send the same one again. */ skill?: SkillPin }

/** `chatId` is the open chat (a fresh id for a new one); `existing` says the server already has it. */
// A reload or tab close aborts the in-flight request; that is not a network failure and must not be written into the chat as one.
let pageUnloading = false;
if (typeof window !== 'undefined') window.addEventListener('pagehide', () => { pageUnloading = true; });

/** The pin a sent message carried, in the shape `send` takes. */
const pinOf = (m: Message): { skill?: SkillPin } => { const pin = storablePin(m.skill); return pin ? { skill: pin as SkillPin } : {}; };

/** `modelChoice` (#223) is the model chosen for this chat (a free chat, `perChatModel` on): every turn sends it and the chat's saved record keeps it. Null sends and saves nothing. */
export function useChat(chatId: string, chat: ChatRow | null, existing: boolean, projectId: string | null, modelChoice: ChatModelChoice | null = null) {
  const { upsertChat, patchChat } = useWorkspace();
  const home = chat?.projectId ?? projectId;
  const [messages, setMessagesState] = useState<Message[]>([]);
  const [loading, setLoading] = useState(false);
  const [streaming, setStreaming] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [historyFailed, setHistoryFailed] = useState(false);
  const historyFailedRef = useRef(false);
  const ref = useRef<Message[]>([]);
  const revision = useRef<string | null>(null);
  const saves = useRef<Promise<void>>(Promise.resolve());
  const abort = useRef<AbortController | null>(null);
  // The reply this tab is streaming right now: Stop declines the approval cards of this reply only.
  const streamingReply = useRef<string | null>(null);
  const loadedFor = useRef<string | null>(null);
  const chatRef = useRef(chat);
  chatRef.current = chat;
  const choiceRef = useRef(modelChoice);
  choiceRef.current = modelChoice;
  // The background source sync waits while a reply is coming in (use-source-sync.ts).
  useEffect(() => { markChatStreaming(chatId, streaming); return () => markChatStreaming(chatId, false); }, [chatId, streaming]);

  const setMessages = useCallback((next: Message[] | ((prev: Message[]) => Message[])) => {
    ref.current = typeof next === 'function' ? next(ref.current) : next;
    setMessagesState(ref.current);
  }, []);
  const patchReply = useCallback((id: string, patch: Partial<Message> | ((m: Message) => Message)) => {
    setMessages((prev) => prev.map((m) => (m.id === id ? (typeof patch === 'function' ? patch(m) : { ...m, ...patch }) : m)));
  }, [setMessages]);

  // Load the transcript when another chat opens. A chat created by this hook's own send keeps its messages.
  useEffect(() => {
    if (loadedFor.current === chatId) return;
    abort.current?.abort();
    loadedFor.current = chatId;
    revision.current = null;
    historyFailedRef.current = false;
    setHistoryFailed(false);
    setSaveError(null);
    if (!existing) { setLoading(false); setMessages([]); return; }
    let live = true;
    setLoading(true);
    setMessages([]);
    fetchChatHistoryRevision(chatId)
      .then(({ history, revision: rev }) => {
        if (!live) return;
        revision.current = rev;
        setMessages(withStoredAnswers(history.map((h) => messageFromEntry(h, uid())), uid));
      })
      // The history is unknown, so nothing may be saved over it (a send would overwrite the stored chat).
      .catch(() => { if (live) { historyFailedRef.current = true; setHistoryFailed(true); setSaveError(t('chat.loadFailed')); } })
      .finally(() => { if (live) setLoading(false); });
    return () => { live = false; };
  }, [chatId, existing, setMessages]);

  useEffect(() => () => abort.current?.abort(), []);

  // Only the chat that is open is saved: a reply that ends after the person switched chats must not write its transcript under the old id.
  const persist = useCallback((id: string, msgs: Message[]) => {
    if (loadedFor.current !== id) return;
    if (historyFailedRef.current) return;
    const run = async () => {
      let next = entriesFor(msgs);
      for (let attempt = 0; attempt < 3; attempt++) {
        const result = await saveChatHistory(id, next, revision.current);
        if (result.ok) { revision.current = result.revision; setSaveError(null); return; }
        // Another device saved first: merge (nothing either side wrote is dropped) and save that.
        revision.current = result.conflict.revision;
        const merged = mergeTranscripts(result.conflict.history, next);
        if (merged !== next) {
          next = merged;
          if (loadedFor.current === id) setMessages(withStoredAnswers(merged.map((h) => messageFromEntry(h, uid())), uid));
        }
      }
      // Three conflicts in a row: nothing was saved. Throwing reaches the save error line below.
      throw new Error('conflict');
    };
    saves.current = saves.current.then(run).catch(() => setSaveError(t('chat.saveFailed')));
  }, [setMessages]);

  const send = useCallback(async (text: string, base?: Message[], turn: Turn = {}) => {
    // A stream in flight (its controller registered below, before any await) blocks a second send; the render-time `streaming` is stale here.
    if (abort.current && !abort.current.signal.aborted) return;
    // A chat whose history failed to load is not sent to: a save would overwrite the stored transcript.
    if (historyFailedRef.current) { setSaveError(t('chat.loadFailed')); return; }
    const before = base ?? ref.current;
    const variantFields = turn.variantOf?.kind === 'answer' ? answersBeforeRegenerate(turn.variantOf.user, turn.variantOf.reply)
      : turn.variantOf?.kind === 'branch' ? branchesBeforeEdit(turn.variantOf.user, turn.variantOf.tail) : {};
    const sentImages = turnImageIdsToSend(turn.turnImageIds);
    // The attachments stay on the message in this session, so Retry, Regenerate and Edit send them again.
    const sentPin = storablePin(turn.skill);
    const userMsg: Message = { id: uid(), role: 'user', content: text, ...(sentPin ? { skill: sentPin } : {}), ...(sentImages.length ? { turnImageIds: sentImages } : {}), ...(turn.files?.length ? { files: turn.files } : {}), ...variantFields };
    const history = modelHistory(before);
    const replyId = uid();
    loadedFor.current = chatId;
    setMessages([...before, userMsg, { id: replyId, role: 'assistant', content: '', reasoning: '', toolCalls: [], ...(turn.notice ? { warning: turn.notice } : {}) }]);
    persist(chatId, [...before, userMsg]);
    const sentAt = Date.now();
    const prior = ref.current;
    // #223: the chat's own model choice, read now so a pick made while an earlier turn streams applies from this turn.
    const modelPick = choiceRef.current;
    const controller = new AbortController();
    abort.current = controller;
    streamingReply.current = replyId;
    setStreaming(true);
    await upsertChat(home, chatId, (meta) => meta
      ? { ...meta, ...(modelPick ? metaFields(modelPick, meta) : {}), title: titleAfterSend(meta.title, prior, base, text), preview: text.slice(0, 200), updatedAt: sentAt }
      : { id: chatId, title: deriveChatTitle(text), preview: text.slice(0, 200), updatedAt: sentAt, createdAt: sentAt, ...(modelPick ? metaFields(modelPick, undefined) : {}) }).catch(() => undefined);

    const startedAt = Date.now();
    let acc = '';
    let reasoning = '';
    let settled = false;
    const tools: ToolCallView[] = [];
    const settle = () => {
      if (settled) return;
      settled = true;
      setStreaming(false);
      if (abort.current === controller) abort.current = null;
      if (streamingReply.current === replyId) streamingReply.current = null;
      setMessages((prev) => prev.map((m) => (m.id === replyId ? settleReply({ ...m, processingStatus: undefined }) : m)));
      persist(chatId, ref.current);
    };
    // The composer's Web chip adds the web-search toolbox for this turn, when the server offers it to this account.
    // The Tools list (C11) adds more for this message only. The list is read only when one of them is wanted, and the server filters it again.
    let turnToolboxes: string[] = [];
    const wanted = [...(readPref('webSearch', false) ? ['web-search'] : []), ...(turn.toolboxes ?? [])];
    if (wanted.length) {
      try { turnToolboxes = turnBoxesFor(text, (await fetchPermittedTools(home, 'chat')).boxes, wanted); } catch { /* the reply still goes out without them */ }
    }
    try {
      for await (const ev of streamChat({ spaceId: home || 'free', message: text, history, projectId: home, chatId, mode: 'chat', turnImageIds: sentImages,
        ...(turnToolboxes.length ? { turnToolboxes } : {}),
        ...(turn.skill ? { skill: turn.skill } : {}),
        ...requestFields(modelPick),
        ...(turn.resend ? { resend: turn.resend } : {}) }, controller.signal)) {
        if (settled && ev.type !== 'title') continue;
        // #778: where this reply was served (this device or the cloud) and why. Its own check, since the same event also names the model.
        if (ev.type === 'meta' && isRouteTarget(ev.routing)) {
          patchReply(replyId, { routeTarget: { route: ev.routing.route, reason: ev.routing.reason, ...(typeof ev.routing.detail === 'string' ? { detail: ev.routing.detail } : {}) }, routePending: undefined });
        }
        if (ev.type === 'status' && ev.text) patchReply(replyId, { processingStatus: ev.text });
        else if (ev.type === 'meta' && ev.model) {
          // #3505: roles whose saved model is gone answered with another model; read defensively (an older server sends none).
          const fallbacks = fallbacksFromMeta(ev);
          patchReply(replyId, { senderLabel: ev.route ? `Auto (${ev.route}) · ${ev.model}` : ev.model, routingDecision: ev.routingDecision, ...(fallbacks.length ? { routeFallbacks: fallbacks } : {}) });
        }
        else if (ev.type === 'route_pending' && typeof ev.id === 'string') patchReply(replyId, { routePending: { id: ev.id, flag: (typeof ev.flag === 'string' ? ev.flag : 'unavailable') as NonNullable<Message['routePending']>['flag'] } });
        else if (ev.type === 'warning' && ev.text) patchReply(replyId, { warning: ev.text });
        else if (ev.type === 'reasoning' && ev.text) { reasoning += ev.text; patchReply(replyId, { reasoning, processingStatus: undefined }); }
        else if (ev.type === 'preamble' && ev.text) {
          const at = acc.lastIndexOf(ev.text);
          if (at >= 0) acc = acc.slice(0, at) + acc.slice(at + ev.text.length);
          reasoning += (reasoning ? '\n\n' : '') + ev.text.trim();
          patchReply(replyId, { content: acc.trimStart(), reasoning });
        } else if (ev.type === 'delta' && ev.text) { acc += ev.text; patchReply(replyId, { content: acc, processingStatus: undefined }); }
        else if (ev.type === 'tool') {
          const at = typeof ev.index === 'number' ? ev.index : tools.length;
          tools[at] = { name: ev.name || 'tool', args: ev.args || '', status: 'running' };
          patchReply(replyId, { toolCalls: tools.filter(Boolean).map((c) => ({ ...c })) });
        } else if (ev.type === 'tool_pending') {
          notifyIfAway(t('chat.notify.approvalTitle'), t('chat.notify.approvalBody'), `approval-${chatId}`, 'approvalNeeded');
          const at = typeof ev.index === 'number' ? ev.index : Math.max(0, tools.length - 1);
          tools[at] = pendingToolCall(ev);
          patchReply(replyId, { toolCalls: tools.filter(Boolean).map((c) => ({ ...c })) });
        } else if (ev.type === 'tool_result' && ev.name) {
          const done = resultSlot(tools, typeof ev.index === 'number' ? ev.index : undefined, ev.name);
          const chip = finishedToolCall(done >= 0 ? tools[done] : undefined, { name: ev.name, text: ev.text, applied: ev.applied === true, target: ev.target, declined: ev.declined === true, notRun: ev.notRun === true, public: ev.public === true }, TOOL_RESULT_LIMIT);
          if (done >= 0) tools[done] = chip; else tools.push(chip);
          patchReply(replyId, { toolCalls: tools.filter(Boolean).map((c) => ({ ...c })) });
        } else if (ev.type === 'context') {
          // The server's measure of how full the chat's memory is, kept on this reply for the context meter (never saved).
          const meter = contextMeterFromEvent(ev);
          if (meter) patchReply(replyId, (m) => ({ ...m, contextMeter: { meter, replyBytes: utf8Bytes(m.content) } }));
        } else if (ev.type === 'route_remembered') {
          // The chat's routing flags the server just saved (#778): kept on the open chat, so the next message sees them.
          const patch: Partial<ChatMeta> = {};
          if (typeof ev.forceLocal === 'boolean') patch.forceLocal = ev.forceLocal;
          if (typeof ev.allowCloud === 'boolean') patch.allowCloud = ev.allowCloud;
          if (Object.keys(patch).length) {
            const row = chatRef.current;
            if (row) void patchChat(row, patch).catch(() => undefined);
            else void upsertChat(home, chatId, (meta) => ({ ...(meta ?? { id: chatId, title: deriveChatTitle(text), updatedAt: sentAt }), ...patch })).catch(() => undefined);
          }
        } else if (ev.type === 'tools_scope') patchReply(replyId, { toolScope: ev.text || undefined, toolScopeBoxes: ev.boxes });
        else if (ev.type === 'skills_scope') patchReply(replyId, { skillScope: ev.text || undefined });
        else if (ev.type === 'telemetry') {
          // The first word's wait arrives before the usage totals do; the speed line shows it as soon as it is known.
          const first = typeof ev.timeToFirstToken === 'number' && Number.isFinite(ev.timeToFirstToken) && ev.timeToFirstToken >= 0 ? ev.timeToFirstToken : null;
          if (first !== null) patchReply(replyId, (m) => ({ ...m, replyExtras: { firstTokenSeconds: first, mtpRate: m.replyExtras?.mtpRate ?? null } }));
        } else if (ev.type === 'ui' && typeof ev.uiId === 'string') patchReply(replyId, { ui: { uiId: ev.uiId, spec: ev.spec } });
        else if (ev.type === 'sources' && Array.isArray(ev.sources)) patchReply(replyId, { sources: ev.sources });
        else if (ev.type === 'usage') {
          const extras = replyExtrasFromUsage(ev);
          if (extras) patchReply(replyId, { replyExtras: extras });
          patchReply(replyId, { stats: { promptTokens: ev.promptTokens ?? undefined, completionTokens: ev.completionTokens ?? undefined, totalTokens: ev.totalTokens ?? undefined, tokensPerSecond: ev.tokensPerSecond ?? undefined, elapsedMs: Date.now() - startedAt } });
        } else if (ev.type === 'paused') {
          const applied = typeof ev.applied === 'number' && Number.isInteger(ev.applied) && ev.applied >= 0 ? ev.applied : 0;
          const pause: ReplyPause = ev.reason === 'declined' ? { reason: 'declined', applied, declined: declinedNames(ev.declined) }
            : ev.reason === 'sensitive-tool-result' ? { reason: 'sensitive', applied } : { reason: 'supervision', applied };
          patchReply(replyId, { paused: pause });
        } else if (ev.type === 'title' && typeof ev.title === 'string') {
          const first = before.find((m) => m.role === 'user')?.content ?? text;
          const generated = ev.title;
          const row = chatRef.current;
          if (row) {
            const title = adoptGeneratedTitle(row.title, first, generated);
            if (title) void patchChat(row, { title }).catch(() => undefined);
          } else {
            void upsertChat(home, chatId, (meta) => {
              const title = meta ? adoptGeneratedTitle(meta.title, first, generated) : null;
              return { ...(meta ?? { id: chatId, title: deriveChatTitle(text), updatedAt: sentAt }), ...(title ? { title } : {}) };
            }).catch(() => undefined);
          }
        } else if (ev.type === 'error') {
          throw Object.assign(new Error(ev.text || t('chat.generationFailed')), typeof ev.code === 'string' ? { code: ev.code } : {});
        } else if (ev.type === 'done') {
          settle();
          if (!controller.signal.aborted) notifyIfAway(t('chat.notify.readyTitle'), t('chat.notify.readyBody'), `reply-${chatId}`, 'replyFinished');
        }
      }
    } catch (err) {
      if (!settled) {
        if (pageUnloading) {
          // The page is going away mid-reply: keep the partial text and mark it cut off (Continue / Retry), not a network error.
          patchReply(replyId, (m) => ({ ...m, interrupted: true }));
        } else if (controller.signal.aborted) {
          // Stop: keep what streamed in, marked stopped, never an error (#1784).
          // The stored sender stays the language-neutral token; the sender line words it when drawn (senderLabelText).
          patchReply(replyId, (m) => (m.content ? { ...m, stopped: true } : { ...m, senderLabel: STOPPED_SENDER }));
        } else {
          // #3505: the 409 `auto_roles_stale` (every Automatic role names a model that is gone) is worded here, in the interface language, with a way to the roles.
          const stale = staleRolesOf(err);
          patchReply(replyId, (m) => (stale ? failedReply(m, staleRolesSentence(stale.missing), 'auto-roles') : failedReply(m, failureCopy(err, sharedT, Boolean(m.content.trim())), isChatModelRefusal(err) && choiceRef.current ? 'chat-model' : undefined)));
          notifyIfAway(t('chat.notify.failedTitle'), t('chat.notify.failedBody'), `reply-${chatId}`, 'replyFinished');
        }
      }
    } finally {
      settle();
    }
  }, [chatId, home, patchChat, patchReply, persist, setMessages, upsertChat]);

  /** Stop: start a deny post for each approval card the streaming reply waits on (not for one whose answer is already on its way),
   *  mark those cards declined, then abort the stream. The posts are not waited for, and one that fails is ignored. */
  const stop = useCallback(() => {
    const replyId = streamingReply.current;
    const declined = replyId ? declineOnStop(ref.current.find((m) => m.id === replyId), (id) => decideToolApproval(id, 'deny')) : [];
    if (replyId && declined.length) patchReply(replyId, (m) => ({ ...m, toolCalls: m.toolCalls?.map((c) => (c.approvalId && declined.includes(c.approvalId) ? { ...c, status: 'denied' as const } : c)) }));
    abort.current?.abort();
  }, [patchReply]);

  /** C27: a Task turn. Starts a code task through /api/chat (the server guards administrator, harness switch and project) and shows it as a
   *  task card in the reply. A refusal is a failed reply with Retry; it is never quietly run as a Chat turn. */
  const sendTask = useCallback(async (text: string, repository: string, projectId: string, base?: Message[]) => {
    if (streaming || abort.current) return;
    const before = base ?? ref.current;
    const replyId = uid();
    loadedFor.current = chatId;
    setMessages([...before, { id: uid(), role: 'user', content: text }, { id: replyId, role: 'assistant', content: '', senderLabel: CODE_TASK_SENDER, processingStatus: t('chat.taskStarting') }]);
    setStreaming(true);
    const sentAt = Date.now();
    await upsertChat(projectId, chatId, (meta) => meta
      ? { ...meta, preview: text.slice(0, 200), updatedAt: sentAt, mode: WIRE_CODE_TASK_MODE }
      : { id: chatId, title: deriveChatTitle(text), preview: text.slice(0, 200), updatedAt: sentAt, createdAt: sentAt, mode: WIRE_CODE_TASK_MODE }).catch(() => undefined);
    persist(chatId, ref.current.slice(0, -1));
    let patch: Partial<Message>;
    try {
      const task = await startCodeTask({ projectId, chatId, repository, message: text });
      const repo = task.repository || repository;
      patch = { content: task.branch ? t('chat.taskStartedBranch', { repo, branch: task.branch }) : t('chat.taskStarted', { repo }), coworkTask: { projectId, taskId: task.taskId, repository: repo }, processingStatus: undefined };
    } catch (err) {
      patch = codeTaskStartFailure(startFailureText(err), repository);
    }
    setStreaming(false);
    patchReply(replyId, patch);
    persist(chatId, ref.current);
  }, [chatId, patchReply, persist, setMessages, streaming, upsertChat]);

  /** Retry a failed or interrupted last reply: re-run the same user turn. */
  const retry = useCallback((messageId: string) => {
    const msgs = ref.current;
    const index = msgs.findIndex((m) => m.id === messageId && (m.error || m.interrupted || m.stopped));
    if (streaming || index !== msgs.length - 1 || index < 1 || msgs[index - 1].role !== 'user') return;
    const prompt = msgs[index - 1];
    // A task that did not start is retried as a task, never as a chat turn.
    if (msgs[index].coworkRepository && home) { void sendTask(prompt.content, msgs[index].coworkRepository!, home, rerunBase(msgs, index)); return; }
    void send(prompt.content, rerunBase(msgs, index), { resend: resendOutcome('retry', msgs[index]), files: prompt.files, turnImageIds: prompt.turnImageIds, ...pinOf(prompt) });
  }, [home, send, sendTask, streaming]);

  /** "Retry as a new task" on a task card: the same message, the same repository, a new task. */
  const rerunTask = useCallback((text: string, repository: string) => { if (home) void sendTask(text, repository, home); }, [home, sendTask]);

  /** Continue a reply that was cut off (interrupted or stopped): the legacy "Continue" prompt. */
  const continueReply = useCallback(() => { if (!streaming) void send(sharedT('chat.interrupted.continuePrompt')); }, [send, streaming]);

  /** Regenerate the last reply; the replaced answer stays as a stored variant. */
  const regenerate = useCallback((messageId: string) => {
    const msgs = ref.current;
    const plan = planRegenerate(msgs, messageId);
    if (streaming || !plan) return;
    void send(plan.userText, plan.base, { files: msgs[msgs.length - 2].files, turnImageIds: plan.turnImageIds, ...(plan.skill ? { skill: plan.skill as SkillPin } : {}), resend: resendOutcome('regenerate', msgs[msgs.length - 1]), variantOf: { kind: 'answer', user: msgs[msgs.length - 2], reply: msgs[msgs.length - 1] } });
  }, [send, streaming]);

  /** Edit a sent message and re-run from there; the old version stays as a stored branch. */
  const editAndRerun = useCallback((messageId: string, nextText: string) => {
    const msgs = ref.current;
    const index = msgs.findIndex((m) => m.id === messageId);
    const text = nextText.trim();
    if (streaming || index < 0 || msgs[index].role !== 'user' || !text) return;
    void send(text, editBase(msgs, index), { files: msgs[index].files, turnImageIds: msgs[index].turnImageIds, ...pinOf(msgs[index]), variantOf: { kind: 'branch', user: msgs[index], tail: msgs.slice(index + 1) } });
  }, [send, streaming]);

  const showVariant = useCallback((pick: (msgs: Message[]) => Message[] | null) => {
    if (streaming) return;
    const updated = pick(ref.current);
    if (!updated) return;
    setMessages(updated);
    persist(chatId, updated);
  }, [chatId, persist, setMessages, streaming]);
  const chooseAnswer = useCallback((userId: string, next: number) => showVariant((msgs) => { const i = msgs.findIndex((m) => m.id === userId); return i < 0 ? null : selectAnswer(msgs, i, next); }), [showVariant]);
  const chooseVersion = useCallback((userId: string, next: number) => showVariant((msgs) => { const i = msgs.findIndex((m) => m.id === userId); return i < 0 ? null : selectBranch(msgs, i, next, uid); }), [showVariant]);

  /** Answer a write tool's approval card in place. */
  const decideTool = useCallback(async (replyId: string, approvalId: string, decision: 'approve' | 'deny' | 'approve_all') => {
    // A card Stop declined is not answered afterwards. While an answer is on its way, Stop leaves its card alone.
    if (declinedOnStop.has(approvalId) || answerInFlight.has(approvalId)) return;
    answerInFlight.add(approvalId);
    try { await decideToolApproval(approvalId, decision); } finally { answerInFlight.delete(approvalId); }
    patchReply(replyId, (m) => ({ ...m, toolCalls: m.toolCalls?.map((c) => (c.approvalId === approvalId ? { ...c, status: decision === 'deny' ? 'denied' : 'running' } : c)) }));
  }, [patchReply]);

  /** Answer the "this looks sensitive" routing question. */
  const decideRouting = useCallback(async (replyId: string, id: string, decision: 'cloud' | 'local') => {
    await decideRoute(id, decision, false);
    patchReply(replyId, { routePending: undefined });
  }, [patchReply]);

  // C7: a question waiting for an answer after a reload, or in another tab or on another device.
  const approvalsElsewhere = useOpenApprovals({
    chatId, existing, streaming, loading, messages: () => ref.current,
    adopt: useCallback((history: HistoryEntry[], rev: string | null) => {
      revision.current = rev;
      setMessages(withStoredAnswers(history.map((h) => messageFromEntry(h, uid())), uid));
    }, [setMessages]),
  });

  return { chatId, messages, loading, streaming, saveError, historyFailed, approvalsElsewhere, send, sendTask, rerunTask, stop, retry, continueReply, regenerate, editAndRerun, chooseAnswer, chooseVersion, decideTool, decideRouting };
}
