import { useContext, type MouseEvent } from 'react';
import { Sparkles } from 'lucide-react';
import { useFeature } from '../data/features';
import { SessionContext } from '../data/session';
import { isNext } from '../front';
import { useT } from '../i18n';
import '../i18n/shell';
import { activeRouteForSwitch, nextFrontUrl, recordFrontChoice, wasFromRootCutover } from '../lib/front-switch';
import { getSettingsBackHash } from '../next/side/model';
import { useHash } from './routes';

/** Where the server serves the next front end's page to this account. */
export const NEXT_PAGE = '/next';

const isPlainClick = (e: MouseEvent): boolean => !e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey && e.button === 0;

/** The way to the next front end, for the one account the server names (`nextPage`) or when on Today's Noevia after a root cutover,
 *  as a row of a menu or of Settings. Preserves active route context and remembers the choice across reloads. */
export function TryNext({ className = 'nav-i', group }: { className?: string; /** The class of a group of its own around it, where it stands in one: without the row there is none. */ group?: string }) {
  const t = useT();
  const { on } = useFeature('nextPage');
  const userId = useContext(SessionContext)?.user.id ?? '';
  const hash = useHash();
  const fromRoot = !isNext() && typeof window !== 'undefined' && window.location.pathname === '/ui-v2.html' && wasFromRootCutover(userId);
  if ((!on && !fromRoot) || isNext()) return null;
  const href = nextFrontUrl(activeRouteForSwitch(hash, getSettingsBackHash()), { cutoverAtRoot: fromRoot });
  const row = (
    <a
      href={href}
      className={className}
      data-try-next=""
      onClick={(e) => { if (isPlainClick(e)) recordFrontChoice(userId, 'next'); }}
    >
      <Sparkles className="i" strokeWidth={1.6} aria-hidden />
      <span>{t('shell.nav.tryNext')}</span>
    </a>
  );
  return group ? <div className={group}>{row}</div> : row;
}
