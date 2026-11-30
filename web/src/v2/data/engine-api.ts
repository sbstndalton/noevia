import { apiFetch } from '../../shared/api';
import { parseAutotune, type TuneStatus } from './autotune-parse';
import { t } from '../i18n';
import '../i18n/engine';

// Engine tabs on the existing routes (the classic Models page proves them): download jobs
// (/api/model-manager/downloads, administrators), auto-tune status (/api/models/autotune) and the
// inference machines (/api/models/machines, administrators). Reads only here; changes stay in the
// classic Models page until v2 gets its own confirm flows.

export class EngineAccessError extends Error {
  constructor(readonly status: number) { super(status === 403 || status === 401 ? t('engine.api.adminOnly') : t('engine.api.answered', { status: String(status) })); }
}

async function readJson(path: string, init?: RequestInit): Promise<Record<string, unknown>> {
  const r = await apiFetch(path, init);
  const v = (await r.json().catch(() => ({}))) as Record<string, unknown>;
  if (!r.ok) throw typeof v.error === 'string' && r.status !== 403 && r.status !== 401 ? new Error(v.error) : new EngineAccessError(r.status);
  return v;
}

export interface DownloadJob { id: string; repo: string; filename: string; status: string; error: string | null; pct: number; speedH: string; etaH: string }

export async function fetchDownloadJobs(): Promise<DownloadJob[]> {
  const v = await readJson('/api/model-manager/downloads');
  const jobs = Array.isArray(v.jobs) ? v.jobs : [];
  return jobs.filter((j): j is Record<string, unknown> => !!j && typeof j === 'object').map((j) => ({
    id: String(j.id ?? ''), repo: String(j.repo ?? ''), filename: String(j.filename ?? ''), status: String(j.status ?? ''),
    error: typeof j.error === 'string' ? j.error : null, pct: typeof j.pct === 'number' ? j.pct : 0,
    speedH: typeof j.speedH === 'string' ? j.speedH : '', etaH: typeof j.etaH === 'string' ? j.etaH : '',
  })).filter((j) => j.id);
}

export async function cancelDownloadJob(id: string): Promise<void> {
  // An empty JSON object as the body, as the classic Models page sent it (the server reads a body on every POST).
  await readJson(`/api/model-manager/downloads/${encodeURIComponent(id)}/cancel`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{}' });
}

export type { TuneStep, TuneStatus } from './autotune-parse';

export async function fetchAutotuneStatus(model: string): Promise<TuneStatus> {
  return parseAutotune(await readJson(`/api/models/autotune?model=${encodeURIComponent(model)}`));
}
