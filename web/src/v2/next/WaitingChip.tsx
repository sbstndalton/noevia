// What today's line above every page says (components/WaitingLine.tsx), in the next front end: a small button at the end of the header, only while something waits. It leads to the same places and,
// like the line, tells nothing of a question and answers none. It pushes nothing down when it comes.
// It names what it counts, "Code 1 · Earlier 2" (the old agents' tasks, as her menu calls them): her tasks have their own number on Tasks, and two bare numbers would seem to say two things about the same. A plus: there may be more.
import { useOptionalActiveTasks } from '../data/active-tasks';
import { useHer } from '../data/novie-mood';
import { useWaiting, waitingFrom } from '../data/waiting';
import { withHer } from '../components/WaitingLine';
import { counted, known, waitingLine } from '../lib/waiting-model';
import { TASKS_SUB } from '../shell/nav-list';
import { useNovieHome } from '../shell/novie-home';
import { parseHash, useHash } from '../shell/routes';
import { useT } from '../i18n';
import { formatCount } from '../i18n/format';
import { surfaceLabel } from '../i18n/labels';
import '../i18n/next';
import '../i18n/shell';

/** Without the app's list of tasks around it (a page drawn by itself) nobody knows what waits, and nothing is said. */
export function WaitingChip() {
  return useOptionalActiveTasks() ? <Chip /> : null;
}

function Chip() {
  const t = useT(), { code, agents } = useWaiting(), hash = useHash(), { asks, asksIn = null } = useHer(), novie = useNovieHome().on;
  const hers = asks && !withHer(hash, asksIn), listed = parseHash(hash).surface === 'waiting';
  const says = listed ? null : waitingLine([code, agents], hash);
  const n = says !== null && says !== 'unknown' ? says.n : 0;
  const all = says === null ? '' : says === 'unknown' ? t('shell.waiting.unknown') : t.plural(says.atLeast ? 'shell.waiting.atLeast' : hers ? 'shell.waiting.more' : 'shell.waiting.line', n);
  const parts = ([['code', code], ['agents', agents]] as const).flatMap(([place, read]) => { const k = counted(read).length; return k > 0 ? [`${place === 'agents' && novie ? t('next.menu.earlier') : surfaceLabel(t, place)} ${formatCount(k)}${known(read) ? '' : '+'}`] : []; }), where = parts.join(' · ');
  return (
    <div role="status" data-active-tasks="" className="nx-waits">
      {hers ? <a href={asksIn ? `#/agents/${TASKS_SUB}/${asksIn}` : '#/agents'} className="nx-chip" data-waiting-line="hers" aria-label={[t('shell.waiting.hers'), n > 0 && all].filter(Boolean).join(' · ')}>{t('next.waits.hers')}</a>
        : says !== null && <a href="#/waiting" className="nx-chip" data-waiting-line={says === 'unknown' ? says : n} aria-label={says === 'unknown' ? all : `${where}. ${all}`} onClick={waitingFrom.note}>{says === 'unknown' ? '?' : parts.length > 1 ? <span className="nx-waits-two">{parts.map((x, i) => <span key={x}>{i > 0 && <i> · </i>}{x}</span>)}</span> : where}</a>}
    </div>
  );
}
