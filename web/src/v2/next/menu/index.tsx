// The pages of her menu in the next front end. Their owner fills this in, a file for each page; until then each says that it isn't there yet.
import { SurfaceLayout } from '../../shell/SurfaceLayout';
import { useT, type V2Key } from '../../i18n';
import '../../i18n/next';
import type { MenuPage } from './pages';
import { OpensHer } from './opens/OpensHer';

export const PAGE_NAME: Record<MenuPage, V2Key> = { search: 'next.menu.search', made: 'next.menu.made', dreams: 'next.menu.dreams', channels: 'next.menu.channels', earlier: 'next.menu.earlier', opens: 'next.menu.opens' };

/** `rest`: what stands after the page's name in the address. */
export function NextMenuPage({ page }: { page: MenuPage; rest: readonly string[] }) {
  const t = useT();
  const name = t(PAGE_NAME[page]);
  if (page === 'opens') return <SurfaceLayout bare runs title={name}><OpensHer /></SurfaceLayout>;
  return <SurfaceLayout title={name}><div className="nx-page"><h1 className="nx-title">{name}</h1><p className="nx-not-yet">{t('next.notYet', { what: name })}</p></div></SurfaceLayout>;
}
