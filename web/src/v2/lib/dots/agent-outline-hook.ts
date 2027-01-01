// React subscription hook for agent-pushed outline pictures (agent-outline.ts).
// Immediately returns null, clears stored outlines, and rejects incoming pushes while safety-gated
// (private, sleep, Stop, locked, Diary, idle, or asks/card).
import { useEffect, useSyncExternalStore } from 'react';
import { blockAgentOutline, getAgentOutline, subscribeAgentOutline } from './agent-outline';
import type { Picture } from './pictures';

export function useAgentOutline(target: string | null, blocked: boolean, globalBlock = false): Picture | null {
  const stored = useSyncExternalStore(
    subscribeAgentOutline,
    () => (target && !blocked && !globalBlock ? getAgentOutline(target) : null),
    () => null,
  );

  useEffect(() => {
    if (!blocked && !globalBlock) return undefined;
    const releases: (() => void)[] = [];
    if (globalBlock) releases.push(blockAgentOutline('*'));
    if (blocked && target) releases.push(blockAgentOutline(target));
    return () => {
      for (const release of releases) release();
    };
  }, [blocked, globalBlock, target]);

  return blocked || globalBlock || !target ? null : stored;
}
