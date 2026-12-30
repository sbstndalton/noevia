// Her screen in the next front end (#/workspace/novie-computer). Keeps NextOldBrowser for AppShell, wraps NovieComputer whole, and folds the old agents' remote desktop underneath.
import type { ReactNode } from 'react';
import { FEATURES_CHANGED } from '../../../../shared/features/api';
import { useAgentsAvailable } from '../../../data/agents-availability';
import { useFeature } from '../../../data/features';
import type { HandTools } from '../../../data/novie-hand';
import type { ScreenTools } from '../../../data/novie-screen';
import { useT } from '../../../i18n';
import '../../../i18n/nextMenu';
import '../menu.css';
import { Later, lazyNamed } from '../../../shell/lazy';
import { RemoteDesktop, useRemoteBrowserEnabled } from '../../../surfaces/Agents';

const NovieComputer = lazyNamed(() => import('../../../surfaces/NovieComputer'), 'NovieComputer');

export type ScreenAvailability = 'loading' | 'unknown' | 'off' | 'on';

/** Under her screen (#/workspace/novie-computer) in the next front end: the old agents' browser, folded. It isn't hers, and says so. Only where the server has it. */
export function NextOldBrowser() {
  const t = useT(), there = useRemoteBrowserEnabled(useAgentsAvailable());
  if (there !== true) return null;
  return (
    <details className="nx-under" data-next-old-browser="">
      <summary className="flex min-h-touch cursor-pointer items-center"><b className="nx-row-title">{t('nextMenu.screen.oldBrowser')}</b></summary>
      <RemoteDesktop />
    </details>
  );
}

/** Card for Chat: appears only while she shows her screen, and disappears at once (no exit animation) when she takes it back. */
export function HerScreenCard({ shown, onOpen, children }: { shown: boolean; onOpen?: () => void; children?: ReactNode }) {
  const t = useT();
  if (!shown) return null;
  return (
    <section className="nx-card" data-nx-her-screen-card="">
      <div className="nx-actions">
        <b className="nx-row-title">{t('nextMenu.screen.title')}</b>
        {onOpen
          ? <button type="button" className="nx-chip nx-chip-main" onClick={onOpen}>{t('nextMenu.screen.open')}</button>
          : <a className="nx-chip nx-chip-main" href="#/workspace/novie-computer">{t('nextMenu.screen.open')}</a>}
      </div>
      {children}
    </section>
  );
}

/** Full Her screen page: keeps every control of today's NovieComputer and puts the old agents' browser in a folded section below. */
export function NextHerScreenPage({
  available,
  onRetry,
  tools,
  handTools,
  backHref = '#/agents',
}: {
  available?: ScreenAvailability;
  onRetry?: () => void;
  tools?: ScreenTools;
  handTools?: HandTools;
  backHref?: string;
}) {
  const t = useT();
  const flag = useFeature('workspaceNovieComputer');
  const oldBrowser = useRemoteBrowserEnabled(true);
  const state: ScreenAvailability = available ?? (!flag.known ? 'loading' : flag.failed ? 'unknown' : flag.on ? 'on' : 'off');
  const retry = () => {
    if (onRetry) { onRetry(); return; }
    window.dispatchEvent(new Event(FEATURES_CHANGED));
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col" data-nx-menu-page="screen">
      <div className="nx-page">
        <div className="nx-actions">
          <a className="nx-chip nx-chip-quiet" href={backHref}>{t('nextMenu.screen.backToTalk')}</a>
        </div>
        {state !== 'on' && <h1 className="nx-title">{t('nextMenu.screen.title')}</h1>}
        {state === 'loading' && <p role="status" className="nx-empty">{t('nextMenu.screen.loading')}</p>}
        {state === 'unknown' && (
          <div role="alert" className="nx-unknown">
            <p className="m-0">{t('nextMenu.screen.unknown')}</p>
            <div className="nx-actions">
              <button type="button" className="nx-btn" onClick={retry}>{t('nextMenu.screen.tryAgain')}</button>
            </div>
          </div>
        )}
        {state === 'off' && <p role="status" className="nx-not-yet">{t('nextMenu.screen.unavailable')}</p>}
      </div>

      {state === 'on' && (
        <div className="flex min-h-0 flex-1 flex-col" data-nx-screen-live="">
          <Later fallback={<p role="status" className="nx-empty">{t('nextMenu.screen.loading')}</p>}>
            <NovieComputer tools={tools} handTools={handTools} />
          </Later>
        </div>
      )}

      {oldBrowser === true && (
        <div className="nx-page">
          <details className="nx-card" data-nx-old-browser="">
            <summary className="flex min-h-touch cursor-pointer items-center"><b className="nx-row-title">{t('nextMenu.screen.oldBrowser')}</b></summary>
            <div className="mt-3">
              <RemoteDesktop />
            </div>
          </details>
        </div>
      )}
    </div>
  );
}
