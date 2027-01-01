// Code's way in for the next front end: mounts real T3 Code when H40 is ready, else calm fallback rows.
import { useEffect, useState } from 'react';
import '../../../i18n/next';
import { useHashParts } from '../../../shell/routes';
import { TASKS_SUB } from '../../../shell/nav-list';
import { runKey } from '../../tasks/task-model';
import { useTaskRuns, useRunDetail } from '../../tasks/task-runs';
import { useOptionalActiveTasks } from '../../../data/active-tasks';
import { useCodeTasks } from '../../../data/code-tasks';
import { SurfaceLayout } from '../../../shell/SurfaceLayout';
import { useSurfaceOccluded } from '../../../shell/surface-occluded';
import { useT } from '../../../i18n';
import '../../../i18n/nextMenu';
import { useDoorState } from './door-state';
import { readCodeLinkParams, useT3BridgeStatus } from './t3-bridge';
import { T3CodeHost } from './T3CodeHost';
import './code.css';

export interface NextCodePageProps {
  threadId?: string;
  fromTaskId?: string;
}

/** Its address is #/agents/more/code. Today's Code stays at #/code, with every address into it. */
export function NextCodePage(props: NextCodePageProps = {}) {
  const t = useT();
  const occluded = useSurfaceOccluded();
  const [t3, retryT3] = useT3BridgeStatus('code', !occluded);
  const [door, retryDoor] = useDoorState();
  const active = useOptionalActiveTasks();
  const codeTasks = useCodeTasks();
  const rawSource = useHashParts()[2];
  const source = rawSource ? rawSource.split('?')[0] : undefined;
  const run = useTaskRuns().runs.find((r) => r.id === source);
  const detail = useRunDetail(run);
  const linked = detail?.codeTask ?? run?.codeTask;
  const [hash, setHash] = useState(() => (typeof window === 'undefined' ? '' : window.location.hash));

  useEffect(() => {
    const sync = () => setHash(window.location.hash);
    window.addEventListener('hashchange', sync);
    return () => window.removeEventListener('hashchange', sync);
  }, []);

  const linkParams = readCodeLinkParams(hash);
  const threadId = props.threadId ?? (linked?.id ? linked.id : undefined) ?? linkParams.threadId ?? source;
  const fromTaskId = props.fromTaskId ?? linkParams.fromTaskId ?? (run ? runKey(run.id) : undefined);

  if (t3.status === 'ready') {
    return (
      <SurfaceLayout bare title={t('nextMenu.code.title')} ownHeading>
        <h1 className="sr-only">{t('nextMenu.code.title')}</h1>
        {!occluded && (
          <T3CodeHost
            basePath={t3.basePath}
            frameOrigin={t3.origin}
            handoverPath={t3.handoverPath}
            threadId={threadId}
            fromTaskId={fromTaskId}
            onRetry={retryT3}
          />
        )}
      </SurfaceLayout>
    );
  }

  const tasksFailed = active ? Boolean(active.error) : codeTasks.failed;
  const tasksUnknown = tasksFailed || (active ? !active.loaded : !codeTasks.loaded);
  const needsYou = tasksUnknown
    ? 0
    : active
      ? active.needsYou
      : codeTasks.tasks.filter((x) => x.status === 'waiting_approval').length;

  const authError = t3.status === 'error' && (t3.code === 401 || t3.code === 403);

  return (
    <SurfaceLayout title={t('nextMenu.code.title')} ownHeading>
      <div className="nx-page" data-next-page="code">
        {run && <a className="nx-chip" data-back-to-task="" href={`#/agents/${TASKS_SUB}/${encodeURIComponent(runKey(run.id))}`}>← {t('next.task.back')}</a>}
        {run && linked && <a data-watch-code="" className="nx-row" href={`#/code/${encodeURIComponent(linked.projectId)}/${encodeURIComponent(linked.id)}`}>
          <b className="nx-row-title">{run.title}</b>
          <small className="nx-row-meta">{[linked.agent, linked.model || detail?.model, linked.branch, linked.stage || linked.status].filter(Boolean).join(' · ')}</small>
        </a>}
        <h1 className="nx-title">{t('nextMenu.code.title')}</h1>
        <p className="nx-subtitle">{t('nextMenu.code.subtitle')}</p>

        <div data-sky-glass="" className="nx-group">
          {t3.status === 'not-ready' && (
            <div className="nx-unknown" role="status" data-next-code-t3="not-ready">
              <div className="nx-row">
                <span className="nx-mark" aria-hidden />
                <b className="nx-row-title">{t('nextMenu.code.title')}</b>
                <small className="nx-row-meta">{t('nextMenu.code.t3Starting')}</small>
              </div>
              <div className="nx-row-acts">
                <button type="button" className="nx-chip" data-next-code-t3-retry="" onClick={retryT3}>
                  {t('nextMenu.code.retry')}
                </button>
              </div>
            </div>
          )}

          {t3.status === 'error' && (
            <div className="nx-unknown" role="alert" data-next-code-t3="error">
              <div className="nx-row">
                <span className="nx-mark" aria-hidden />
                <b className="nx-row-title">{t('nextMenu.code.title')}</b>
                <small className="nx-row-meta">
                  {t(authError ? 'nextMenu.code.t3AuthRequired' : 'nextMenu.code.t3Unavailable')}
                </small>
              </div>
              <div className="nx-row-acts">
                <button type="button" className="nx-chip" data-next-code-t3-retry="" onClick={retryT3}>
                  {t('nextMenu.code.retry')}
                </button>
              </div>
            </div>
          )}

          {door.status === 'on' && (
            <a className="nx-row" href={door.href} data-next-code-door="on">
              <span className="nx-mark" aria-hidden />
              <b className="nx-row-title">{t('nextMenu.code.doorTitle')}</b>
              <small className="nx-row-meta">{t('nextMenu.code.doorNote')}</small>
            </a>
          )}

          {door.status === 'loading' && (
            <div className="nx-row" role="status" data-next-code-door="loading">
              <span className="nx-mark" aria-hidden />
              <b className="nx-row-title">{t('nextMenu.code.doorTitle')}</b>
              <small className="nx-row-meta">{t('nextMenu.code.loading')}</small>
            </div>
          )}

          {door.status === 'off' && (
            <div className="nx-row nx-not-yet" data-next-code-door="off">
              <span className="nx-mark" aria-hidden />
              <b className="nx-row-title">{t('nextMenu.code.doorTitle')}</b>
              <small className="nx-row-meta">{t('nextMenu.code.doorOff')}</small>
            </div>
          )}

          {door.status === 'error' && (
            <div className="nx-unknown" role="alert" data-next-code-door="error">
              <div className="nx-row">
                <span className="nx-mark" aria-hidden />
                <b className="nx-row-title">{t('nextMenu.code.doorTitle')}</b>
                <small className="nx-row-meta">{t('nextMenu.code.unknown')}</small>
              </div>
              <div className="nx-row-acts">
                <button type="button" className="nx-chip" data-next-code-retry="" onClick={retryDoor}>
                  {t('nextMenu.code.retry')}
                </button>
              </div>
            </div>
          )}

          <a className="nx-row" href="#/code" data-next-code-today="">
            <span className="nx-mark" data-state={needsYou > 0 ? 'needs' : undefined} aria-hidden />
            <b className="nx-row-title">{t('nextMenu.code.todayTitle')}</b>
            <small className="nx-row-meta">
              {tasksFailed
                ? t('nextMenu.code.unknown')
                : needsYou > 0
                  ? t.plural('nextMenu.code.waiting', needsYou)
                  : t('nextMenu.code.todayNote')}
            </small>
          </a>
        </div>
      </div>
    </SurfaceLayout>
  );
}
