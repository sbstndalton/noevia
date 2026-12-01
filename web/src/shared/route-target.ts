import type { RouteReason, RouteTarget } from './types';

// The routing reasons a reply can carry, as catalogue keys, and the guard that tells a real route target from anything else
// (it was in components/RouteControls.tsx, whose buttons are classic-only).
export const REASON_KEY: Record<RouteReason, 'chat.routing.reason.mode' | 'chat.routing.reason.userChoice' | 'chat.routing.reason.forceLocal' | 'chat.routing.reason.sensitiveRule' | 'chat.routing.reason.failClosed' | 'chat.routing.reason.checkUnavailable' | 'chat.routing.reason.remembered'> = {
  mode: 'chat.routing.reason.mode',
  'user-choice': 'chat.routing.reason.userChoice',
  'force-local': 'chat.routing.reason.forceLocal',
  'sensitive-rule': 'chat.routing.reason.sensitiveRule',
  'fail-closed': 'chat.routing.reason.failClosed',
  'check-unavailable': 'chat.routing.reason.checkUnavailable',
  remembered: 'chat.routing.reason.remembered',
};

export function isRouteTarget(v: unknown): v is RouteTarget {
  const o = v as RouteTarget | null;
  return !!o && (o.route === 'local' || o.route === 'cloud') && typeof o.reason === 'string' && o.reason in REASON_KEY;
}
