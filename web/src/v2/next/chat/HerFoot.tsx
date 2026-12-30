// The message box on her other pages (Her screen, What she made): the same box with the same draft as in the talk. What he sends goes into the talk; he stays where he is, and a line leads there.
// While she asks to be allowed something there is no box here: that stands only in the talk, and the header's chip leads to it.
import { useContext, useState } from 'react';
import { useNovieTab, type NovieTab } from '../../data/novie-tab';
import { SessionContext } from '../../data/session';
import { useT } from '../../i18n';
import '../../i18n/next';
import { useRunFoot } from '../../lib/run-foot';
import { Box } from '../../surfaces/NovieChat';
import './foot.css';

/** `runs`: the page scrolls on beneath it. Without it the box has its own place under the page. */
export function HerFoot({ tab: given, runs = false }: { tab?: NovieTab; runs?: boolean }) {
  const t = useT(), user = useContext(SessionContext)?.user, [state, tab] = useNovieTab(user?.id ?? '', given), foot = useRunFoot(), [sent, setSent] = useState(false);
  if (state.at !== 'open' || state.card) return null;
  return (
    <div ref={runs ? foot : undefined} className={runs ? 'run-foot nt-foot-run nx-foot' : 'nt-foot-run nx-foot'} data-next-foot="">
      <p role="status" className="nx-foot-sent">{sent && !state.note && <a href="#/agents" data-next-foot-talk="">{t('next.foot.sent')}</a>}</p>
      <Box state={state} tab={tab} away={() => setSent(true)} />
    </div>
  );
}
