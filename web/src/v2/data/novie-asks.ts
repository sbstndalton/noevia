// Whether Novie asks him something, while the object of her talk (novie-tab.ts) can't say it: her page was not opened in this window yet, or she was locked or out of reach there. Nobody else would
// ask her door then. Only that she asks, and until when, is kept; the question itself is dropped here. Her page's code is not fetched for it. Once she is open there, that object asks, and this is still.
import { useEffect } from 'react';
import { apiFetch } from '../../shared/api';
import { asksOver, herIsHeld, tellQuiet, type Her } from './novie-mood';
import { memoryPercentOf } from './novie-screen-card';
import { switchedOn } from './try-new';
import { clearNavTasksCount, tellNavTasks } from '../shell/nav-tasks';

/** How often: while she is unlocked here or nobody could say, and after a clear "locked". One asking is given up after `patience`, or one that hangs would end them all. A question waits
 *  five minutes at most. While hidden inside our Mac app (`data-noevia-app-bar`), keep only the Tasks count fresh once a minute and drop it if overdue. Tests shorten them. */
export const ASKS_MS = { open: 20_000, hidden: 60_000, overdue: 150_000, shut: 120_000, patience: 15_000, most: 5 * 60_000 };

/** Whether the hidden room should keep polling her status once a minute for the app bar's Tasks count. */
export function shouldPollWhileHidden(visibilityState: string, appBarAttr: string | null): boolean {
  return visibilityState === 'hidden' && (appBarAttr === 'strip' || appBarAttr === 'side');
}

/** Until when her question can be answered, by this device's clock. Zero: none, or she is locked, and then nothing is said. */
export function asksUntil(status: unknown, serverDate: string | null, now: number): number {
  const { unlocked, approval } = (status ?? {}) as { unlocked?: unknown; approval?: { expires?: unknown } | null };
  if (unlocked !== true || !approval) return 0;
  const at = Date.parse(serverDate ?? ''), skew = Math.abs(at - now) > 2000 ? at - now : 0; // no date: not more than 2000, so none
  const left = Date.parse(String(approval.expires)) - (now + skew);
  return left > 0 ? now + Math.min(left, ASKS_MS.most) : 0;
}

/** The task in whose talk she asks, or null for her open one. */
const taskOf = (status: unknown): string | null => { const task = (status as { approval?: { task?: unknown } | null } | null)?.approval?.task; return typeof task === 'string' ? task : null; };

/** Quiet state from `status`, without ever revealing private time or locks. */
function statusQuiet(said: unknown, asks: boolean): Pick<Her, 'mood' | 'working' | 'step' | 'memoryPercent'> {
  const s = (said ?? {}) as { unlocked?: unknown; novie?: unknown; runs?: unknown; doing?: { step?: unknown } | null; memory_percent?: unknown };
  if (s.unlocked !== true) return { mood: null, working: false, step: null, memoryPercent: null };
  const memoryPercent = memoryPercentOf(s.memory_percent);
  if (s.novie === 'away') return { mood: null, working: false, step: null, memoryPercent };
  const mood = s.novie === 'asleep' ? 'asleep' : s.novie === 'awake' ? 'awake' : null;
  const step = mood === 'awake' && typeof s.doing?.step === 'string' ? s.doing.step : null;
  const working = mood === 'awake' && Array.isArray(s.runs) && s.runs.length > 0 && !asks;
  return { mood, working, step, memoryPercent };
}

/** What her door says now; null when it gave no answer in time. One that comes too late counts no more. */
async function status(): Promise<{ said: { unlocked?: unknown }; date: string | null } | null> {
  const stop = new AbortController(), limit = window.setTimeout(() => stop.abort(), ASKS_MS.patience);
  const late = new Promise<never>((_, no) => { stop.signal.addEventListener('abort', () => no(new Error('no answer in time'))); });
  const asked = (async () => {
    const res = await apiFetch('/api/novie-tab/status', { cache: 'no-store', signal: stop.signal });
    const said: unknown = res.ok ? await res.json() : null;
    return said && typeof said === 'object' ? { said, date: res.headers.get('date') } : null;
  })();
  try { return await Promise.race([asked, late]); } catch { return null; } finally { window.clearTimeout(limit); }
}

/** Mounted once, by the shell. `on`: Noevia is Novie's for this account. */
export function useNovieAsks(on: boolean, userId: string): void {
  useEffect(() => {
    if (!on) return undefined;
    let live = true, timer = 0, out = false, lastGoodAt = 0;
    const ask = async () => {
      window.clearTimeout(timer);
      const hiddenInApp = shouldPollWhileHidden(document.visibilityState, document.documentElement.getAttribute('data-noevia-app-bar'));
      let next = hiddenInApp ? ASKS_MS.hidden : ASKS_MS.open;
      if (!out && ((document.visibilityState === 'visible' && !herIsHeld()) || hiddenInApp)) {
        out = true;
        const got = await status();
        out = false;
        // What gave no answer takes nothing back (a question that was there ends with its own time), and is asked again soon.
        if (live && got) {
          const task = taskOf(got.said), { tasks, tasks_need_him: need } = got.said as { tasks?: unknown; tasks_need_him?: unknown };
          lastGoodAt = Date.now();
          // How many of his tasks wait for him, for the menu and app bar: her page may never have been opened in this window, or may be hidden behind Chat/Code. Locked or without them it says nothing.
          if (got.said.unlocked === false) {
            if (switchedOn('tasks', userId)) clearNavTasksCount();
            next = ASKS_MS.shut;
          } else if (typeof tasks === 'number' && switchedOn('tasks', userId)) {
            tellNavTasks({ on: true, count: typeof need === 'number' ? need : null });
          }
          // Where he has tasks switched off, nothing of one is said. Only update mood when her talk isn't already holding it.
          if (!herIsHeld()) {
            const until = task && !switchedOn('tasks', userId) ? 0 : asksUntil(got.said, got.date, Date.now());
            tellQuiet(statusQuiet(got.said, until > 0), until, task);
          }
        } else if (live && hiddenInApp && (lastGoodAt === 0 || Date.now() - lastGoodAt > ASKS_MS.overdue)) {
          // Drop stale Tasks count if an answer is overdue while hidden inside the app.
          if (switchedOn('tasks', userId)) clearNavTasksCount();
        }
      }
      if (live) { window.clearTimeout(timer); timer = window.setTimeout(() => void ask(), next); }
    };
    // While a device sleeps its timers stand still: the clock has the last word, before anything is asked and whoever speaks for her.
    const awake = () => asksOver();
    const back = () => { awake(); if (document.visibilityState === 'visible') void ask(); };
    void ask();
    document.addEventListener('visibilitychange', back);
    for (const e of ['focus', 'pageshow', 'online']) window.addEventListener(e, awake);
    return () => {
      live = false; window.clearTimeout(timer); document.removeEventListener('visibilitychange', back);
      for (const e of ['focus', 'pageshow', 'online']) window.removeEventListener(e, awake);
      tellQuiet({ mood: null, working: false, step: null, memoryPercent: null }, 0);
    };
  }, [on, userId]);
}
