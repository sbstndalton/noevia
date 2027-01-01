// Same-origin host for unified Settings panes inside /next when the H40 bridge advertises the 'settings' mode.
// Strictly fail-closed and OFF by default: renders fallback untouched when inactive or bridge is off.
import { useState, type ReactNode } from 'react';
import { useT } from '../i18n';
import '../i18n/settings';
import {
  t3SettingsFrameUrl,
  useT3BridgeStatus,
  type T3SettingsSection,
} from '../next/menu/code/t3-bridge';
import './t3-settings-host.css';

export interface T3SettingsHostProps {
  section: T3SettingsSection;
  pageTitle: string;
  fallback: ReactNode;
  active: boolean;
}

export function T3SettingsHost({ section, pageTitle, fallback, active }: T3SettingsHostProps) {
  const t = useT();
  const [bridge, retry] = useT3BridgeStatus('settings', active);
  const [useFallback, setUseFallback] = useState(false);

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

  if (bridge.status === 'loading') {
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

  const frameUrl = bridge.status === 'ready' ? t3SettingsFrameUrl(bridge.basePath, section) : null;
  if (bridge.status !== 'ready' || !frameUrl) {
    const authError = bridge.status === 'error' && (bridge.code === 401 || bridge.code === 403);
    const isError = bridge.status === 'error' || (bridge.status === 'ready' && !frameUrl);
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
            onClick={retry}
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
        className="nx-t3-settings-frame"
        data-t3-settings-frame=""
        src={frameUrl}
        title={t('settings.unified.frameTitle', { page: pageTitle })}
        allow="clipboard-read; clipboard-write"
      />
    </div>
  );
}
