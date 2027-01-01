// Host for unified Tasks inside /next when the H46/H51a bridge advertises the 'tasks' mode.
// Strictly fail-closed and OFF by default: renders fallback untouched when inactive or bridge is off.
import { useEffect, useRef, useState, type ReactNode } from 'react';
import { useT } from '../../i18n';
import '../../i18n/nextTasks';
import {
  backToTaskHash,
  isCrossOriginT3,
  parseBackToTaskMessage,
  parseWatchInCodeMessage,
  safeT3HandoverPath,
  safeT3Origin,
  t3TasksFrameUrl,
  useT3BridgeStatus,
  useT3FrameSrc,
  watchInCodeHash,
} from '../menu/code/t3-bridge';
import './t3-tasks-host.css';

export interface T3TasksHostProps {
  active: boolean;
  taskId?: string;
  fallback: ReactNode;
  onBackToTask?: (taskId: string) => void;
  onWatchInCode?: (target: { threadId: string; taskId?: string }) => void;
}

export function T3TasksHost({ active, taskId, fallback, onBackToTask, onWatchInCode }: T3TasksHostProps) {
  const t = useT();
  const [bridge, retry] = useT3BridgeStatus('tasks', active);
  const [useFallback, setUseFallback] = useState(false);
  const [handoverRetry, setHandoverRetry] = useState(0);
  const frameRef = useRef<HTMLIFrameElement | null>(null);

  const frameUrl = bridge.status === 'ready' ? t3TasksFrameUrl(bridge.basePath, taskId ? { taskId } : undefined) : null;
  const frameOrigin = bridge.status === 'ready' ? bridge.origin : undefined;
  const handoverPath = bridge.status === 'ready' ? bridge.handoverPath : undefined;
  const crossOrigin = isCrossOriginT3(frameOrigin);
  const canRetryHandover = Boolean(
    bridge.status === 'ready'
    && frameUrl
    && crossOrigin
    && safeT3Origin(frameOrigin)
    && safeT3HandoverPath(handoverPath),
  );

  const frameState = useT3FrameSrc({
    basePath: bridge.status === 'ready' ? bridge.basePath : '',
    frameOrigin,
    handoverPath,
    targetPath: frameUrl,
    enabled: active && !useFallback && bridge.status === 'ready' && Boolean(frameUrl),
    retryNonce: handoverRetry,
  });

  const expectedOrigin = frameState.status === 'ready' ? frameState.expectedOrigin : null;

  useEffect(() => {
    if (!expectedOrigin) return undefined;
    const onMessage = (ev: MessageEvent) => {
      const frameWin = frameRef.current?.contentWindow;
      if (!frameWin || ev.source !== frameWin) return;
      const backTaskId = parseBackToTaskMessage(ev, expectedOrigin);
      if (backTaskId) {
        if (onBackToTask) {
          onBackToTask(backTaskId);
        } else {
          window.location.hash = backToTaskHash(backTaskId);
        }
        return;
      }
      const watchTarget = parseWatchInCodeMessage(ev, expectedOrigin);
      if (!watchTarget) return;
      if (onWatchInCode) {
        onWatchInCode(watchTarget);
      } else {
        const nextHash = watchInCodeHash(watchTarget.threadId, watchTarget.taskId);
        if (nextHash) window.location.hash = nextHash;
      }
    };
    window.addEventListener('message', onMessage);
    return () => window.removeEventListener('message', onMessage);
  }, [expectedOrigin, onBackToTask, onWatchInCode]);

  if (!active || bridge.status === 'off') {
    return <>{fallback}</>;
  }

  if (useFallback) {
    if (bridge.status !== 'ready') {
      return <>{fallback}</>;
    }
    return (
      <div className="nx-t3-tasks-fallback" data-t3-tasks-fallback="">
        <div className="nx-t3-tasks-banner" data-t3-tasks-banner="">
          <span className="nx-t3-tasks-banner-note">{t('nextTasks.unified.fallbackBanner')}</span>
          <button
            type="button"
            className="nx-t3-tasks-act"
            data-t3-tasks-use-unified=""
            onClick={() => setUseFallback(false)}
          >
            {t('nextTasks.unified.useUnifiedBtn')}
          </button>
        </div>
        {fallback}
      </div>
    );
  }

  if (bridge.status === 'loading' || (bridge.status === 'ready' && frameUrl && frameState.status === 'loading')) {
    return (
      <div className="nx-t3-tasks-state-wrap">
        <div className="nx-t3-tasks-card" role="status" data-t3-tasks-state="loading">
          <p className="nx-t3-tasks-note">{t('nextTasks.unified.loading')}</p>
          <div className="nx-t3-tasks-acts">
            <button
              type="button"
              className="nx-t3-tasks-btn"
              data-t3-tasks-fallback-btn=""
              onClick={() => setUseFallback(true)}
            >
              {t('nextTasks.unified.fallbackBtn')}
            </button>
          </div>
        </div>
      </div>
    );
  }

  if (bridge.status === 'ready' && frameState.status === 'off' && frameUrl) {
    return <>{fallback}</>;
  }

  if (bridge.status !== 'ready' || !frameUrl || frameState.status !== 'ready') {
    const errCode = bridge.status === 'error'
      ? bridge.code
      : frameState.status === 'error'
        ? frameState.code
        : undefined;
    const authError = errCode === 401 || errCode === 403;
    const isError = bridge.status === 'error' || (bridge.status === 'ready' && (!frameUrl || frameState.status === 'error'));
    const messageKey = bridge.status === 'not-ready'
      ? 'nextTasks.unified.starting'
      : authError
        ? 'nextTasks.unified.authRequired'
        : 'nextTasks.unified.unavailable';
    const marker = bridge.status === 'not-ready' ? 'not-ready' : authError ? 'auth-required' : 'error';

    return (
      <div className="nx-t3-tasks-state-wrap">
        <div
          className="nx-t3-tasks-card"
          role={isError ? 'alert' : 'status'}
          data-t3-tasks-state={marker}
        >
          <div className="nx-t3-tasks-head">
            <h2 className="nx-t3-tasks-title">{t('nextTasks.unified.title')}</h2>
            <p className="nx-t3-tasks-note">{t(messageKey)}</p>
          </div>
          <div className="nx-t3-tasks-acts">
            <button
              type="button"
              className="nx-t3-tasks-btn"
              data-t3-tasks-retry=""
              onClick={() => {
                if (canRetryHandover) {
                  setHandoverRetry((n) => n + 1);
                } else {
                  retry();
                }
              }}
            >
              {t('nextTasks.unified.retry')}
            </button>
            <button
              type="button"
              className="nx-t3-tasks-btn"
              data-t3-tasks-fallback-btn=""
              onClick={() => setUseFallback(true)}
            >
              {t('nextTasks.unified.fallbackBtn')}
            </button>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="nx-t3-tasks-host" data-t3-tasks-host="">
      <div className="nx-t3-tasks-bar" data-t3-tasks-bar="">
        <span className="nx-t3-tasks-label">{t('nextTasks.unified.title')}</span>
        <span className="nx-t3-tasks-sp" aria-hidden />
        <button
          type="button"
          className="nx-t3-tasks-act"
          data-t3-tasks-fallback-btn=""
          onClick={() => setUseFallback(true)}
        >
          {t('nextTasks.unified.fallbackBtn')}
        </button>
      </div>
      <iframe
        ref={frameRef}
        className="nx-t3-tasks-frame"
        data-t3-tasks-frame=""
        src={frameState.src}
        title={t('nextTasks.unified.frameTitle')}
        allow="clipboard-read; clipboard-write"
      />
    </div>
  );
}
