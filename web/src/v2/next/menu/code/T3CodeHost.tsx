// Full-bleed same-origin host for the real T3 Code web app inside Noevia's /next shell.
import { useEffect, useRef } from 'react';
import { useT } from '../../../i18n';
import '../../../i18n/nextMenu';
import {
  backToTaskHash,
  buildT3EmbedUrl,
  parseBackToTaskMessage,
  safeLinkId,
} from './t3-bridge';

export interface T3CodeHostProps {
  basePath: string;
  threadId?: string | null;
  fromTaskId?: string | null;
  onBackToTask?: (taskId: string) => void;
  onRetry?: () => void;
}

export function T3CodeHost({ basePath, threadId, fromTaskId, onBackToTask, onRetry }: T3CodeHostProps) {
  const t = useT();
  const frameRef = useRef<HTMLIFrameElement | null>(null);
  const embedUrl = buildT3EmbedUrl(basePath, { threadId, fromTaskId });
  const validTaskId = safeLinkId(fromTaskId);

  useEffect(() => {
    if (!embedUrl) return undefined;
    const onMessage = (ev: MessageEvent) => {
      const frameWin = frameRef.current?.contentWindow;
      if (ev.source !== null && frameWin && ev.source !== frameWin) return;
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

  if (!embedUrl) {
    return (
      <div className="nx-page" data-next-page="code">
        <div data-sky-glass="" className="nx-group">
          <div className="nx-unknown" role="alert" data-next-code-t3="error">
            <div className="nx-row">
              <span className="nx-mark" aria-hidden />
              <b className="nx-row-title">{t('nextMenu.code.title')}</b>
              <small className="nx-row-meta">{t('nextMenu.code.t3Unavailable')}</small>
            </div>
            {onRetry && (
              <div className="nx-row-acts">
                <button type="button" className="nx-chip" data-next-code-t3-retry="" onClick={onRetry}>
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
        <a className="nx-t3-act" href={embedUrl} data-t3-open-full="">
          {t('nextMenu.code.openFullScreen')}
        </a>
        <a className="nx-t3-act" href="#/code" data-next-code-today="">
          {t('nextMenu.code.todayTitle')}
        </a>
      </div>
      <iframe
        ref={frameRef}
        className="nx-t3-frame"
        data-t3-code-frame=""
        src={embedUrl}
        title={t('nextMenu.code.frameTitle')}
        allow="clipboard-read; clipboard-write"
      />
    </div>
  );
}
