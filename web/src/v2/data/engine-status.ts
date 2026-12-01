import { useEffect, useState } from 'react';
import { fetchStats } from '../../shared/api';
import type { LiveStats } from '../../shared/types';

/** The real engine state from GET /api/stats (null until the first answer, or when it cannot be read). */
export function useEngineStats(pollMs = 30_000): LiveStats | null {
  const [stats, setStats] = useState<LiveStats | null>(null);
  useEffect(() => {
    let live = true;
    const read = () => { if (document.visibilityState === 'visible') fetchStats().then((s) => { if (live) setStats(s); }).catch(() => { if (live) setStats(null); }); };
    read();
    const timer = window.setInterval(read, pollMs);
    return () => { live = false; window.clearInterval(timer); };
  }, [pollMs]);
  return stats;
}
