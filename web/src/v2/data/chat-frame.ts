import { useCallback, useRef, useState } from 'react';
import { fetchFramingPreferences, suggestChatFrame } from '../../shared/api';
import { acceptPlan, acceptedFrame, chatDestinationIds, frameDraftReducer, startDraft, type FrameAction, type FrameDraft } from '../../shared/chat-frame';
import { keepLinks } from '../../shared/chat-organise';
import { useWorkspace } from './workspace';

/** C17: after a new chat's first message, Noevia may suggest a project and tags for it. Nothing is saved until the person accepts
 *  (or has switched on "Accept suggested projects and tags" in Privacy). `enabled` is the server's chatFraming switch: when it is off
 *  no request is made at all. A miss or an error shows nothing; a failed save keeps the suggestion so Accept can be tried again. */
export function useChatFrame(enabled: boolean) {
  const { projects, chats, acceptFrame } = useWorkspace();
  const [drafts, setDrafts] = useState<Record<string, FrameDraft>>({});
  const asked = useRef(new Set<string>());
  const homes = useRef(new Map<string, string | null>());
  const latest = useRef({ projects, chats, enabled });
  latest.current = { projects, chats, enabled };

  const accept = useCallback(async (chatId: string, draft: FrameDraft, tagText?: string) => {
    const edited = tagText === undefined ? draft : frameDraftReducer(draft, { type: 'setTags', text: tagText }) ?? draft;
    const row = latest.current.chats.find((c) => c.id === chatId);
    // A [[link]] already stored on the chat's frame is kept when the suggestion is accepted.
    const frame = keepLinks(acceptedFrame(edited.frame), row?.frame);
    const home = row ? row.projectId : homes.current.get(chatId) ?? null;
    const plan = acceptPlan(frame, home);
    setDrafts((prev) => ({ ...prev, [chatId]: { frame: edited.frame, status: 'saving' } }));
    try {
      await acceptFrame({ id: chatId, projectId: home }, frame, plan.projectId);
      setDrafts((prev) => { const next = { ...prev }; delete next[chatId]; return next; });
    } catch {
      setDrafts((prev) => ({ ...prev, [chatId]: { frame: edited.frame, status: 'error' } }));
    }
  }, [acceptFrame]);

  /** Ask once per chat, for its first message. Never blocks the send. */
  const suggest = useCallback(async (chatId: string, text: string, home: string | null) => {
    if (!latest.current.enabled || asked.current.has(chatId)) return;
    asked.current.add(chatId);
    homes.current.set(chatId, home);
    const [suggestion, prefs] = await Promise.all([suggestChatFrame(text, chatId), fetchFramingPreferences().catch(() => ({ autoAccept: false }))]);
    if (!latest.current.enabled) return;
    const draft = startDraft(suggestion, chatDestinationIds(latest.current.projects));
    if (!draft) return;
    setDrafts((prev) => ({ ...prev, [chatId]: draft }));
    if (prefs.autoAccept) void accept(chatId, draft);
  }, [accept]);

  const act = useCallback((chatId: string, action: FrameAction) => {
    setDrafts((prev) => {
      const next = frameDraftReducer(prev[chatId] ?? null, action);
      const out = { ...prev };
      if (next) out[chatId] = next; else delete out[chatId];
      return out;
    });
  }, []);

  return { drafts, suggest, act, accept };
}
