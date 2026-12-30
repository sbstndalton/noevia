// Under her own page (#/workspace/novies-place) in the next front end: what she shows him. Today's menu has these rows; hers there has none. A row opens the thing in Chat, as ever: only there
// does a question of hers stand above it.
import { useActiveNovieThings } from '../../../data/novie-things';
import { useT } from '../../../i18n';
import '../../../i18n/nextMenu';
import '../menu.css';
import { go } from '../../../shell/routes';
import { NovieThingsRailRows } from '../../../surfaces/NovieThings';

/** Locked, or not asked yet: nobody knows whether there is anything, so nothing is said. */
export function NextThings() {
  const t = useT(), { store, state } = useActiveNovieThings();
  if (!store || state.openIds.length === 0) return null;
  return (
    <section className="nx-under" data-next-things="" aria-label={t('nextMenu.place.thingsHeading')}>
      <h2 className="nx-menu-cat">{t('nextMenu.place.thingsHeading')}</h2>
      <NovieThingsRailRows onNavigate={() => go('agents')} />
    </section>
  );
}
