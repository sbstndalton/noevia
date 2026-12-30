import { ChevronRight, ShieldAlert } from 'lucide-react';
import { useHer } from '../data/novie-mood';
import { useWaiting, waitingFrom } from '../data/waiting';
import { useComesCalmly } from '../lib/calm-hands';
import { waitingLine } from '../lib/waiting-model';
import { parseHash, useHash } from '../shell/routes';
import '../i18n/shell';
import { useT } from '../i18n';
import './waiting.css';

/** Her talk itself, where her question stands. */
const withHer = (hash: string): boolean => { const { known, surface, rest } = parseHash(hash); return known && surface === 'agents' && !rest[0]; };

/** The line above every page while something waits for his answer. It only leads there; nothing is asked or answered here, and nothing of a question is told.
 *  A question of Novie's comes first, because it waits five minutes at most: the line then leads to her talk, and says beside it how much else there is.
 *  `codeListed`: Code's own list is on this screen and shows its tasks under "Waiting for you", other projects' in a line of their own. Then this line speaks only of the rest.
 *  `only`: nothing but hers (above the list of the others, and in the Settings dialog, which lies over the page and its line).
 *  `data-active-tasks`: a very small phone puts the line away while the keyboard is open (tokens.css, data-little-room). */
export function WaitingLine({ codeListed = false, only }: { codeListed?: boolean; only?: 'hers' }) {
  const t = useT();
  const { code, agents } = useWaiting();
  const hash = useHash();
  const hers = useHer().asks && !withHer(hash);
  const says = only ? null : waitingLine(codeListed ? [agents] : [code, agents], hash);
  const more = hers || (codeListed && code.items.length > 0);
  const words = says === null ? '' : says === 'unknown' ? t('shell.waiting.unknown') : t.plural(says.atLeast ? 'shell.waiting.atLeast' : more ? 'shell.waiting.more' : 'shell.waiting.line', says.n);
  const n = says !== null && says !== 'unknown' ? says.n : 0;
  /** Not known in full: there may be more than that. */
  const plus = says !== null && (says === 'unknown' || says.atLeast) ? '+' : '';
  // It pushes the page down when it comes, so it doesn't come under a press.
  const comes = useComesCalmly(hers || says !== null, hash);
  return (
    <div role="status" data-active-tasks="" className="waiting-slot">
      {!comes ? null : hers ? (
        <a href="#/agents" className="waiting-line" data-waiting-line="hers" data-short={`${1 + n}${plus}`}>
          <ShieldAlert className="waiting-mark" strokeWidth={1.75} aria-hidden />
          <span>{t('shell.waiting.hers')}{n > 0 && <span className="waiting-rest">{` · ${words}`}</span>}</span>
          <ChevronRight className="waiting-go" strokeWidth={1.75} aria-hidden />
        </a>
      ) : says !== null && (
        <a href="#/waiting" className="waiting-line" data-waiting-line={says === 'unknown' ? says : says.n} data-short={says === 'unknown' ? '?' : `${n}${plus}`} onClick={waitingFrom.note}>
          <ShieldAlert className="waiting-mark" strokeWidth={1.75} aria-hidden />
          <span>{words}</span>
          <ChevronRight className="waiting-go" strokeWidth={1.75} aria-hidden />
        </a>
      )}
    </div>
  );
}
