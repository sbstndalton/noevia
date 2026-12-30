import { useMemo } from 'react';
import { useHer } from '../data/novie-mood';
import { useSession } from '../data/session';
import { useNavTasks } from '../shell/nav-tasks';
import { levelFor, logoInside } from './logo';

/** The logo of the next front end at this width. Its lights are what is known of her: she works, and something of his tasks needs him. */
export function NextLogo({ size }: { size: number }) {
  const { working, asks } = useHer(), { count } = useNavTasks(useSession().user.id), needs = asks || !!count; // both are always asked: a hook that is skipped when she asks takes the page down
  const level = levelFor(size * Math.min(3, typeof window === 'undefined' ? 1 : window.devicePixelRatio || 1));
  const inside = useMemo(() => ({ __html: logoInside(level, { working, needs }) }), [level, working, needs]);
  return <svg className="nx-logo" width={size} height={size} viewBox="0 0 48 48" aria-hidden="true" data-lit={[working && 'working', needs && 'needs'].filter(Boolean).join(' ') || undefined} dangerouslySetInnerHTML={inside} />;
}
