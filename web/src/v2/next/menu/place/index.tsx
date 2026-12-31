// Her own page (#/workspace/novies-place) in the next front end, under the header every page has, and below it what she shows him. Today's menu has these rows; hers there has none. A row opens the thing in Chat, as ever: only there
// does a question of hers stand above it.
import { useActiveNovieThings } from '../../../data/novie-things';
import { useHer } from '../../../data/novie-mood';
import { useT } from '../../../i18n';
import '../../../i18n/nextMenu';
import '../menu.css';
import { go } from '../../../shell/routes';
import { WORKSPACES } from '../../../data/workspaces';
import { WorkspaceFrame } from '../../../shell/WorkspaceBar';
import { NovieThingsRailRows } from '../../../surfaces/NovieThings';
import '../../../i18n/next';
import { NextHead } from '../../Head';
import { Sky } from '../../Sky';
import { SkyRoom } from '../../sky-room';
import { useMenuSky } from '../sky';
import '../hers.css';

/** Locked, or not asked yet: nobody knows whether there is anything, so nothing is said. */
export function NextThings() {
  const t = useT(), { store, state } = useActiveNovieThings();
  if (!store || state.openIds.length === 0) return null;
  return (
    <section className="nx-under" data-next-things="" aria-label={t('nextMenu.place.thingsHeading')}>
      <h2 className="nx-menu-cat">{t('nextMenu.place.thingsHeading')}</h2>
      <NovieThingsRailRows onNavigate={() => go('agents')} />
    </section>
  );
}

/** Absent, locked, or invalid: nothing is drawn. */
export function NextMemoryPercent() {
  const t = useT(), { memoryPercent } = useHer();
  if (typeof memoryPercent !== 'number' || !Number.isInteger(memoryPercent) || memoryPercent < 0 || memoryPercent > 100) return null;
  return (
    <section className="nx-under nx-memory" data-next-memory-percent={String(memoryPercent)} aria-label={t('nextMenu.place.memoryHeading')}>
      <div className="nx-memory-row">
        <h2 className="nx-menu-cat nx-memory-head">{t('nextMenu.place.memoryHeading')}</h2>
        <span className="nx-memory-val" data-memory-value="">{memoryPercent}%</span>
      </div>
      <div className="nx-memory-track" role="meter" aria-valuenow={memoryPercent} aria-valuemin={0} aria-valuemax={100} aria-label={t('nextMenu.place.memoryLabel', { percent: String(memoryPercent) })}>
        <div className="nx-memory-fill" style={{ width: `${memoryPercent}%` }} />
      </div>
    </section>
  );
}

const PLACE = WORKSPACES.find((w) => w.id === 'novies-place')!;
export function NextPlace() {
  const t = useT(), sky = useMenuSky(null);
  return (
    <div className="nxm-ground">
      <Sky {...sky} />
      <SkyRoom.Provider value>
        <NextHead title={t('next.menu.place')} heading={false} />
        <div className="nx-scroll nx-place-scroll run-scroll" data-sky-scroll="">
          <div data-sky-stage="" aria-hidden="true" />
          <div className="nx-page nx-place-head">
            <h1 className="nx-title">{t('next.menu.place')}</h1>
            <p className="nx-subtitle">{t('nextMenu.place.subtitle')}</p>
          </div>
          <WorkspaceFrame workspace={PLACE} framed />
          <NextMemoryPercent />
          <NextThings />
        </div>
      </SkyRoom.Provider>
    </div>
  );
}
