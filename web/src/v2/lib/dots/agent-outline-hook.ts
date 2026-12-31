// React subscription hook for agent-pushed outline pictures (agent-outline.ts).
// Immediately returns null and clears any stored outline when safety-gated (private, sleep, Stop, locked, Diary, or asks/card).
import { useEffect, useSyncExternalStore } from 'react';
import { clearAgentOutline, getAgentOutline, subscribeAgentOutline } from './agent-outline';
import type { Picture } from './pictures';

export function useAgentOutline(target: string | null, blocked: boolean): Picture | null {
  const stored = useSyncExternalStore(
    subscribeAgentOutline,
    () => (target && !blocked ? getAgentOutline(target) : null),
    () => null,
  );

  useEffect(() => {
    if (blocked && target) clearAgentOutline(target);
  }, [blocked, target]);

  return blocked || !target ? null : stored;
}
