// Her screen (#/workspace/novie-computer) in the next front end, under the header every page has. Below it the old agents' browser, folded. It isn't hers, and says so. Only where the server has it.
import { useContext, useMemo, useSyncExternalStore } from 'react';
import { dropHidden, showDirectionControls } from '../../../../shared/visible-controls';
import { useAgentsAvailable } from '../../../data/agents-availability';
import { novieTabOf, type Line, type NovieTab } from '../../../data/novie-tab';
import { useTasksOf } from '../../../data/novie-tasks';
import { SessionContext } from '../../../data/session';
import { useT } from '../../../i18n';
import '../../../i18n/nextMenu';
import '../../../i18n/nextTasks';
import '../../../i18n/novie';
import '../menu.css';
import '../../../i18n/next';
import '../../../i18n/shell';
import { novieMessagePlainText } from '../../../lib/novie-cards';
import { TASKS_SUB } from '../../../shell/nav-list';
import { goPath } from '../../../shell/routes';
import { SurfaceLayout } from '../../../shell/SurfaceLayout';
import { RemoteDesktop, useRemoteBrowserEnabled } from '../../../surfaces/Agents';
import { NovieComputer } from '../../../surfaces/NovieComputer';
import { HerFoot } from '../../chat/HerFoot';
import { NextHead } from '../../Head';
import { Sky } from '../../Sky';
import { SkyRoom } from '../../sky-room';
import { useMenuSky } from '../sky';
import '../hers.css';

export function NextOldBrowser() {
  const t = useT(), there = useRemoteBrowserEnabled(useAgentsAvailable());
  if (there !== true) return null;
  return (
    <details className="nx-under" data-next-old-browser="">
      <summary className="nx-row-title flex min-h-touch cursor-pointer items-center">{t('nextMenu.screen.oldBrowser')}</summary>
      <RemoteDesktop />
    </details>
  );
}

/** Reads only what the open tab already holds in memory (zero new requests): the task she works on and the last lines of the talk, only while unlocked. */
export function ScreenUnder({ tab: given }: { tab?: NovieTab }) {
  const userId = useContext(SessionContext)?.user?.id ?? '';
  if (!given && !userId) return null;
  return <ScreenUnderOpen tab={given} userId={userId} />;
}

function ScreenUnderOpen({ tab: given, userId }: { tab?: NovieTab; userId: string }) {
  const t = useT();
  const tab = useMemo(() => given ?? novieTabOf(userId), [given, userId]);
  const state = useSyncExternalStore(tab.subscribe, tab.snapshot, tab.snapshot);
  const tasksState = useTasksOf(tab.tasks);
  if (state.at !== 'open') return null;
  const working = tasksState.on && !tasksState.lost && tasksState.list
    ? tasksState.list.rows.find((r) => r.state === 'working') ?? null
    : null;
  const recent = state.lines
    .filter((l): l is Extract<Line, { kind: 'said' }> => l.kind === 'said' && !l.cut && l.result !== 'failed' && !!l.text.trim())
    .slice(-4);
  if (!working && !recent.length) return null;
  return (
    <div className="nx-screen-under" data-next-screen-under="">
      {working && (
        <section aria-label={t('nextMenu.screen.sheIsOn')} data-next-screen-working={working.task}>
          <h2 className="nx-heading">{t('nextMenu.screen.sheIsOn')}</h2>
          <div className="nx-group" data-sky-glass="">
            <a
              href={`#/agents/${TASKS_SUB}/${encodeURIComponent(working.task)}`}
              className="nx-row"
              onClick={(e) => {
                if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
                e.preventDefault();
                goPath('agents', TASKS_SUB, working.task);
              }}
            >
              <span className="nx-mark" data-state="working" aria-hidden />
              <b className="nx-row-title" dir="auto">{showDirectionControls(working.title)}</b>
              <small className="nx-row-meta">{t('nextTasks.g.working')}</small>
            </a>
          </div>
        </section>
      )}
      {recent.length > 0 && (
        <div className="nx-screen-talk" data-next-screen-talk="">
          {recent.map((line) => (
            <p
              key={line.id}
              dir="auto"
              data-sky-glass={line.who === 'him' ? '' : undefined}
              className={line.who === 'him' ? 'nx-bubble' : 'nx-reply'}
            >
              {line.who === 'novie' ? novieMessagePlainText(line.text, t('novie.card.bad')) : dropHidden(line.text)}
            </p>
          ))}
        </div>
      )}
    </div>
  );
}

/** `there`: her computer answers. Without it the page says so, and the way back to her is there. */
export function NextScreen({ there }: { there: boolean }) {
  const t = useT(), sky = useMenuSky(null);
  if (there) {
    return (
      <div className="nxm-ground">
        <Sky {...sky} />
        <SkyRoom.Provider value>
          <NextHead title={t('next.menu.screen')} heading={false} />
          <div className="nx-screen-scroll run-scroll" data-sky-scroll="">
            <div data-sky-stage="" aria-hidden="true" />
            <NovieComputer framed back={t('next.screen.back')} />
            <ScreenUnder />
          </div>
          <HerFoot />
        </SkyRoom.Provider>
      </div>
    );
  }
  return (
    <div className="nxm-ground"><Sky {...sky} /><SkyRoom.Provider value>
      <SurfaceLayout title={t('next.menu.screen')}><div className="nx-page">
        <p role="status" className="nx-unknown" data-next-no-screen="">{t('next.screen.none')}</p>
        <div className="nx-actions"><a className="nx-chip" href="#/agents" data-next-screen-back="">{t('next.screen.back')}</a></div>
      </div></SurfaceLayout>
    </SkyRoom.Provider></div>
  );
}
