import { useContext, useEffect, useRef, useState } from 'react';
import { DiarySurface } from '../../surfaces/Diary';
import { Button } from '../../components/ui/button';
import { useNovieTab, type NovieTab } from '../../data/novie-tab';
import { SessionContext } from '../../data/session';
import { useNovieHome } from '../../shell/novie-home';
import { go } from '../../shell/routes';
import { Column, SurfaceLayout } from '../../shell/SurfaceLayout';
import { useT } from '../../i18n';
import '../../i18n/diary';
import '../../i18n/nextDiary';
import './diary-next.css';

/** So long the page waits for her door before it opens without an answer: he never loses the way to his Diary. */
const PATIENCE_MS = 4000;

/** The Diary in the new front: today's page with its own top and foot (DiaryTop, DiaryUnder), covered while her door says that she is locked. */
export function NextDiary() {
  const home = useNovieHome(), user = useContext(SessionContext)?.user;
  return home.on && user ? <Covered userId={user.id} /> : <DiarySurface />;
}

/** Only "locked" covers. A door that can't be reached, or takes too long, says nothing: then the Diary is open as in today's front. */
export function Covered({ userId, given }: { userId: string; given?: NovieTab }) {
  const [her] = useNovieTab(userId, given);
  const shown = useRef(false);
  const [late, setLate] = useState(false);
  useEffect(() => { const timer = setTimeout(() => setLate(true), PATIENCE_MS); return () => clearTimeout(timer); }, []);
  if (her.at === 'locked') return <Cover />;
  if (her.at !== 'checking' || late) shown.current = true;
  return shown.current ? <DiarySurface /> : <Cover checking />;
}

/** Nothing of the Diary is on the page behind it, and nothing of it is read meanwhile. What he had begun to write is kept in this tab (data/diary-talk-draft.ts). */
function Cover({ checking }: { checking?: boolean }) {
  const t = useT();
  return (
    <SurfaceLayout title={t('diary.title')}>
      <Column width="diary"><div className="nd-cover" data-diary-cover={checking ? 'checking' : 'locked'}>
        {checking ? <p role="status">{t('nextDiary.checking')}</p> : <>
          <h2 className="nd-big display">{t('nextDiary.locked')}</h2>
          <p>{t('nextDiary.lockedMore')}</p>
          <Button variant="brand" data-diary-unlock="" onClick={() => go('agents')}>{t('nextDiary.unlock')}</Button>
        </>}
      </div></Column>
    </SurfaceLayout>
  );
}
