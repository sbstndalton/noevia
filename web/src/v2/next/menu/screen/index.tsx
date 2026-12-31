// Her screen (#/workspace/novie-computer) in the next front end, under the header every page has. Below it the old agents' browser, folded. It isn't hers, and says so. Only where the server has it.
import { useAgentsAvailable } from '../../../data/agents-availability';
import { useT } from '../../../i18n';
import '../../../i18n/nextMenu';
import '../menu.css';
import '../../../i18n/next';
import '../../../i18n/shell';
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

/** `there`: her computer answers. Without it the page says so, and the way back to her is there. */
export function NextScreen({ there }: { there: boolean }) {
  const t = useT(), sky = useMenuSky(null);
  if (there) {
    return (
      <div className="nxm-ground">
        <Sky {...sky} />
        <SkyRoom.Provider value>
          <NextHead title={t('next.menu.screen')} />
          <div className="nx-screen-scroll run-scroll" data-sky-scroll="">
            <div data-sky-stage="" aria-hidden="true" />
            <NovieComputer framed back={t('next.screen.back')} />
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
