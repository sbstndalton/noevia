import { useSyncExternalStore } from 'react';

// Five fixed surfaces (NEON plan §2). Hash routing keeps the Phase 1 shell independent of the
// legacy client router and of the server's SPA fallback.
export const SURFACES = ['chat', 'agents', 'projects', 'diary', 'engine'] as const;
export type Surface = (typeof SURFACES)[number];

function read(): Surface {
  const id = window.location.hash.replace(/^#\/?/, '').split('/')[0];
  return (SURFACES as readonly string[]).includes(id) ? (id as Surface) : 'chat';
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

export function go(surface: Surface) {
  window.location.hash = `/${surface}`;
}
