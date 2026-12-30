// What of hers is covered while she is locked: Tasks, the Diary, her screen and what she made. The shell puts it around them, so no page has to think of it; the talk shows its lock itself,
// and Code and Settings are never covered. Covered, nothing of the page is drawn, not even hidden.
import { useContext, useEffect, useRef, useState, type ReactNode } from 'react';
import { useNovieTab, type NovieTab } from '../data/novie-tab';
import { SessionContext } from '../data/session';
import { useT } from '../i18n';
import '../i18n/next';
import '../i18n/novie';
import { useNovieHome } from '../shell/novie-home';
import { SurfaceLayout } from '../shell/SurfaceLayout';
import { Locked } from './chat/Locked';

/** So long he waits for his Diary while nobody can say whether she is locked. */
export const DIARY_WAITS_MS = 4000;

export function Cover({ title, diary, tab, children }: { title: string; /** The Diary opens where her door gives no answer: he never loses the way to it. */ diary?: boolean; tab?: NovieTab; children: ReactNode }) {
  // Without her there is no lock, and no door to ask.
  return useNovieHome().on ? <Covered title={title} diary={diary} tab={tab}>{children}</Covered> : <>{children}</>;
}

function Covered({ title, diary, tab: given, children }: { title: string; diary?: boolean; tab?: NovieTab; children: ReactNode }) {
  const t = useT(), user = useContext(SessionContext)?.user, [state, tab] = useNovieTab(user?.id ?? '', given);
  const [late, setLate] = useState(false), stood = useRef(false), { at } = state;
  const waits = at === 'checking' && !stood.current && !(diary && late);
  useEffect(() => {
    if (!diary || at !== 'checking') return undefined;
    const soon = window.setTimeout(() => setLate(true), DIARY_WAITS_MS);
    return () => window.clearTimeout(soon);
  }, [diary, at]);
  // Once open it isn't taken away for a question that is only being asked again; only "locked" covers it.
  useEffect(() => { stood.current = at === 'locked' ? false : stood.current || !waits; }, [at, waits]);
  if (at !== 'locked' && !waits) return <>{children}</>;
  return (
    <SurfaceLayout bare runs title={title}>
      {at === 'locked' ? <Locked state={state} tab={tab} /> : <p role="status" className="nx-lock-wait" data-next-checking="">{t('novie.checking')}</p>}
    </SurfaceLayout>
  );
}
