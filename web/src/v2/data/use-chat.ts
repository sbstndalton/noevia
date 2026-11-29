import { useCallback, useEffect, useRef, useState } from 'react';
import { decideRoute, decideToolApproval, fetchChatHistoryRevision, fetchPermittedTools, saveChatHistory, streamChat } from '../../api';
import { turnBoxesFor } from '../../tool-catalogue';
import { notifyIfAway } from '../../components/notifications/notify';
import { readPref } from '../lib/persist';
import { declinedNames, editBase, modelHistory, rerunBase } from '../../applied-writes';
import { deriveChatTitle, titleAfterSend, adoptGeneratedTitle } from '../../chat-title';
import { STOPPED_SENDER } from '../../chat-labels';
import { failedReply, failureCopy } from '../../failure-copy';
import { t } from '../../i18n';
import { planRegenerate, resendOutcome, type ResendOutcome } from '../../regenerate';
import { finishedToolCall, pendingToolCall, resultSlot, settleReply } from '../../tool-call-state';
import { mergeTranscripts } from '../../transcript-merge';
import {
  answersBeforeRegenerate, branchesBeforeEdit, entriesFor, messageFromEntry, selectAnswer, selectBranch, withStoredAnswers,
  type VariantSource,
} from '../../transcript-variants';
import type { Message, ReplyPause, ToolCallView } from '../../types';
import type { ChatRow } from './workspace';
import { useWorkspace } from './workspace';

// Phase 2 chat: the legacy send path (POST /api/chat, SSE) and transcript store (GET/POST
// /api/chats/:id/history), with the legacy pure helpers for Regenerate / Edit & re-run variants,
// Retry, saved-change records and failure copy. One open chat at a time.

