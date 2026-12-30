// What today's line above every page says (components/WaitingLine.tsx), in the next front end: a small button at the end of the header, only while something waits. It leads to the same places and,
// like the line, tells nothing of a question and answers none. It pushes nothing down when it comes.
import { useOptionalActiveTasks } from '../data/active-tasks';
import { useHer } from '../data/novie-mood';
import { useWaiting, waitingFrom } from '../data/waiting';
import { withHer } from '../components/WaitingLine';
import { waitingLine } from '../lib/waiting-model';
import { TASKS_SUB } from '../shell/nav-list';
import { parseHash, useHash } from '../shell/routes';
import { useT } from '../i18n';
import '../i18n/next';
import '../i18n/shell';

/** Without the app's list of tasks around it (a page drawn by itself) nobody knows what waits, and nothing is said. */
export function WaitingChip() {
  return useOptionalActiveTasks() ? <Chip /> : null;
}

function Chip() {
  const t = useT(), { code, agents } = useWaiting(), hash = useHash(), { asks, asksIn = null } = useHer();
  const hers = asks && !withHer(hash, asksIn), listed = parseHash(hash).surface === 'waiting';
  const says = listed ? null : waitingLine([code, agents], hash);
  const n = says !== null && says !== 'unknown' ? says.n : 0;
  const all = says === null ? '' : says === 'unknown' ? t('shell.waiting.unknown') : t.plural(says.atLeast ? 'shell.waiting.atLeast' : hers ? 'shell.waiting.more' : 'shell.waiting.line', n);
  return (
    <div role="status" data-active-tasks="" className="nx-waits">
      {hers ? <a href={asksIn ? `#/agents/${TASKS_SUB}/${asksIn}` : '#/agents'} className="nx-chip" data-waiting-line="hers" aria-label={[t('shell.waiting.hers'), n > 0 && all].filter(Boolean).join(' · ')}>{t('next.waits.hers')}</a>
        : says !== null && <a href="#/waiting" className="nx-chip" data-waiting-line={says === 'unknown' ? says : n} aria-label={all} onClick={waitingFrom.note}>{says === 'unknown' ? '?' : t.plural('next.waits', n)}</a>}
    </div>
  );
}
