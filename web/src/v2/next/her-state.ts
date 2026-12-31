// What she is doing, in a word or two. Shared by the header (Frame.tsx) and the menu footer (HerMenu.tsx) without a circular import.
import type { Her } from '../data/novie-mood';
import type { V2Key } from '../i18n';
import type { TaskLightsSnapshot } from '../lib/dots/task-lights';

const STEPS = new Set(['planning', 'memory', 'reading', 'looking', 'listening', 'searching', 'browsing', 'writing', 'drawing', 'terminal', 'screen', 'helping', 'asking', 'tool', 'thinking']);

/** Null: not asked yet, so nothing is said. `lights`: his tasks as the picture behind the talk knows them (lib/dots/steps.ts), by the same rule: "Here" would say that there
 *  is nothing for him while she works at one of them. */
export const herState = (her: Pick<Her, 'at' | 'asks' | 'working' | 'mood' | 'step'>, lights?: TaskLightsSnapshot): V2Key | null =>
  her.asks ? 'next.her.asks' : her.at === 'checking' && !her.mood && !her.working && !her.step ? null : her.at === 'locked' ? 'next.her.locked' : her.at === 'unreachable' ? 'next.her.away'
    : her.step && STEPS.has(her.step) ? `next.step.${her.step}` as V2Key
    : her.working ? 'next.her.working' : her.mood === 'awake' && lights?.tasks.some((k) => k.state === 'working') ? (lights.known ? 'next.her.onTask' : 'next.unknown') : her.mood === 'awake' ? 'next.her.awake' : her.mood === 'asleep' ? 'next.her.asleep' : 'next.unknown';
