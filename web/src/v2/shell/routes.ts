import { useSyncExternalStore } from 'react';
import { isHashCommand } from '../lib/entry-routes';

// Five fixed surfaces (NEON plan §2). Hash routing keeps the Phase 1 shell independent of the
// legacy client router and of the server's SPA fallback.
export const SURFACES = ['chat', 'agents', 'projects', 'diary', 'engine', 'spaces', 'assistants', 'ai'] as const;
export type Surface = (typeof SURFACES)[number];

function read(): Surface {
  const id = window.location.hash.replace(/^#\/?/, '').split('/')[0];
  return (SURFACES as readonly string[]).includes(id) ? (id as Surface) : 'chat';
}

/** True when the address names something that is not a surface (an old bookmark such as `#/vault`). */
export function hashIsUnknownSurface(): boolean {
  if (isHashCommand(window.location.hash)) return false; // `#/settings/<page>` and `#/archived` are commands the shell handles, not places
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

/** The surface and second segment as the address reads right now, for code that acts after an await (a hook's value may be stale by then). */
export const currentRoute = (): { surface: Surface; sub: string } => ({ surface: read(), sub: readSub() });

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

/** The hash after the surface, split on `/` (`#/spaces/<space>/<page>` → `[<space>, <page>]`), for a surface with deeper addresses. Read each time the address changes, so a re-render does not make a new array. */
let partsKey = '';
let partsValue: string[] = [];
function readParts(): string[] {
  const key = window.location.hash;
  if (key !== partsKey) { partsKey = key; partsValue = key.replace(/^#\/?/, '').split('/').slice(1).filter(Boolean).map((p) => { try { return decodeURIComponent(p); } catch { return p; } }); }
  return partsValue;
}
export function useHashParts(): string[] {
  return useSyncExternalStore(
    (onChange) => {
      window.addEventListener('hashchange', onChange);
      return () => window.removeEventListener('hashchange', onChange);
    },
    readParts,
    () => [],
  );
}

export function go(surface: Surface, sub?: string) {
  window.location.hash = sub ? `/${surface}/${sub}` : `/${surface}`;
}

/** Go to a deeper address: `goPath('spaces', space, page)` → `#/spaces/<space>/<page>`. Each part is encoded. */
export function goPath(surface: Surface, ...parts: string[]) {
  window.location.hash = ['', surface, ...parts.filter(Boolean).map(encodeURIComponent)].join('/');
}
