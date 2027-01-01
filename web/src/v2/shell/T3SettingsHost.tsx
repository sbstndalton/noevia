// Host for unified Settings panes inside /next when the H40/H51a bridge advertises the 'settings' mode.
// Strictly fail-closed and OFF by default: renders fallback untouched when inactive or bridge is off.
import { useEffect, useRef, useState, type ReactNode } from 'react';
import { useT } from '../i18n';
import '../i18n/settings';
import {
  backToTaskHash,
  isCrossOriginT3,
  parseBackToTaskMessage,
  safeT3HandoverPath,
  safeT3Origin,
  t3SettingsFrameUrl,
  useT3BridgeStatus,
  useT3FrameSrc,
  type T3SettingsSection,
} from '../next/menu/code/t3-bridge';
import './t3-settings-host.css';

export interface T3SettingsHostProps {
  section: T3SettingsSection;
  pageTitle: string;
  fallback: ReactNode;
  active: boolean;
  onBackToTask?: (taskId: string) => void;
}

export function T3SettingsHost({ section, pageTitle, fallback, active, onBackToTask }: T3SettingsHostProps) {
  const t = useT();
  const [bridge, retry] = useT3BridgeStatus('settings', active);
  const [useFallback, setUseFallback] = useState(false);
  const [handoverRetry, setHandoverRetry] = useState(0);
  const frameRef = useRef<HTMLIFrameElement | null>(null);

  const frameUrl = bridge.status === 'ready' ? t3SettingsFrameUrl(bridge.basePath, section) : null;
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

  if (!active || bridge.status === 'off') {
    return <>{fallback}</>;
  }

  if (useFallback) {
    return (
      <div className="nx-t3-settings-fallback" data-t3-settings-fallback="">
        {bridge.status === 'ready' && (
          <div className="nx-t3-settings-banner" data-t3-settings-banner="">
            <span className="nx-t3-settings-banner-note">{t('settings.unified.fallbackBanner')}</span>
            <button
              type="button"
              className="nx-t3-settings-act"
              data-t3-settings-use-unified=""
              onClick={() => setUseFallback(false)}
            >
              {t('settings.unified.useUnifiedBtn')}
            </button>
          </div>
        )}
        {fallback}
      </div>
    );
  }

  if (bridge.status === 'loading' || (bridge.status === 'ready' && frameUrl && frameState.status === 'loading')) {
    return (
      <div className="nx-t3-settings-card" role="status" data-t3-settings-state="loading">
        <p className="nx-t3-settings-note">{t('settings.unified.loading')}</p>
        <div className="nx-t3-settings-acts">
          <button
            type="button"
            className="nx-t3-settings-btn"
            data-t3-settings-fallback-btn=""
            onClick={() => setUseFallback(true)}
          >
            {t('settings.unified.fallbackBtn')}
          </button>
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
      ? 'settings.unified.starting'
      : authError
        ? 'settings.unified.authRequired'
        : 'settings.unified.unavailable';
    const marker = bridge.status === 'not-ready' ? 'not-ready' : authError ? 'auth-required' : 'error';

    return (
      <div
        className="nx-t3-settings-card"
        role={isError ? 'alert' : 'status'}
        data-t3-settings-state={marker}
      >
        <div className="nx-t3-settings-head">
          <h2 className="nx-t3-settings-title">{pageTitle}</h2>
          <p className="nx-t3-settings-note">{t(messageKey)}</p>
        </div>
        <div className="nx-t3-settings-acts">
          <button
            type="button"
            className="nx-t3-settings-btn"
            data-t3-settings-retry=""
            onClick={() => {
              if (canRetryHandover) {
                setHandoverRetry((n) => n + 1);
              } else {
                retry();
              }
            }}
          >
            {t('settings.unified.retry')}
          </button>
          <button
            type="button"
            className="nx-t3-settings-btn"
            data-t3-settings-fallback-btn=""
            onClick={() => setUseFallback(true)}
          >
            {t('settings.unified.fallbackBtn')}
          </button>
        </div>
      </div>
    );
  }

  return (
    <div className="nx-t3-settings-host" data-t3-settings-host="" data-t3-settings-section={section}>
      <div className="nx-t3-settings-bar" data-t3-settings-bar="">
        <span className="nx-t3-settings-label">{pageTitle}</span>
        <span className="nx-t3-settings-sp" aria-hidden />
        <button
          type="button"
          className="nx-t3-settings-act"
          data-t3-settings-fallback-btn=""
          onClick={() => setUseFallback(true)}
        >
          {t('settings.unified.fallbackBtn')}
        </button>
      </div>
      <iframe
        ref={frameRef}
        className="nx-t3-settings-frame"
        data-t3-settings-frame=""
        src={frameState.src}
        title={t('settings.unified.frameTitle', { page: pageTitle })}
        allow="clipboard-read; clipboard-write"
      />
    </div>
  );
}
