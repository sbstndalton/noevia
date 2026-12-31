import { useMemo } from 'react';
import { useHer } from '../data/novie-mood';
import { useSession } from '../data/session';
import { useTaskLights } from '../lib/dots/task-lights';
import { useNavTasks } from '../shell/nav-tasks';
import { levelFor, logoInside } from './logo';

/** The logo of the next front end at this width. Its lights are what is known of her: she works, something needs him, or something is ready. */
export function NextLogo({ size }: { size: number }) {
  const { working, asks } = useHer(), { count } = useNavTasks(useSession().user.id), lights = useTaskLights();
  const needs = asks || !!count, ready = lights.known && lights.tasks.some((k) => k.state === 'ready');
  const level = levelFor(size * Math.min(3, typeof window === 'undefined' ? 1 : window.devicePixelRatio || 1));
  // Keep all three <g class="nx-lit-*"> groups mounted per resolution so opacity transitions play without remounting nodes.
  const inside = useMemo(() => ({ __html: logoInside(level, { working: true, needs: true, ready: true }) }), [level]);
  return <svg className="nx-logo" width={size} height={size} viewBox="0 0 48 48" aria-hidden="true" data-lit={[working && 'working', needs && 'needs', ready && 'ready'].filter(Boolean).join(' ') || undefined} dangerouslySetInnerHTML={inside} />;
}
