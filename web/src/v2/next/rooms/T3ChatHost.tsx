// Full-bleed same-origin host for the real T3 Chat mode inside Noevia's /next #/chat shell.
import { useEffect, useRef } from 'react';
import { useT } from '../../i18n';
import '../../i18n/nextChat';
import {
  backToTaskHash,
  buildT3ChatEmbedUrl,
  buildT3ChatFullUrl,
  parseBackToTaskMessage,
} from '../menu/code/t3-bridge';
import './t3-chat-host.css';

export interface T3ChatStatusCardProps {
  state: 'not-ready' | 'error';
  code?: number;
  onRetry?: () => void;
  onUseClassic: () => void;
}

export function T3ChatStatusCard({ state, code, onRetry, onUseClassic }: T3ChatStatusCardProps) {
  const t = useT();
  const authError = state === 'error' && (code === 401 || code === 403);
  const messageKey = state === 'not-ready'
    ? 'nextChat.t3.starting'
    : authError
      ? 'nextChat.t3.authRequired'
      : 'nextChat.t3.unavailable';
  const marker = state === 'not-ready' ? 'not-ready' : authError ? 'auth-required' : 'error';

  return (
    <div className="nx-t3-chat-status-wrap" data-next-page="chat">
      <div
        className="nx-t3-chat-card"
        role={state === 'not-ready' ? 'status' : 'alert'}
        data-next-chat-t3={marker}
      >
        <div className="nx-t3-chat-card-head">
          <h2 className="nx-t3-chat-card-title">{t('nextChat.t3.title')}</h2>
          <p className="nx-t3-chat-card-note">{t(messageKey)}</p>
        </div>
        <div className="nx-t3-chat-card-acts">
          {onRetry && (
            <button
              type="button"
              className="nx-t3-chat-btn"
              data-next-chat-t3-retry=""
              onClick={onRetry}
            >
              {t('nextChat.t3.retry')}
            </button>
          )}
          <button
            type="button"
            className="nx-t3-chat-btn"
            data-next-chat-today=""
            onClick={onUseClassic}
          >
            {t('nextChat.t3.todayTitle')}
          </button>
        </div>
      </div>
    </div>
  );
}

export interface T3ChatHostProps {
  basePath: string;
  threadId?: string | null;
  onUseClassic: () => void;
  onBackToTask?: (taskId: string) => void;
  onRetry?: () => void;
}

export function T3ChatHost({ basePath, threadId, onUseClassic, onBackToTask, onRetry }: T3ChatHostProps) {
  const t = useT();
  const frameRef = useRef<HTMLIFrameElement | null>(null);
  const embedUrl = buildT3ChatEmbedUrl(basePath, threadId);
  const fullUrl = buildT3ChatFullUrl(basePath, threadId);

  useEffect(() => {
    if (!embedUrl) return undefined;
    const onMessage = (ev: MessageEvent) => {
      if (ev.origin !== window.location.origin) return;
      const frameWin = frameRef.current?.contentWindow;
      if (!frameWin || ev.source !== frameWin) return;
      const taskId = parseBackToTaskMessage(ev, window.location.origin);
      if (!taskId) return;
      if (onBackToTask) {
        onBackToTask(taskId);
      } else {
        window.location.hash = backToTaskHash(taskId);
      }
    };
    window.addEventListener('message', onMessage);
    return () => window.removeEventListener('message', onMessage);
  }, [embedUrl, onBackToTask]);

  if (!embedUrl || !fullUrl) {
    return <T3ChatStatusCard state="error" onRetry={onRetry} onUseClassic={onUseClassic} />;
  }

  return (
    <div className="nx-t3-chat-host" data-next-page="chat" data-t3-chat-host="">
      <div className="nx-t3-chat-bar" data-t3-chat-bar="">
        <span className="nx-t3-chat-sp" aria-hidden />
        <a className="nx-t3-chat-act" href={fullUrl} data-t3-chat-open-full="">
          {t('nextChat.t3.openFullScreen')}
        </a>
        <button
          type="button"
          className="nx-t3-chat-act"
          data-next-chat-today=""
          onClick={onUseClassic}
        >
          {t('nextChat.t3.todayTitle')}
        </button>
      </div>
      <iframe
        ref={frameRef}
        className="nx-t3-chat-frame"
        data-t3-chat-frame=""
        src={embedUrl}
        title={t('nextChat.t3.frameTitle')}
        allow="clipboard-read; clipboard-write"
      />
    </div>
  );
}
