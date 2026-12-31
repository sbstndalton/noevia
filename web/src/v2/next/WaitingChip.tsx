// What today's line above every page says (components/WaitingLine.tsx), in the next front end: a small button at the end of the header, only while something waits. It leads to the same places and,
// like the line, tells nothing of a question and answers none. It pushes nothing down when it comes.
// Code has its own count in the bar and side list; on a phone at her own places (no Code button in her bar) the chip keeps "Code n" so a waiting approval is never hidden. A plus: there may be more.
import { useContext } from 'react';
import { useOptionalActiveTasks } from '../data/active-tasks';
import { useHer } from '../data/novie-mood';
import { useWaiting, waitingFrom } from '../data/waiting';
import { workspaceFromHash } from '../data/workspaces';
import { withHer } from '../components/WaitingLine';
import { counted, known, waitingLine } from '../lib/waiting-model';
import { isHers, TASKS_SUB } from '../shell/nav-list';
import { useNovieHome } from '../shell/novie-home';
import { parseHash, useHash, useHashParts, useSurface } from '../shell/routes';
import { ShellContext } from '../shell/shell-context';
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
  const t = useT(), { code, agents } = useWaiting(), hash = useHash(), surface = useSurface(), parts = useHashParts(), app = workspaceFromHash(hash);
  const { asks, asksIn = null } = useHer(), novieHome = useNovieHome(), novie = novieHome.on, isMobile = !!useContext(ShellContext)?.isMobile;
  const hers = asks && !withHer(hash, asksIn), listed = parseHash(hash).surface === 'waiting';
  // Phone without a visible Code bar button (her own places, or while whose app it is isn't known yet): keep Code's count or ? in the header chip.
  const showCode = isMobile && (!novieHome.known || (novie && isHers(app ? null : surface, parts, app)));
  const reads = showCode ? [code, agents] : [agents];
  const says = listed ? null : waitingLine(reads, hash);
  const n = says !== null && says !== 'unknown' ? says.n : 0;
  const all = says === null ? '' : says === 'unknown' ? t('shell.waiting.unknown') : t.plural(says.atLeast ? 'shell.waiting.atLeast' : hers ? 'shell.waiting.more' : 'shell.waiting.line', n);
  const pairs = (showCode ? [['code', code], ['agents', agents]] as const : [['agents', agents]] as const);
  const words = pairs.flatMap(([place, read]) => { const k = counted(read).length; return k > 0 ? [`${place === 'agents' && novie ? t('next.menu.earlier') : surfaceLabel(t, place)} ${formatCount(k)}${known(read) ? '' : '+'}`] : []; }), where = words.join(' · ');
  return (
    <div role="status" data-active-tasks="" className="nx-waits">
      {hers ? <a href={asksIn ? `#/agents/${TASKS_SUB}/${asksIn}` : '#/agents'} className="nx-chip" data-waiting-line="hers" aria-label={[t('shell.waiting.hers'), n > 0 && all].filter(Boolean).join(' · ')}>{t('next.waits.hers')}</a>
        : says !== null && <a href="#/waiting" className="nx-chip" data-waiting-line={says === 'unknown' ? says : n} aria-label={says === 'unknown' ? all : `${where}. ${all}`} onClick={waitingFrom.note}>{says === 'unknown' ? '?' : words.length > 1 ? <span className="nx-waits-two">{words.map((x, i) => <span key={x}>{i > 0 && <i> · </i>}{x}</span>)}</span> : where}</a>}
    </div>
  );
}
