// On a computer the list of tasks stands beside the talk (#side in the concept). It is the list of the page of tasks (next/tasks), fetched only where there is room for it; while she is locked, without tasks, or while a
// list or a page of hers stands there, the column is not.
import { lazy, Suspense, useRef, useSyncExternalStore } from 'react';
import type { NovieTab } from '../../data/novie-tab';

const TasksBeside = lazy(() => import('../tasks/NextTasks').then((m) => ({ default: m.TasksBeside }), () => ({ default: (() => null) as unknown as typeof import('../tasks/NextTasks').TasksBeside })));
const WIDE = '(min-width: 1120px)';
const subscribe = (tell: () => void) => { const m = window.matchMedia?.(WIDE); m?.addEventListener?.('change', tell); return () => m?.removeEventListener?.('change', tell); };
const wide = (): boolean => !!window.matchMedia?.(WIDE).matches;

/** `asks`: she asks for a permission. The column doesn't come in then, because it would push her question aside just when he presses; one that stands there stays. */
export function Beside({ tab, asks }: { tab: NovieTab; asks: boolean }) {
  const room = useSyncExternalStore(subscribe, wide, () => false), el = useRef<HTMLElement>(null);
  if (!room || (asks && !el.current?.querySelector('[data-next-beside]'))) return null;
  return <aside ref={el} className="nxc-side"><Suspense fallback={null}><TasksBeside tab={tab} /></Suspense></aside>;
}
