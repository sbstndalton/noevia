import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { decideRoute, decideToolApproval, fetchChatHistoryRevision } from '../../shared/api';
import { storablePin } from '../../shared/skill-pin-store';
import type { SkillPin } from '../../shared/api-contract';
import { editBase, rerunBase } from '../../shared/applied-writes';
import { canRetry } from '../lib/reply-retry';
import { t as sharedT } from '../../shared/i18n';
import '../i18n/chat';
import { t } from '../i18n';
import { planRegenerate, resendOutcome } from '../../shared/regenerate';
import { answerInFlight, declinedOnStop } from '../../shared/stop-approvals';
import { messageFromEntry, selectAnswer, selectBranch, withStoredAnswers } from '../../shared/transcript-variants';
import type { HistoryEntry, Message } from '../../shared/types';
import type { ChatModelChoice } from '../lib/chat-model-choice';
import { useOpenApprovals } from './open-approvals';
import {
  adoptChatStream,
  ensurePageHideListener,
  getChatStreamMessages,
  getChatStreamSnapshot,
  hasChatStream,
  isChatStreaming,
  isChatTooLong,
  patchChatStreamReply,
  persistChatStream,
  releaseChatViewer,
  replaceChatStreamMessages,
  retainChatViewer,
  runTranscriptSave,
  startChatStream,
  startTaskTurn,
  stopChatStream,
  subscribeChatStream,
  uid,
  type Turn,
} from './chat-streams';
import type { ChatRow } from './workspace';
import { useWorkspace } from './workspace';

// Phase 2 chat: the legacy send path (POST /api/chat, SSE) and transcript store (GET/POST
// /api/chats/:id/history), with the legacy pure helpers for Regenerate / Edit & re-run variants,
// Retry, saved-change records and failure copy. In-flight streams and saves run in chat-streams.ts
// so navigating away or switching chats never aborts or drops a reply.

export { uid };

/** The pin a sent message carried, in the shape `send` takes. */
const pinOf = (m: Message): { skill?: SkillPin } => { const pin = storablePin(m.skill); return pin ? { skill: pin as SkillPin } : {}; };

