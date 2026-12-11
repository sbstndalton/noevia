import { apiFetch } from '../../shared/api';
import { EngineAccessError } from './engine-api';
import { parseDevices, type DevicesReading } from './engine-devices-parse';

/** What GET /api/engine/devices answered:
 *  - `available: false`: a 404. The server's Engine view switch is off or this server does not have the route yet. Nothing new is shown and nobody asks again.
 *  - `available: true` with a `reading`: the devices of each machine; `reading` is null when the answer was not the devices shape. */
export type DevicesAnswer = { available: false } | { available: true; reading: DevicesReading | null };

/** Any other failure (a 5xx, a dropped connection) throws, so the poller keeps the last good answer and backs off. A 401 or 403 stops the poller for good. */
export async function fetchDevices(): Promise<DevicesAnswer> {
  const r = await apiFetch('/api/engine/devices');
  if (r.status === 404) return { available: false };
  if (!r.ok) throw new EngineAccessError(r.status);
  const body = await r.json().catch(() => null);
  return { available: true, reading: parseDevices(body) };
}
