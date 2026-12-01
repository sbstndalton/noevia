import { apiFetch } from '../../shared/api';
import { EngineAccessError } from './engine-api';
import { parsePlacement, type PlacementReading } from './engine-placement-parse';

/** What GET /api/engine/placement answered:
 *  - `available: false`: a 404. The server's Engine view switch is off or this server does not have the route yet. Nothing new is shown and nobody asks again.
 *  - `available: true` with a `reading`: the placement of each resident model; `reading` is null when the answer was not the placement shape. */
export type PlacementAnswer = { available: false } | { available: true; reading: PlacementReading | null };

/** Any other failure (a 5xx, a dropped connection) throws, so the poller keeps the last good answer and backs off. A 401 or 403 (not an administrator)
 *  stops the poller for good: members are never shown a placement. */
export async function fetchPlacement(): Promise<PlacementAnswer> {
  const r = await apiFetch('/api/engine/placement');
  if (r.status === 404) return { available: false };
  if (!r.ok) throw new EngineAccessError(r.status);
  const body = await r.json().catch(() => null);
  return { available: true, reading: parsePlacement(body) };
}