/** `modelChoice` (#223) is the model chosen for this chat (a free chat, `perChatModel` on): every turn sends it and the chat's saved record keeps it. Null sends and saves nothing. */
export function useChat(chatId: string, chat: ChatRow | null, existing: boolean, projectId: string | null, modelChoice: ChatModelChoice | null = null) {
  const { upsertChat, patchChat, findChat } = useWorkspace();
  const home = chat?.projectId ?? projectId;
  const [messagesState, setMessagesState] = useState<Message[]>([]);
  const [loadingState, setLoading] = useState(false);
  const [saveErrorState, setSaveError] = useState<string | null>(null);
  const [historyFailedState, setHistoryFailed] = useState(false);
  const historyFailedRef = useRef(false);
  const ref = useRef<Message[]>([]);
  const revBox = useRef<{ chatId: string; rev: string | null }>({ chatId, rev: null });
  const saves = useRef<Promise<void>>(Promise.resolve());
  const loadedFor = useRef<string | null>(null);
  const choiceRef = useRef(modelChoice);
  choiceRef.current = modelChoice;

  const subscribe = useCallback((listener: () => void) => subscribeChatStream(chatId, listener), [chatId]);
  const getSnapshot = useCallback(() => getChatStreamSnapshot(chatId), [chatId]);
  const streamSnap = useSyncExternalStore(subscribe, getSnapshot, () => null);
  // #311: the server will not save more of this chat, so it takes no more messages.
  const tooLong = useSyncExternalStore(subscribe, useCallback(() => isChatTooLong(chatId), [chatId]), () => false);

  const messages = streamSnap ? streamSnap.messages : messagesState;
  const streaming = streamSnap ? streamSnap.streaming : false;
  const saveError = streamSnap ? streamSnap.saveError : saveErrorState;
  const loading = streamSnap ? false : loadingState;
  const historyFailed = streamSnap ? false : historyFailedState;

  useEffect(() => {
    ensurePageHideListener();
    retainChatViewer(chatId);
    return () => { releaseChatViewer(chatId); };
  }, [chatId]);

  const setMessages = useCallback((next: Message[] | ((prev: Message[]) => Message[])) => {
    ref.current = typeof next === 'function' ? next(ref.current) : next;
    setMessagesState(ref.current);
  }, []);

  const currentMessages = useCallback(() => getChatStreamMessages(chatId) ?? ref.current, [chatId]);

  const patchReply = useCallback((targetChatId: string, id: string, patch: Partial<Message> | ((m: Message) => Message)) => {
    if (hasChatStream(targetChatId)) {
      patchChatStreamReply(targetChatId, id, patch);
      return;
    }
    if (loadedFor.current !== targetChatId) return;
    setMessages((prev) => prev.map((m) => (m.id === id ? (typeof patch === 'function' ? patch(m) : { ...m, ...patch }) : m)));
  }, [setMessages]);

  // Load the transcript when another chat opens. A chat created by this hook's own send or with a live background stream keeps its messages.
  useEffect(() => {
    if (loadedFor.current === chatId) return;
    loadedFor.current = chatId;
    const box = { chatId, rev: null as string | null };
    revBox.current = box;
    saves.current = Promise.resolve();
    historyFailedRef.current = false;
    setHistoryFailed(false);
    setSaveError(null);
    if (hasChatStream(chatId)) {
      setLoading(false);
      setMessages([]);
      return;
    }
    if (!existing) { setLoading(false); setMessages([]); return; }
    let live = true;
    setLoading(true);
    setMessages([]);
    fetchChatHistoryRevision(chatId)
      .then(({ history, revision: rev }) => {
        if (!live || hasChatStream(chatId)) return;
        box.rev = rev;
        setMessages(withStoredAnswers(history.map((h) => messageFromEntry(h, uid())), uid));
      })
      // The history is unknown, so nothing may be saved over it (a send would overwrite the stored chat).
      .catch(() => { if (live && !hasChatStream(chatId)) { historyFailedRef.current = true; setHistoryFailed(true); setSaveError(t('chat.loadFailed')); } })
      .finally(() => { if (live) setLoading(false); });
    return () => { live = false; };
  }, [chatId, existing, setMessages]);

  const persistLocal = useCallback((id: string, msgs: Message[]) => {
    if (historyFailedRef.current) return;
    if (hasChatStream(id)) { persistChatStream(id, msgs); return; }
    const box = revBox.current;
    saves.current = saves.current
      .then(() => runTranscriptSave({
        chatId: id,
        messages: msgs,
        getRevision: () => box.rev,
        setRevision: (rev) => { box.rev = rev; },
        onMerged: (merged) => { if (loadedFor.current === id) setMessages(merged); },
        onError: (err) => { if (loadedFor.current === id) setSaveError(err); },
      }))
      .catch(() => { if (loadedFor.current === id) setSaveError(t('chat.saveFailed')); });
  }, [setMessages]);

  const send = useCallback(async (text: string, base?: Message[], turn: Turn = {}) => {
    // A stream in flight (its controller registered in chat-streams before any await) blocks a second send; the render-time `streaming` is stale here.
    if (isChatStreaming(chatId)) return;
    // A chat whose history failed to load is not sent to: a save would overwrite the stored transcript.
    if (historyFailedRef.current) { setSaveError(t('chat.loadFailed')); return; }
    loadedFor.current = chatId;
    const box = revBox.current;
    await startChatStream({
      chatId,
      home,
      getChat: () => findChat(chatId),
      modelChoice: choiceRef.current,
      text,
      base,
      turn,
      fallbackMessages: ref.current,
      initialRevision: box.rev,
      initialSaveQueue: saves.current,
      getLatestInitialRevision: () => (box.chatId === chatId ? box.rev : null),
      upsertChat,
      patchChat,
    });
  }, [chatId, findChat, home, patchChat, upsertChat]);

  /** Stop: start a deny post for each approval card the streaming reply waits on (not for one whose answer is already on its way),
   *  mark those cards declined, then abort the stream. The posts are not waited for, and one that fails is ignored. */
  const stop = useCallback(() => {
    stopChatStream(chatId);
  }, [chatId]);

  /** C27: a Task turn. Starts a code task through /api/chat (the server guards administrator, harness switch and project) and shows it as a
   *  task card in the reply. A refusal is a failed reply with Retry; it is never quietly run as a Chat turn. */
  const sendTask = useCallback(async (text: string, repository: string, projectId: string, base?: Message[]) => {
    if (isChatStreaming(chatId)) return;
    if (historyFailedRef.current) { setSaveError(t('chat.loadFailed')); return; }
    loadedFor.current = chatId;
    const box = revBox.current;
    await startTaskTurn({
      chatId,
      projectId,
      text,
      repository,
      base,
      fallbackMessages: ref.current,
      initialRevision: box.rev,
      initialSaveQueue: saves.current,
      getLatestInitialRevision: () => (box.chatId === chatId ? box.rev : null),
      upsertChat,
    });
  }, [chatId, upsertChat]);

  /** Retry a failed, cut-off or empty last reply: re-run the same user turn. */
  const retry = useCallback((messageId: string) => {
    const msgs = currentMessages();
    const index = msgs.findIndex((m) => m.id === messageId && canRetry(m));
    if (isChatStreaming(chatId) || index !== msgs.length - 1 || index < 1 || msgs[index - 1].role !== 'user') return;
    const prompt = msgs[index - 1];
    // A task that did not start is retried as a task, never as a chat turn.
    if (msgs[index].coworkRepository && home) { void sendTask(prompt.content, msgs[index].coworkRepository!, home, rerunBase(msgs, index)); return; }
    void send(prompt.content, rerunBase(msgs, index), { resend: resendOutcome('retry', msgs[index]), files: prompt.files, turnImageIds: prompt.turnImageIds, ...pinOf(prompt) });
  }, [chatId, currentMessages, home, send, sendTask]);

  /** "Retry as a new task" on a task card: the same message, the same repository, a new task. */
  const rerunTask = useCallback((text: string, repository: string) => { if (home) void sendTask(text, repository, home); }, [home, sendTask]);

  /** Continue a reply that was cut off (interrupted or stopped): the legacy "Continue" prompt. */
  const continueReply = useCallback(() => { if (!isChatStreaming(chatId)) void send(sharedT('chat.interrupted.continuePrompt')); }, [chatId, send]);

  /** Regenerate the last reply; the replaced answer stays as a stored variant. */
  const regenerate = useCallback((messageId: string) => {
    const msgs = currentMessages();
    const plan = planRegenerate(msgs, messageId);
    if (isChatStreaming(chatId) || !plan) return;
    void send(plan.userText, plan.base, { files: msgs[msgs.length - 2].files, turnImageIds: plan.turnImageIds, ...(plan.skill ? { skill: plan.skill as SkillPin } : {}), resend: resendOutcome('regenerate', msgs[msgs.length - 1]), variantOf: { kind: 'answer', user: msgs[msgs.length - 2], reply: msgs[msgs.length - 1] } });
  }, [chatId, currentMessages, send]);

  /** Edit a sent message and re-run from there; the old version stays as a stored branch. */
  const editAndRerun = useCallback((messageId: string, nextText: string) => {
    const msgs = currentMessages();
    const index = msgs.findIndex((m) => m.id === messageId);
    const text = nextText.trim();
    if (isChatStreaming(chatId) || index < 0 || msgs[index].role !== 'user' || !text) return;
    void send(text, editBase(msgs, index), { files: msgs[index].files, turnImageIds: msgs[index].turnImageIds, ...pinOf(msgs[index]), variantOf: { kind: 'branch', user: msgs[index], tail: msgs.slice(index + 1) } });
  }, [chatId, currentMessages, send]);

  const showVariant = useCallback((pick: (msgs: Message[]) => Message[] | null) => {
    if (isChatStreaming(chatId)) return;
    const updated = pick(currentMessages());
    if (!updated) return;
    if (hasChatStream(chatId)) {
      replaceChatStreamMessages(chatId, updated);
      persistChatStream(chatId, updated);
    } else {
      setMessages(updated);
      persistLocal(chatId, updated);
    }
  }, [chatId, currentMessages, persistLocal, setMessages]);
  const chooseAnswer = useCallback((userId: string, next: number) => showVariant((msgs) => { const i = msgs.findIndex((m) => m.id === userId); return i < 0 ? null : selectAnswer(msgs, i, next); }), [showVariant]);
  const chooseVersion = useCallback((userId: string, next: number) => showVariant((msgs) => { const i = msgs.findIndex((m) => m.id === userId); return i < 0 ? null : selectBranch(msgs, i, next, uid); }), [showVariant]);

  /** Answer a write tool's approval card in place. */
  const decideTool = useCallback(async (replyId: string, approvalId: string, decision: 'approve' | 'deny' | 'approve_all') => {
    // A card Stop declined is not answered afterwards. While an answer is on its way, Stop leaves its card alone.
    if (declinedOnStop.has(approvalId) || answerInFlight.has(approvalId)) return;
    const targetChatId = chatId;
    answerInFlight.add(approvalId);
    try { await decideToolApproval(approvalId, decision); } finally { answerInFlight.delete(approvalId); }
    patchReply(targetChatId, replyId, (m) => ({ ...m, toolCalls: m.toolCalls?.map((c) => (c.approvalId === approvalId ? { ...c, status: decision === 'deny' ? 'denied' : 'running' } : c)) }));
  }, [chatId, patchReply]);

  /** Answer the "this looks sensitive" routing question. */
  const decideRouting = useCallback(async (replyId: string, id: string, decision: 'cloud' | 'local') => {
    const targetChatId = chatId;
    await decideRoute(id, decision, false);
    patchReply(targetChatId, replyId, { routePending: undefined });
  }, [chatId, patchReply]);

  // C7: a question waiting for an answer after a reload, or in another tab or on another device.
  const approvalsElsewhere = useOpenApprovals({
    chatId, existing, streaming, loading, messages: currentMessages,
    adopt: useCallback((history: HistoryEntry[], rev: string | null) => {
      const restored = withStoredAnswers(history.map((h) => messageFromEntry(h, uid())), uid);
      if (hasChatStream(chatId)) {
        adoptChatStream(chatId, restored, rev);
      } else {
        revBox.current = { chatId, rev };
        setMessages(restored);
      }
    }, [chatId, setMessages]),
  });

  return { chatId, messages, loading, streaming, saveError, historyFailed, tooLong, approvalsElsewhere, send, sendTask, rerunTask, stop, retry, continueReply, regenerate, editAndRerun, chooseAnswer, chooseVersion, decideTool, decideRouting };
}
