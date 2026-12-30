// On a computer the list of tasks stands beside the talk (#side in the concept). It is the list of the page of tasks (next/tasks), fetched only where there is room for it; while she is locked, without tasks, or while a
// list or a page of hers stands there, the column is not.
import { lazy, Suspense, useSyncExternalStore } from 'react';
import type { NovieTab } from '../../data/novie-tab';

const TasksBeside = lazy(() => import('../tasks/NextTasks').then((m) => ({ default: m.TasksBeside }), () => ({ default: (() => null) as unknown as typeof import('../tasks/NextTasks').TasksBeside })));
const WIDE = '(min-width: 900px)';
const subscribe = (tell: () => void) => { const m = window.matchMedia?.(WIDE); m?.addEventListener?.('change', tell); return () => m?.removeEventListener?.('change', tell); };
const wide = (): boolean => !!window.matchMedia?.(WIDE).matches;

export function Beside({ tab }: { tab: NovieTab }) {
  return useSyncExternalStore(subscribe, wide, () => false) ? <aside className="nxc-side"><Suspense fallback={null}><TasksBeside tab={tab} /></Suspense></aside> : null;
}
