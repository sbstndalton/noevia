// The pages of her menu in the next front end. Their owner fills this in, a file for each page; until then each says that it isn't there yet.
import { useMemo, useSyncExternalStore } from 'react';
import { SurfaceLayout } from '../../shell/SurfaceLayout';
import { useT, type V2Key } from '../../i18n';
import '../../i18n/next';
import '../../i18n/shell';
import { useSession } from '../../data/session';
import { useNovieHome } from '../../shell/novie-home';
import { novieTabOf } from '../../data/novie-tab';
import { useTasksOf } from '../../data/novie-tasks';
import { useHerAt } from '../../data/novie-mood';
import { NextChannelsPage } from './channels';
import { NextCodePage } from './code';
import { NextEarlierPage } from './earlier';
import { NextMadePage } from './made';
<<<<<<< HEAD
import { NextSearchPage } from './search';
import { menuPicture, type MenuPage } from './pages';
import { useMenuSky } from './sky';
=======
import { NextSearchPage, type SearchMadeFile } from './search';
import type { MenuPage } from './pages';
import { useBehindHer } from '../../lib/dots/shown';
>>>>>>> next/ours
import { Sky } from '../Sky';
import { SkyRoom } from '../sky-room';
import { OpensHer } from './opens/OpensHer';
import './menu.css';

export const PAGE_NAME: Record<MenuPage, V2Key> = { search: 'next.menu.search', made: 'next.menu.made', channels: 'next.menu.channels', earlier: 'next.menu.earlier', opens: 'next.menu.opens', code: 'shell.nav.code' };

<<<<<<< HEAD
/** The picture is the page's own or what she is doing (sky.ts). The lights of her tasks are on all of them. `rest`: what stands after the page's name in the address. */
export function NextMenuPage(props: { page: MenuPage; rest: readonly string[] }) {
  return <div className="nxm-ground"><Sky {...useMenuSky(menuPicture(props.page))} /><SkyRoom.Provider value><Page {...props} /></SkyRoom.Provider></div>;
=======
/** Reads tasks and made files strictly from lists already held in memory by this tab — never fetches, never Diary, and nothing while she is locked. */
function SearchWithMemory() {
  const { user } = useSession();
  const novieOn = useNovieHome().on;
  const herOpen = useHerAt() === 'open';
  const userId = user?.id ?? '';
  if (!novieOn || !userId || !herOpen) return <NextSearchPage tasks={null} made={null} />;
  return <UnlockedSearch userId={userId} />;
}

function UnlockedSearch({ userId }: { userId: string }) {
  const tab = useMemo(() => novieTabOf(userId), [userId]);
  const tabState = useSyncExternalStore(tab.subscribe, tab.snapshot, tab.snapshot);
  const tasksState = useTasksOf(tab.tasks);
  const unlocked = tabState.at === 'open';
  const tasks = unlocked && tasksState.on && !tasksState.lost && tasksState.list ? tasksState.list.rows : null;
  const made = useMemo((): SearchMadeFile[] | null => {
    if (!unlocked) return null;
    const seen = new Set<string>();
    const out: SearchMadeFile[] = [];
    for (const line of tabState.lines) {
      if (line.kind !== 'said' || !line.made?.length) continue;
      for (const m of line.made) {
        if (seen.has(m.made)) continue;
        seen.add(m.made);
        out.push({ made: m, task: null });
      }
    }
    if (tasksState.on && !tasksState.lost) {
      for (const [taskId, entry] of Object.entries(tasksState.tasks)) {
        for (const line of entry.it?.talk ?? []) {
          if (!line.made?.length) continue;
          for (const m of line.made) {
            if (seen.has(m.made)) continue;
            seen.add(m.made);
            out.push({ made: m, task: taskId });
          }
        }
      }
    }
    return out.length ? out : null;
  }, [unlocked, tabState.lines, tasksState.on, tasksState.lost, tasksState.tasks]);
  return <NextSearchPage tasks={tasks} made={made} />;
}

/** Code has its lines, what she made the paper boat. Behind the others stands what she is doing, else the sun; never the Diary's moon. The lights of her tasks are on all of them. `rest`: what stands after the page's name in the address. */
export function NextMenuPage(props: { page: MenuPage; rest: readonly string[] }) {
  const her = useBehindHer(), own = props.page === 'code' ? 'code' : props.page === 'made' ? 'boat' : null;
  return <div className="nxm-ground"><Sky picture={own ?? her.picture} works={!own && her.works} calm={!own && !!her.between} /><SkyRoom.Provider value>{props.page === 'search' ? <SearchWithMemory /> : <Page {...props} />}</SkyRoom.Provider></div>;
>>>>>>> next/ours
}

function Page({ page, rest }: { page: MenuPage; rest: readonly string[] }) {
  const t = useT();
  if (page === 'code') return <NextCodePage />;
  if (page === 'made') return <NextMadePage />;
  if (page === 'channels') return <NextChannelsPage rest={rest} />;
  if (page === 'earlier') return <NextEarlierPage />;
  const name = t(PAGE_NAME[page]);
  if (page === 'opens') return <SurfaceLayout bare runs title={name}><OpensHer /></SurfaceLayout>;
  return <SurfaceLayout title={name}><div className="nx-page"><h1 className="nx-title">{name}</h1><p className="nx-not-yet">{t('next.notYet', { what: name })}</p></div></SurfaceLayout>;
}
