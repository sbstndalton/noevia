// Her place in the next front end (#/workspace/novies-place). Keeps NextThings for AppShell, keeps WorkspaceFrame's sandboxed iframe untouched, and adds a second door to the things she shows.
import { useRef } from 'react';
import { FEATURES_CHANGED } from '../../../../shared/features/api';
import { useFeature } from '../../../data/features';
import { useActiveNovieThings } from '../../../data/novie-things';
import { WORKSPACES } from '../../../data/workspaces';
import { useT } from '../../../i18n';
import '../../../i18n/nextMenu';
import '../menu.css';
import { go } from '../../../shell/routes';
import { WorkspaceFrame } from '../../../shell/WorkspaceBar';
import { NovieThingHost, NovieThingsRailRows, useThingSideLayout } from '../../../surfaces/NovieThings';

export type PlaceStatus = 'loading' | 'unknown' | 'empty' | 'ready';

const NOVIES_PLACE = WORKSPACES.find((w) => w.id === 'novies-place')!;

/** Under her own page (#/workspace/novies-place) in the next front end: what she shows him. Locked, or not asked yet: nobody knows whether there is anything, so nothing is said. */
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

/** Shows Novie's sandboxed page (never loosening its sandbox) and any live things she is currently showing. */
export function NextHerPlacePage({
  status,
  onRetry,
  backHref = '#/agents',
}: {
  status?: PlaceStatus;
  onRetry?: () => void;
  backHref?: string;
}) {
  const t = useT();
  const flag = useFeature('workspaceNoviesPlace');
  const roomRef = useRef<HTMLDivElement>(null);
  const side = useThingSideLayout(roomRef);
  const { store, state: things } = useActiveNovieThings();
  const state: PlaceStatus = status ?? (!flag.known ? 'loading' : flag.failed ? 'unknown' : flag.on ? 'ready' : 'empty');
  const retry = () => {
    if (onRetry) { onRetry(); return; }
    window.dispatchEvent(new Event(FEATURES_CHANGED));
  };

  return (
    <div ref={roomRef} className="flex min-h-0 flex-1 flex-col" data-nx-menu-page="place">
      <div className="nx-page">
        <div className="nx-actions">
          <a className="nx-chip nx-chip-quiet" href={backHref}>{t('nextMenu.place.backToTalk')}</a>
        </div>
        <h1 className="nx-title">{t('nextMenu.place.title')}</h1>
        {state === 'loading' && <p role="status" className="nx-empty">{t('nextMenu.place.loading')}</p>}
        {state === 'unknown' && (
          <div role="alert" className="nx-unknown">
            <p className="m-0">{t('nextMenu.place.unknown')}</p>
            <div className="nx-actions">
              <button type="button" className="nx-btn" onClick={retry}>{t('nextMenu.place.tryAgain')}</button>
            </div>
          </div>
        )}
        {state === 'empty' && <p role="status" className="nx-empty">{t('nextMenu.place.empty')}</p>}
      </div>

      {state === 'ready' && (
        <div className="flex min-h-0 flex-1 flex-col" data-nx-place-frame="">
          <WorkspaceFrame workspace={NOVIES_PLACE} />
        </div>
      )}

      <div className="nx-page" data-nx-place-things="">
        <h2 className="nx-heading">{t('nextMenu.place.thingsHeading')}</h2>
        {store && things.openIds.length > 0
          ? (
            <div className="nx-group">
              <NovieThingsRailRows onNavigate={() => {}} />
            </div>
          )
          : <p className="nx-empty">{t('nextMenu.place.thingsEmpty')}</p>}
      </div>

      {store && <NovieThingHost store={store} side={side} />}
    </div>
  );
}
