// Same-origin host for unified Tasks inside /next when the H46 bridge advertises the 'tasks' mode.
// Strictly fail-closed and OFF by default: renders fallback untouched when inactive or bridge is off.
import { useState, type ReactNode } from 'react';
import { useT } from '../../i18n';
import '../../i18n/nextTasks';
import { t3TasksFrameUrl, useT3BridgeStatus } from '../menu/code/t3-bridge';
import './t3-tasks-host.css';

export interface T3TasksHostProps {
  active: boolean;
  taskId?: string;
  fallback: ReactNode;
}

export function T3TasksHost({ active, taskId, fallback }: T3TasksHostProps) {
  const t = useT();
  const [bridge, retry] = useT3BridgeStatus('tasks', active);
  const [useFallback, setUseFallback] = useState(false);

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

  if (bridge.status === 'loading') {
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

  const frameUrl = bridge.status === 'ready' ? t3TasksFrameUrl(bridge.basePath, taskId ? { taskId } : undefined) : null;
  if (bridge.status !== 'ready' || !frameUrl) {
    const authError = bridge.status === 'error' && (bridge.code === 401 || bridge.code === 403);
    const isError = bridge.status === 'error' || (bridge.status === 'ready' && !frameUrl);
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
              onClick={retry}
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
        className="nx-t3-tasks-frame"
        data-t3-tasks-frame=""
        src={frameUrl}
        title={t('nextTasks.unified.frameTitle')}
        allow="clipboard-read; clipboard-write"
      />
    </div>
  );
}
