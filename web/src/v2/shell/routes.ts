import { useSyncExternalStore } from 'react';

// Five fixed surfaces (NEON plan §2). Hash routing keeps the Phase 1 shell independent of the
// legacy client router and of the server's SPA fallback.
export const SURFACES = ['chat', 'agents', 'projects', 'diary', 'engine'] as const;
export type Surface = (typeof SURFACES)[number];

function read(): Surface {
  const id = window.location.hash.replace(/^#\/?/, '').split('/')[0];
  return (SURFACES as readonly string[]).includes(id) ? (id as Surface) : 'chat';
}

/** True when the address names something that is not a surface (an old bookmark such as `#/vault`). */
export function hashIsUnknownSurface(): boolean {
  const id = window.location.hash.replace(/^#\/?/, '').split('/')[0];
  return id !== '' && !(SURFACES as readonly string[]).includes(id);
}

export function useSurface(): Surface {
  return useSyncExternalStore(
    (onChange) => {
      window.addEventListener('hashchange', onChange);
      return () => window.removeEventListener('hashchange', onChange);
    },
    read,
    () => 'chat' as Surface,
  );
}

/** Second hash segment (`#/agents/tasks` → `tasks`), for a surface's own sub-tabs. */
function readSub(): string {
  return window.location.hash.replace(/^#\/?/, '').split('/')[1] ?? '';
}

export function useSubroute(): string {
  return useSyncExternalStore(
    (onChange) => {
      window.addEventListener('hashchange', onChange);
      return () => window.removeEventListener('hashchange', onChange);
    },
    readSub,
    () => '',
  );
}

export function go(surface: Surface, sub?: string) {
  window.location.hash = sub ? `/${surface}/${sub}` : `/${surface}`;
}
