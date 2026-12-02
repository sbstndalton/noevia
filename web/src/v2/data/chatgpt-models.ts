import { useCallback, useEffect, useState } from 'react';
import { fetchChatGptModels, fetchChatGptStatus } from '../../shared/api';
import type { ChatGptStatus } from '../../shared/types';
import { plainError } from '../lib/errors';
import { t as tNow } from '../i18n';
import '../i18n/account';

export interface ChatGptAccountState {
  status: ChatGptStatus | null;
  /** The connected account's offered models, or null when not connected / not loaded yet. */
  models: string[] | null;
  error: string;
  reloadStatus: () => Promise<void>;
}

/** Shared hook for the connected ChatGPT account status and its offered model list.
 *  Used by ChatGptSection, EngineConnections (WhoAnswers), and Settings > Privacy so the
 *  offered list has one source of truth and never fires when disabled (members or feature off). */
export function useChatGptAccountModels(enabled = true): ChatGptAccountState {
  const [status, setStatus] = useState<ChatGptStatus | null>(null);
  const [models, setModels] = useState<string[] | null>(null);
  const [error, setError] = useState('');

  const reloadStatus = useCallback(async () => {
    if (!enabled) return;
    try {
      setStatus(await fetchChatGptStatus());
      setError('');
    } catch (e) {
      setError(plainError(e, tNow('account.gpt.checkFailed')));
    }
  }, [enabled]);

  useEffect(() => {
    if (!enabled) { setStatus(null); setModels(null); setError(''); return; }
    let live = true;
    fetchChatGptStatus()
      .then((s) => { if (live) { setStatus(s); setError(''); } })
      .catch((e) => { if (live) setError(plainError(e, tNow('account.gpt.checkFailed'))); });
    return () => { live = false; };
  }, [enabled]);

  useEffect(() => {
    if (!enabled || status?.state !== 'connected') { setModels(null); return; }
    let live = true;
    fetchChatGptModels()
      .then((r) => { if (live) setModels(Array.isArray(r.models) ? r.models : null); })
      .catch(() => { if (live) setModels(null); });
    return () => { live = false; };
  }, [enabled, status?.state]);

  return { status, models, error, reloadStatus };
}
