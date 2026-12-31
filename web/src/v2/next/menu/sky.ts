// What stands behind the pages of her menu and behind her screen.
import { useBehindHer } from '../../lib/dots/shown';
import type { SkyProps } from '../Sky';

/** `own`: the page's own picture, which stands still, but for the magnifying glass while she really looks. Else her step while she is at one, the boat on the water while she sleeps, and the sun.
 *  Never the planet, which belongs to his tasks, nor the Diary's moon. */
export function useMenuSky(own: 'code' | 'boat' | 'look' | null): Pick<SkyProps, 'picture' | 'works' | 'calm'> {
  const her = useBehindHer(), planet = her.picture === 'planet';
  if (own) return { picture: own, works: own === 'look' && her.picture === 'look' && her.works };
  return planet ? { picture: 'rest', works: false } : { picture: her.picture, works: her.works, calm: !!her.between };
}
