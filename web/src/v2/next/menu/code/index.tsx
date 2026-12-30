// Code's way in for the next front end: two truthful rows (coding app door + today's Code page) and honest notice about thread lights.
import { useOptionalActiveTasks } from '../../../data/active-tasks';
import { useCodeTasks } from '../../../data/code-tasks';
import { SurfaceLayout } from '../../../shell/SurfaceLayout';
import { useT } from '../../../i18n';
import '../../../i18n/nextMenu';
import { useDoorState } from './door-state';

/** Its address is #/agents/more/code. Today's Code stays at #/code, with every address into it. */
export function NextCodePage() {
  const t = useT();
  const [door, retryDoor] = useDoorState();
  const active = useOptionalActiveTasks();
  const codeTasks = useCodeTasks();

  const tasksFailed = active ? Boolean(active.error) : codeTasks.failed;
  const tasksUnknown = tasksFailed || (active ? !active.loaded : !codeTasks.loaded);
  const needsYou = tasksUnknown
    ? 0
    : active
      ? active.needsYou
      : codeTasks.tasks.filter((x) => x.status === 'waiting_approval').length;

  return (
    <SurfaceLayout title={t('nextMenu.code.title')} ownHeading>
      <div className="nx-page" data-next-page="code">
        <h1 className="nx-title">{t('nextMenu.code.title')}</h1>
        <p className="nx-subtitle">{t('nextMenu.code.subtitle')}</p>

        <div className="nx-group">
          {door.status === 'on' && (
            <a className="nx-row" href={door.href} data-next-code-door="on">
              <span className="nx-mark" aria-hidden />
              <span className="nx-row-title">{t('nextMenu.code.doorTitle')}</span>
              <span className="nx-row-meta">{t('nextMenu.code.doorNote')}</span>
            </a>
          )}

          {door.status === 'loading' && (
            <div className="nx-row" role="status" data-next-code-door="loading">
              <span className="nx-mark" aria-hidden />
              <span className="nx-row-title">{t('nextMenu.code.doorTitle')}</span>
              <span className="nx-row-meta">{t('nextMenu.code.loading')}</span>
            </div>
          )}

          {door.status === 'off' && (
            <div className="nx-not-yet" data-next-code-door="off">
              <p className="nx-row-title">{t('nextMenu.code.doorTitle')}</p>
              <p className="nx-row-meta">{t('nextMenu.code.doorOff')}</p>
            </div>
          )}

          {door.status === 'error' && (
            <div className="nx-unknown" role="alert" data-next-code-door="error">
              <p className="nx-row-title">{t('nextMenu.code.doorTitle')}</p>
              <p className="nx-row-meta">{t('nextMenu.code.unknown')}</p>
              <div className="nx-actions">
                <button type="button" className="nx-btn" data-next-code-retry="" onClick={retryDoor}>
                  {t('nextMenu.code.retry')}
                </button>
              </div>
            </div>
          )}

          <a className="nx-row" href="#/code" data-next-code-today="">
            <span className="nx-mark" data-state={needsYou > 0 ? 'needs' : undefined} aria-hidden />
            <span className="nx-row-title">{t('nextMenu.code.todayTitle')}</span>
            <span className="nx-row-meta">
              {tasksFailed
                ? t('nextMenu.code.unknown')
                : needsYou > 0
                  ? t.plural('nextMenu.code.waiting', needsYou)
                  : t('nextMenu.code.todayNote')}
            </span>
          </a>
        </div>

        <p className="nx-not-yet" data-next-code-lights="">
          {t('nextMenu.code.lightsNotYet')}
        </p>
      </div>
    </SurfaceLayout>
  );
}
