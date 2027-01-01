// Full-bleed host for the real T3 Chat mode inside Noevia's /next #/chat shell (same-origin H40 or cross-origin H51a handover).
import { useCallback, useEffect, useRef, useState } from 'react';
import { useT } from '../../i18n';
import '../../i18n/nextChat';
import {
  backToTaskHash,
  buildT3ChatEmbedUrl,
  buildT3ChatFullUrl,
  isCrossOriginT3,
  parseBackToTaskMessage,
  requestT3Handover,
  safeT3HandoverPath,
  safeT3Origin,
  useT3FrameSrc,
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
  frameOrigin?: string | null;
  handoverPath?: string | null;
  threadId?: string | null;
  onUseClassic: () => void;
  onBackToTask?: (taskId: string) => void;
  onOpenFullScreen?: (url: string) => void;
  onRetry?: () => void;
}

export function T3ChatHost({
  basePath,
  frameOrigin,
  handoverPath,
  threadId,
  onUseClassic,
  onBackToTask,
  onOpenFullScreen,
  onRetry,
}: T3ChatHostProps) {
  const t = useT();
  const frameRef = useRef<HTMLIFrameElement | null>(null);
  const fullAbortRef = useRef<AbortController | null>(null);
  const mountedRef = useRef(true);
  const [handoverRetry, setHandoverRetry] = useState(0);
  const [fullOpening, setFullOpening] = useState(false);
  const [fullError, setFullError] = useState<{ code?: number } | null>(null);

  const embedUrl = buildT3ChatEmbedUrl(basePath, threadId);
  const fullUrl = buildT3ChatFullUrl(basePath, threadId);
  const crossOrigin = isCrossOriginT3(frameOrigin);
  const safeOrigin = frameOrigin ? safeT3Origin(frameOrigin) : null;
  const safeHp = handoverPath ? safeT3HandoverPath(handoverPath) : null;

  const frameState = useT3FrameSrc({
    basePath,
    frameOrigin,
    handoverPath,
    targetPath: embedUrl,
    enabled: Boolean(embedUrl && fullUrl),
    retryNonce: handoverRetry,
  });

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      fullAbortRef.current?.abort();
    };
  }, []);

  useEffect(() => {
    setFullError(null);
    setFullOpening(false);
    fullAbortRef.current?.abort();
  }, [basePath, frameOrigin, handoverPath, threadId]);

  const expectedOrigin = frameState.status === 'ready' ? frameState.expectedOrigin : null;

  useEffect(() => {
    if (!expectedOrigin) return undefined;
    const onMessage = (ev: MessageEvent) => {
      const frameWin = frameRef.current?.contentWindow;
      if (!frameWin || ev.source !== frameWin) return;
      const taskId = parseBackToTaskMessage(ev, expectedOrigin);
      if (!taskId) return;
      if (onBackToTask) {
        onBackToTask(taskId);
      } else {
        window.location.hash = backToTaskHash(taskId);
      }
    };
    window.addEventListener('message', onMessage);
    return () => window.removeEventListener('message', onMessage);
  }, [expectedOrigin, onBackToTask]);

  const handleOpenFull = useCallback(() => {
    if (fullOpening || !crossOrigin || !fullUrl || !safeOrigin || !safeHp) return;
    fullAbortRef.current?.abort();
    const controller = typeof AbortController !== 'undefined' ? new AbortController() : null;
    fullAbortRef.current = controller;
    setFullError(null);
    setFullOpening(true);
    requestT3Handover({
      handoverPath: safeHp,
      expectedOrigin: safeOrigin,
      basePath,
      targetPath: fullUrl,
      signal: controller?.signal,
    })
      .then((res) => {
        if (!mountedRef.current || controller?.signal.aborted) return;
        setFullOpening(false);
        if (res.ok) {
          if (onOpenFullScreen) {
            onOpenFullScreen(res.handoverUrl);
          } else {
            window.location.assign(res.handoverUrl);
          }
        } else {
          setFullError({ code: res.code });
        }
      })
      .catch(() => {
        if (!mountedRef.current || controller?.signal.aborted) return;
        setFullOpening(false);
        setFullError({});
      });
  }, [basePath, crossOrigin, fullOpening, fullUrl, onOpenFullScreen, safeHp, safeOrigin]);

  const canRetryHandover = Boolean(embedUrl && fullUrl && crossOrigin && safeOrigin && safeHp);
  const handleRetry = useCallback(() => {
    setFullError(null);
    if (canRetryHandover) {
      setHandoverRetry((n) => n + 1);
    } else {
      onRetry?.();
    }
  }, [canRetryHandover, onRetry]);

  if (!embedUrl || !fullUrl || frameState.status === 'error' || fullError) {
    const errCode = fullError ? fullError.code : frameState.status === 'error' ? frameState.code : undefined;
    return (
      <T3ChatStatusCard
        state="error"
        code={errCode}
        onRetry={canRetryHandover || onRetry ? handleRetry : undefined}
        onUseClassic={onUseClassic}
      />
    );
  }

  if (frameState.status !== 'ready') {
    return (
      <T3ChatStatusCard
        state="not-ready"
        onUseClassic={onUseClassic}
      />
    );
  }

  return (
    <div className="nx-t3-chat-host" data-next-page="chat" data-t3-chat-host="">
      <div className="nx-t3-chat-bar" data-t3-chat-bar="">
        <span className="nx-t3-chat-sp" aria-hidden />
        {crossOrigin ? (
          <button
            type="button"
            className="nx-t3-chat-act"
            data-t3-chat-open-full=""
            disabled={fullOpening || !safeHp}
            onClick={handleOpenFull}
          >
            {t('nextChat.t3.openFullScreen')}
          </button>
        ) : (
          <a className="nx-t3-chat-act" href={fullUrl} data-t3-chat-open-full="">
            {t('nextChat.t3.openFullScreen')}
          </a>
        )}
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
        src={frameState.src}
        title={t('nextChat.t3.frameTitle')}
        allow="clipboard-read; clipboard-write"
      />
    </div>
  );
}
