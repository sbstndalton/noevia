// Navigation helper for Tasks side-bar links (item 5 of SUNSET-FEATURES.md).
// Jumps to the requested task group, Schedules section, or Add-a-task composer without editing NextTasks.tsx.
import { goPath } from '../../shell/routes';
import { TASKS_SUB } from '../../shell/nav-list';

export type TasksTarget = 'needs_you' | 'working' | 'waiting' | 'ready' | 'done' | 'schedule' | 'add';

const TARGET_WAIT_MS = 4000;
let activeCancel: (() => void) | null = null;

/** Selector matching the element inside the Tasks board for a given side-bar target. */
export function tasksTargetSelector(target: TasksTarget): string {
  if (target === 'schedule') return '[data-task-schedules]';
  if (target === 'add') return '[data-next-tasks] .nt-foot-run textarea';
  return `[data-task-group="${target}"]`;
}

/** Scroll to and focus the target once present in the DOM. Returns true if handled. */
export function applyTasksTarget(target: TasksTarget, doc: Document = document): boolean {
  const el = doc.querySelector<HTMLElement>(tasksTargetSelector(target));
  if (!el) return false;
  if (target === 'add') {
    el.scrollIntoView({ block: 'center', behavior: 'auto' });
    el.focus({ preventScroll: true });
    return true;
  }
  const reduced = (
    (typeof window !== 'undefined' && Boolean(window.matchMedia?.('(prefers-reduced-motion: reduce)').matches)) ||
    doc.documentElement.dataset.motion === 'reduce'
  );
  el.scrollIntoView({ block: 'start', behavior: reduced ? 'auto' : 'smooth' });
  const focusTarget = el.querySelector<HTMLElement>('button, a, input, [tabindex]') ?? el.querySelector<HTMLElement>('h2') ?? el;
  if (focusTarget.tagName === 'H2' || focusTarget.tagName === 'SECTION') {
    if (!focusTarget.hasAttribute('tabindex')) focusTarget.setAttribute('tabindex', '-1');
  }
  focusTarget.focus({ preventScroll: true });
  return true;
}

/** Open #/agents/our-tasks and jump straight to the requested group, Schedules, or Add-a-task box. */
export function openTasksTarget(target: TasksTarget): void {
  activeCancel?.();
  activeCancel = null;
  if (typeof window === 'undefined' || typeof document === 'undefined') return;
  const onBoard = window.location.hash === `#/agents/${TASKS_SUB}`;
  if (!onBoard) goPath('agents', TASKS_SUB);
  if (applyTasksTarget(target)) return;

  let done = false;
  const stop = () => {
    if (done) return;
    done = true;
    observer.disconnect();
    window.clearTimeout(timer);
    window.removeEventListener('hashchange', onHash);
    if (activeCancel === stop) activeCancel = null;
  };
  const tryNow = () => {
    if (window.location.hash !== `#/agents/${TASKS_SUB}`) {
      stop();
      return;
    }
    if (applyTasksTarget(target)) stop();
  };
  const onHash = () => {
    if (window.location.hash !== `#/agents/${TASKS_SUB}`) stop();
  };
  const observer = new MutationObserver(tryNow);
  observer.observe(document.body, { childList: true, subtree: true });
  window.addEventListener('hashchange', onHash);
  const timer = window.setTimeout(stop, TARGET_WAIT_MS);
  activeCancel = stop;
}