export const uid = () => `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
const TOOL_RESULT_LIMIT = 4000;

interface Turn { resend?: ResendOutcome; variantOf?: VariantSource }

/** `chatId` is the open chat (a fresh id for a new one); `existing` says the server already has it. */
// A reload or tab close aborts the in-flight request; that is not a network failure and must not be written into the chat as one.
let pageUnloading = false;
if (typeof window !== 'undefined') window.addEventListener('pagehide', () => { pageUnloading = true; });

export function useChat(chatId: string, chat: ChatRow | null, existing: boolean, projectId: string | null) {
  const { upsertChat, patchChat } = useWorkspace();
  const home = chat?.projectId ?? projectId;
  const [messages, setMessagesState] = useState<Message[]>([]);
  const [loading, setLoading] = useState(false);
  const [streaming, setStreaming] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const ref = useRef<Message[]>([]);
  const revision = useRef<string | null>(null);
  const saves = useRef<Promise<void>>(Promise.resolve());
  const abort = useRef<AbortController | null>(null);
  const loadedFor = useRef<string | null>(null);
  const chatRef = useRef(chat);
  chatRef.current = chat;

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
    setSaveError(null);
    if (!existing) { setMessages([]); return; }
    let live = true;
    setLoading(true);
    setMessages([]);
    fetchChatHistoryRevision(chatId)
      .then(({ history, revision: rev }) => {
        if (!live) return;
        revision.current = rev;
        setMessages(withStoredAnswers(history.map((h) => messageFromEntry(h, uid())), uid));
      })
      .catch(() => { if (live) setSaveError('This chat could not be loaded.'); })
      .finally(() => { if (live) setLoading(false); });
    return () => { live = false; };
  }, [chatId, existing, setMessages]);

  useEffect(() => () => abort.current?.abort(), []);

  const persist = useCallback((id: string, msgs: Message[]) => {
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
    };
    saves.current = saves.current.then(run).catch(() => setSaveError('The chat did not save. Your next message saves it again.'));
  }, [setMessages]);

  const send = useCallback(async (text: string, base?: Message[], turn: Turn = {}) => {
    if (abort.current && !abort.current.signal.aborted && streaming) return;
    const before = base ?? ref.current;
    const variantFields = turn.variantOf?.kind === 'answer' ? answersBeforeRegenerate(turn.variantOf.user, turn.variantOf.reply)
      : turn.variantOf?.kind === 'branch' ? branchesBeforeEdit(turn.variantOf.user, turn.variantOf.tail) : {};
    const userMsg: Message = { id: uid(), role: 'user', content: text, ...variantFields };
    const history = modelHistory(before);
    const replyId = uid();
    loadedFor.current = chatId;
    setMessages([...before, userMsg, { id: replyId, role: 'assistant', content: '', reasoning: '', toolCalls: [] }]);
    persist(chatId, [...before, userMsg]);
    const sentAt = Date.now();
    const prior = ref.current;
    await upsertChat(home, chatId, (meta) => meta
      ? { ...meta, title: titleAfterSend(meta.title, prior, base, text), preview: text.slice(0, 200), updatedAt: sentAt }
      : { id: chatId, title: deriveChatTitle(text), preview: text.slice(0, 200), updatedAt: sentAt, createdAt: sentAt }).catch(() => undefined);

    const controller = new AbortController();
    abort.current = controller;
    setStreaming(true);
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
      setMessages((prev) => prev.map((m) => (m.id === replyId ? settleReply({ ...m, processingStatus: undefined }) : m)));
      persist(chatId, ref.current);
    };
    // The composer's Web chip adds the web-search toolbox for this turn, when the server offers it to this account.
    let turnToolboxes: string[] = [];
    if (readPref('webSearch', false)) {
      try { turnToolboxes = turnBoxesFor(text, (await fetchPermittedTools(home, 'chat')).boxes, ['web-search']); } catch { /* the reply still goes out without it */ }
    }
    try {
      for await (const ev of streamChat({ spaceId: home || 'free', message: text, history, projectId: home, chatId, mode: 'chat', turnImageIds: [],
        ...(turnToolboxes.length ? { turnToolboxes } : {}),
        ...(turn.resend ? { resend: turn.resend } : {}) }, controller.signal)) {
        if (settled && ev.type !== 'title') continue;
        if (ev.type === 'status' && ev.text) patchReply(replyId, { processingStatus: ev.text });
        else if (ev.type === 'meta' && ev.model) patchReply(replyId, { senderLabel: ev.route ? `Auto (${ev.route}) · ${ev.model}` : ev.model, routingDecision: ev.routingDecision });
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
          notifyIfAway('Approval needed', 'A tool is waiting for you in noevia.', `approval-${chatId}`, 'approvalNeeded');
          const at = typeof ev.index === 'number' ? ev.index : Math.max(0, tools.length - 1);
          tools[at] = pendingToolCall(ev);
          patchReply(replyId, { toolCalls: tools.filter(Boolean).map((c) => ({ ...c })) });
        } else if (ev.type === 'tool_result' && ev.name) {
          const done = resultSlot(tools, typeof ev.index === 'number' ? ev.index : undefined, ev.name);
          const chip = finishedToolCall(done >= 0 ? tools[done] : undefined, { name: ev.name, text: ev.text, applied: ev.applied === true, target: ev.target, declined: ev.declined === true, notRun: ev.notRun === true, public: ev.public === true }, TOOL_RESULT_LIMIT);
          if (done >= 0) tools[done] = chip; else tools.push(chip);
          patchReply(replyId, { toolCalls: tools.filter(Boolean).map((c) => ({ ...c })) });
        } else if (ev.type === 'ui' && typeof ev.uiId === 'string') patchReply(replyId, { ui: { uiId: ev.uiId, spec: ev.spec } });
        else if (ev.type === 'sources' && Array.isArray(ev.sources)) patchReply(replyId, { sources: ev.sources });
        else if (ev.type === 'usage') {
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
          throw Object.assign(new Error(ev.text || 'Generation failed'), typeof ev.code === 'string' ? { code: ev.code } : {});
        } else if (ev.type === 'done') {
          settle();
          if (!controller.signal.aborted) notifyIfAway('Reply ready', 'noevia finished answering.', `reply-${chatId}`, 'replyFinished');
        }
      }
    } catch (err) {
      if (!settled) {
        if (pageUnloading) {
          // The page is going away mid-reply: keep the partial text and mark it cut off (Continue / Retry), not a network error.
          patchReply(replyId, (m) => ({ ...m, interrupted: true }));
        } else if (controller.signal.aborted) {
          // Stop: keep what streamed in, marked stopped, never an error (#1784).
          patchReply(replyId, (m) => (m.content ? { ...m, stopped: true } : { ...m, senderLabel: STOPPED_SENDER }));
        } else {
          patchReply(replyId, (m) => failedReply(m, failureCopy(err, t, Boolean(m.content.trim()))));
          notifyIfAway('Reply failed', 'noevia could not finish answering.', `reply-${chatId}`, 'replyFinished');
        }
      }
    } finally {
      settle();
    }
  }, [chatId, home, patchChat, patchReply, persist, setMessages, streaming, upsertChat]);

  const stop = useCallback(() => abort.current?.abort(), []);

  /** Retry a failed or interrupted last reply: re-run the same user turn. */
  const retry = useCallback((messageId: string) => {
    const msgs = ref.current;
    const index = msgs.findIndex((m) => m.id === messageId && (m.error || m.interrupted || m.stopped));
    if (streaming || index !== msgs.length - 1 || index < 1 || msgs[index - 1].role !== 'user') return;
    void send(msgs[index - 1].content, rerunBase(msgs, index), { resend: resendOutcome('retry', msgs[index]) });
  }, [send, streaming]);

  /** Continue a reply that was cut off (interrupted or stopped): the legacy "Continue" prompt. */
  const continueReply = useCallback(() => { if (!streaming) void send(t('chat.interrupted.continuePrompt')); }, [send, streaming]);

  /** Regenerate the last reply; the replaced answer stays as a stored variant. */
  const regenerate = useCallback((messageId: string) => {
    const msgs = ref.current;
    const plan = planRegenerate(msgs, messageId);
    if (streaming || !plan) return;
    void send(plan.userText, plan.base, { resend: resendOutcome('regenerate', msgs[msgs.length - 1]), variantOf: { kind: 'answer', user: msgs[msgs.length - 2], reply: msgs[msgs.length - 1] } });
  }, [send, streaming]);

  /** Edit a sent message and re-run from there; the old version stays as a stored branch. */
  const editAndRerun = useCallback((messageId: string, nextText: string) => {
    const msgs = ref.current;
    const index = msgs.findIndex((m) => m.id === messageId);
    const text = nextText.trim();
    if (streaming || index < 0 || msgs[index].role !== 'user' || !text) return;
    void send(text, editBase(msgs, index), { variantOf: { kind: 'branch', user: msgs[index], tail: msgs.slice(index + 1) } });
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
    await decideToolApproval(approvalId, decision);
    patchReply(replyId, (m) => ({ ...m, toolCalls: m.toolCalls?.map((c) => (c.approvalId === approvalId ? { ...c, status: decision === 'deny' ? 'denied' : 'running' } : c)) }));
  }, [patchReply]);

  /** Answer the "this looks sensitive" routing question. */
  const decideRouting = useCallback(async (replyId: string, id: string, decision: 'cloud' | 'local') => {
    await decideRoute(id, decision, false);
    patchReply(replyId, { routePending: undefined });
  }, [patchReply]);

  return { chatId, messages, loading, streaming, saveError, send, stop, retry, continueReply, regenerate, editAndRerun, chooseAnswer, chooseVersion, decideTool, decideRouting };
}
