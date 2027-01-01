// Full-bleed host for the real T3 Code web app inside Noevia's /next shell (same-origin H40 or cross-origin H51a handover).
import { useCallback, useEffect, useRef, useState } from 'react';
import { useT } from '../../../i18n';
import '../../../i18n/nextMenu';
import {
  backToTaskHash,
  buildT3EmbedUrl,
  buildT3FullUrl,
  isCrossOriginT3,
  parseBackToTaskMessage,
  requestT3Handover,
  safeLinkId,
  safeT3HandoverPath,
  safeT3Origin,
  useT3FrameSrc,
} from './t3-bridge';

export interface T3CodeHostProps {
  basePath: string;
  frameOrigin?: string | null;
  handoverPath?: string | null;
  threadId?: string | null;
  fromTaskId?: string | null;
  onBackToTask?: (taskId: string) => void;
  onOpenFullScreen?: (url: string) => void;
  onRetry?: () => void;
}

export function T3CodeHost({
  basePath,
  frameOrigin,
  handoverPath,
  threadId,
  fromTaskId,
  onBackToTask,
  onOpenFullScreen,
  onRetry,
}: T3CodeHostProps) {
  const t = useT();
  const frameRef = useRef<HTMLIFrameElement | null>(null);
  const fullAbortRef = useRef<AbortController | null>(null);
  const mountedRef = useRef(true);
  const [handoverRetry, setHandoverRetry] = useState(0);
  const [fullOpening, setFullOpening] = useState(false);
  const [fullError, setFullError] = useState<{ code?: number } | null>(null);

  const embedUrl = buildT3EmbedUrl(basePath, { threadId, fromTaskId });
  const fullUrl = buildT3FullUrl(basePath, { threadId, fromTaskId });
  const validTaskId = safeLinkId(fromTaskId);
  const crossOrigin = isCrossOriginT3(frameOrigin);
  const safeOrigin = frameOrigin ? safeT3Origin(frameOrigin) : null;
  const safeHp = handoverPath ? safeT3HandoverPath(handoverPath) : null;

  const frameState = useT3FrameSrc({
    basePath,
    frameOrigin,
    handoverPath,
    targetPath: embedUrl,
    enabled: Boolean(embedUrl),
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
  }, [basePath, frameOrigin, handoverPath, threadId, fromTaskId]);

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

  const canRetryHandover = Boolean(embedUrl && crossOrigin && safeOrigin && safeHp);
  const handleRetry = useCallback(() => {
    setFullError(null);
    if (canRetryHandover) {
      setHandoverRetry((n) => n + 1);
    } else {
      onRetry?.();
    }
  }, [canRetryHandover, onRetry]);

  if (!embedUrl || frameState.status === 'error' || fullError) {
    const errCode = fullError ? fullError.code : frameState.status === 'error' ? frameState.code : undefined;
    const authError = errCode === 401 || errCode === 403;
    const showRetry = canRetryHandover || Boolean(onRetry);
    return (
      <div className="nx-page" data-next-page="code">
        <div data-sky-glass="" className="nx-group">
          <div className="nx-unknown" role="alert" data-next-code-t3={authError ? 'auth-required' : 'error'}>
            <div className="nx-row">
              <span className="nx-mark" aria-hidden />
              <b className="nx-row-title">{t('nextMenu.code.title')}</b>
              <small className="nx-row-meta">
                {t(authError ? 'nextMenu.code.t3AuthRequired' : 'nextMenu.code.t3Unavailable')}
              </small>
            </div>
            {showRetry && (
              <div className="nx-row-acts">
                <button type="button" className="nx-chip" data-next-code-t3-retry="" onClick={handleRetry}>
                  {t('nextMenu.code.retry')}
                </button>
              </div>
            )}
          </div>
          <a className="nx-row" href="#/code" data-next-code-today="">
            <span className="nx-mark" aria-hidden />
            <b className="nx-row-title">{t('nextMenu.code.todayTitle')}</b>
            <small className="nx-row-meta">{t('nextMenu.code.todayNote')}</small>
          </a>
        </div>
      </div>
    );
  }

  if (frameState.status !== 'ready') {
    return (
      <div className="nx-page" data-next-page="code">
        <div data-sky-glass="" className="nx-group">
          {frameState.status === 'loading' && (
            <div className="nx-row" role="status" data-next-code-t3="loading">
              <span className="nx-mark" aria-hidden />
              <b className="nx-row-title">{t('nextMenu.code.title')}</b>
              <small className="nx-row-meta">{t('nextMenu.code.loading')}</small>
            </div>
          )}
          <a className="nx-row" href="#/code" data-next-code-today="">
            <span className="nx-mark" aria-hidden />
            <b className="nx-row-title">{t('nextMenu.code.todayTitle')}</b>
            <small className="nx-row-meta">{t('nextMenu.code.todayNote')}</small>
          </a>
        </div>
      </div>
    );
  }

  return (
    <div className="nx-t3-host" data-next-page="code" data-t3-code-host="">
      <div className="nx-t3-bar" data-t3-code-bar="">
        {validTaskId && (
          <button
            type="button"
            className="nx-t3-act"
            data-t3-back-to-task=""
            onClick={() => {
              if (onBackToTask) {
                onBackToTask(validTaskId);
              } else {
                window.location.hash = backToTaskHash(validTaskId);
              }
            }}
          >
            {t('nextMenu.code.backToTask')}
          </button>
        )}
        <span className="nx-t3-sp" aria-hidden />
        {crossOrigin ? (
          <button
            type="button"
            className="nx-t3-act"
            data-t3-open-full=""
            disabled={fullOpening || !fullUrl || !safeHp}
            onClick={handleOpenFull}
          >
            {t('nextMenu.code.openFullScreen')}
          </button>
        ) : (
          <a className="nx-t3-act" href={embedUrl} data-t3-open-full="">
            {t('nextMenu.code.openFullScreen')}
          </a>
        )}
        <a className="nx-t3-act" href="#/code" data-next-code-today="">
          {t('nextMenu.code.todayTitle')}
        </a>
      </div>
      <iframe
        ref={frameRef}
        className="nx-t3-frame"
        data-t3-code-frame=""
        src={frameState.src}
        title={t('nextMenu.code.frameTitle')}
        allow="clipboard-read; clipboard-write"
      />
    </div>
  );
}
