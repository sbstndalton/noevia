import { Sparkles } from 'lucide-react';
import { useFeature } from '../data/features';
import { isNext } from '../front';
import { useT } from '../i18n';
import '../i18n/shell';

/** Where the server serves the next front end's page to this account. */
export const NEXT_PAGE = '/next';

/** The way to the next front end, for the one account the server names (`nextPage`), as a row of a menu or of Settings. A plain link in the same tab; nothing for everybody else, and nothing
 *  on that page itself, whose menu has the way back (next/HerMenu.tsx). */
export function TryNext({ className = 'nav-i', group }: { className?: string; /** The class of a group of its own around it, where it stands in one: without the row there is none. */ group?: string }) {
  const t = useT(), { on } = useFeature('nextPage');
  if (!on || isNext()) return null;
  const row = <a href={NEXT_PAGE} className={className} data-try-next=""><Sparkles className="i" strokeWidth={1.6} aria-hidden /><span>{t('shell.nav.tryNext')}</span></a>;
  return group ? <div className={group}>{row}</div> : row;
}
