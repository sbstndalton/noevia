// Under her screen (#/workspace/novie-computer) in the next front end: the old agents' browser, folded. It isn't hers, and says so. Only where the server has it.
import { useAgentsAvailable } from '../../../data/agents-availability';
import { useT } from '../../../i18n';
import '../../../i18n/nextMenu';
import '../menu.css';
import { RemoteDesktop, useRemoteBrowserEnabled } from '../../../surfaces/Agents';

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
