// Code's way in for the next front end: two truthful rows (coding app door + today's Code page) and honest notice about thread lights.
import { useState } from 'react';
import { useOptionalActiveTasks } from '../../../data/active-tasks';
import { useCodeTasks } from '../../../data/code-tasks';
import { SurfaceLayout } from '../../../shell/SurfaceLayout';
import { CodeSurface } from '../../../surfaces/Code';
import { useT } from '../../../i18n';
import '../../../i18n/nextMenu';
import { useDoorState } from './door-state';

/** Open choice (1 and 2): until switched to false, Code opens today's Code page by default. */
export const CODE_OPENS_TODAY = true;

/** Entry wrapper that obeys CODE_OPENS_TODAY while preserving deep links (`rest.length > 0`). */
export function NextCodeEntry({ rest = [] }: { rest?: readonly string[] }) {
  if (rest.length > 0 || CODE_OPENS_TODAY) return <CodeSurface />;
  return <NextCodePage rest={rest} />;
}

export function NextCodePage({ rest = [], onOpenToday }: { rest?: readonly string[]; onOpenToday?: () => void }) {
  const t = useT();
  const [door, retryDoor] = useDoorState();
  const [showToday, setShowToday] = useState(false);
  const active = useOptionalActiveTasks();
  const codeTasks = useCodeTasks();
  const needsYou = active
    ? active.needsYou
    : codeTasks.tasks.filter((x) => x.status === 'waiting_approval').length;

  if (rest.length > 0 || showToday) return <CodeSurface />;

  const openToday = () => {
    if (onOpenToday) onOpenToday();
    else setShowToday(true);
  };

  return (
    <SurfaceLayout title={t('nextMenu.code.title')} ownHeading>
      <div className="nx-page" data-next-page="code">
        <h1 className="nx-title">{t('nextMenu.code.title')}</h1>
        <p className="nx-subtitle">{t('nextMenu.code.subtitle')}</p>

        <div className="nx-group">
          {door.status === 'on' && (
            <a
              className="nx-row"
              href={door.href}
              data-next-code-door="on"
            >
              <span className="nx-mark" data-state="ready" aria-hidden />
              <span className="nx-row-title">{t('nextMenu.code.doorTitle')}</span>
              <span className="nx-row-meta">{t('nextMenu.code.doorNote')}</span>
            </a>
          )}

          {door.status === 'loading' && (
            <div className="nx-row" role="status" data-next-code-door="loading">
              <span className="nx-mark" data-state="working" aria-hidden />
              <span className="nx-row-title">{t('nextMenu.code.doorTitle')}</span>
              <span className="nx-row-meta">{t('nextMenu.code.loading')}</span>
            </div>
          )}

          {door.status === 'off' && (
            <div className="nx-not-yet" data-next-code-door="off">
              <div className="nx-row-title">{t('nextMenu.code.doorTitle')}</div>
              <p className="nx-row-meta">{t('nextMenu.code.doorOff')}</p>
            </div>
          )}

          {door.status === 'error' && (
            <div className="nx-unknown" role="alert" data-next-code-door="error">
              <div className="nx-row-title">{t('nextMenu.code.doorTitle')}</div>
              <p className="nx-row-meta">{t('nextMenu.code.unknown')}</p>
              <div className="nx-actions">
                <button type="button" className="nx-btn" data-next-code-retry="" onClick={retryDoor}>
                  {t('nextMenu.code.retry')}
                </button>
              </div>
            </div>
          )}

          <button
            type="button"
            className="nx-row"
            data-next-code-today=""
            onClick={openToday}
          >
            <span className="nx-mark" data-state={needsYou > 0 ? 'needs' : undefined} aria-hidden />
            <span className="nx-row-title">{t('nextMenu.code.todayTitle')}</span>
            <span className="nx-row-meta">
              {needsYou > 0
                ? t.plural('nextMenu.code.waiting', needsYou)
                : t('nextMenu.code.todayNote')}
            </span>
          </button>
        </div>

        <p className="nx-not-yet" data-next-code-lights="">
          {t('nextMenu.code.lightsNotYet')}
        </p>
      </div>
    </SurfaceLayout>
  );
}
