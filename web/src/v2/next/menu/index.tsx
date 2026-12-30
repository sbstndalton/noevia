// The pages of her menu in the next front end. Their owner fills this in, a file for each page; until then each says that it isn't there yet.
import { SurfaceLayout } from '../../shell/SurfaceLayout';
import { useT, type V2Key } from '../../i18n';
import '../../i18n/next';
import '../../i18n/shell';
import { NextChannelsPage } from './channels';
import { NextCodePage } from './code';
import { NextEarlierPage } from './earlier';
import { NextMadePage } from './made';
import { NextSearchPage } from './search';
import type { MenuPage } from './pages';
import { useBehindHer } from '../../lib/dots/shown';
import { Sky } from '../Sky';
import { SkyRoom } from '../sky-room';
import { OpensHer } from './opens/OpensHer';
import './menu.css';

export const PAGE_NAME: Record<MenuPage, V2Key> = { search: 'next.menu.search', made: 'next.menu.made', channels: 'next.menu.channels', earlier: 'next.menu.earlier', opens: 'next.menu.opens', code: 'shell.nav.code' };

/** Code has its lines, what she made the paper boat, search the magnifying glass over lines. Behind the others stands her real step when there is one, else the sun (or boat on water when asleep); never the planet or Diary's moon. The lights of her tasks are on all of them. `rest`: what stands after the page's name in the address. */
export const menuPicture = (page: MenuPage): 'code' | 'boat' | 'look' | null =>
  page === 'code' ? 'code' : page === 'made' ? 'boat' : page === 'search' ? 'look' : null;

export function NextMenuPage(props: { page: MenuPage; rest: readonly string[] }) {
  const her = useBehindHer(), own = menuPicture(props.page);
  const picture = own ?? (her.picture === 'planet' ? 'rest' : her.picture);
  const works = own === 'look' ? her.works && her.picture === 'look' : !own && her.picture !== 'planet' && her.works;
  return <div className="nxm-ground"><Sky picture={picture} works={works} calm={!own && her.picture !== 'planet' && !!her.between} /><SkyRoom.Provider value><Page {...props} /></SkyRoom.Provider></div>;
}

function Page({ page, rest }: { page: MenuPage; rest: readonly string[] }) {
  const t = useT();
  if (page === 'code') return <NextCodePage />;
  if (page === 'search') return <NextSearchPage />;
  if (page === 'made') return <NextMadePage />;
  if (page === 'channels') return <NextChannelsPage rest={rest} />;
  if (page === 'earlier') return <NextEarlierPage />;
  const name = t(PAGE_NAME[page]);
  if (page === 'opens') return <SurfaceLayout bare runs title={name}><OpensHer /></SurfaceLayout>;
  return <SurfaceLayout title={name}><div className="nx-page"><h1 className="nx-title">{name}</h1><p className="nx-not-yet">{t('next.notYet', { what: name })}</p></div></SurfaceLayout>;
}
