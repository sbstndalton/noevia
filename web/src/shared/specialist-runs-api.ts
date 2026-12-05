import { apiFetch } from './api';

export type SpecialistRunSummaryStatus = 'running' | 'finished' | 'error' | 'cancelled';

export interface SpecialistRun {
  runId: string;
  id?: string;
  specialistId?: string;
  chatId?: string | null;
  status?: SpecialistRunSummaryStatus;
  createdAt?: string;
  finishedAt?: string | null;
  error?: string | null;
  result?: unknown;
}

export class SpecialistRunHttpError extends Error {
  constructor(message: string, readonly status: number, readonly code?: string) {
    super(message);
    this.name = 'SpecialistRunHttpError';
  }
}

async function readRunError(res: Response, fallback: string): Promise<SpecialistRunHttpError> {
  let message = fallback;
  let code: string | undefined;
  try {
    const body = await res.json() as { error?: unknown; code?: unknown };
    if (typeof body?.error === 'string' && body.error) message = body.error;
    if (typeof body?.code === 'string' && body.code) code = body.code;
  } catch { /* keep fallback */ }
  return new SpecialistRunHttpError(message, res.status, code);
}

const enc = encodeURIComponent;

export async function startSpecialistRun(
  specialistId: string,
  body: { message: string; runId?: string; chatId?: string; model?: string },
  signal?: AbortSignal,
): Promise<{ run: SpecialistRun; runId: string }> {
  const res = await apiFetch(`/api/specialists/${enc(specialistId)}/runs`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
    signal,
  });
  if (!res.ok) throw await readRunError(res, `Run failed to start (${res.status})`);
  const data = await res.json() as { run?: SpecialistRun };
  const run = data?.run;
  const runId = typeof run?.id === 'string' && run.id ? run.id : typeof run?.runId === 'string' && run.runId ? run.runId : '';
  if (!run || !runId) throw new SpecialistRunHttpError('Run response was invalid.', res.status);
  return { run, runId };
}

export async function openSpecialistRunEvents(
  specialistId: string,
  runId: string,
  opts?: { lastEventId?: string | null; after?: string | null; signal?: AbortSignal },
): Promise<Response> {
  const headers: Record<string, string> = { Accept: 'text/event-stream' };
  let query = '';
  if (opts?.lastEventId) {
    headers['Last-Event-ID'] = opts.lastEventId;
  } else if (opts?.after) {
    query = `?after=${enc(opts.after)}`;
  }
  const res = await apiFetch(`/api/specialists/${enc(specialistId)}/runs/${enc(runId)}/events${query}`, {
    method: 'GET',
    headers,
    signal: opts?.signal,
  });
  if (!res.ok) throw await readRunError(res, `Run stream failed (${res.status})`);
  if (!res.body) throw new SpecialistRunHttpError('Run stream had no body.', res.status);
  return res;
}

export async function cancelSpecialistRun(specialistId: string, runId: string, reason = 'user_cancelled'): Promise<void> {
  const res = await apiFetch(`/api/specialists/${enc(specialistId)}/runs/${enc(runId)}/cancel`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ reason }),
  });
  if (!res.ok) throw await readRunError(res, `Cancel failed (${res.status})`);
}
export async function getSpecialistRun(
  specialistId: string,
  runId: string,
  signal?: AbortSignal,
): Promise<{ run: SpecialistRun }> {
  const res = await apiFetch(`/api/specialists/${enc(specialistId)}/runs/${enc(runId)}`, {
    method: 'GET',
    signal,
  });
  if (!res.ok) throw await readRunError(res, `Run lookup failed (${res.status})`);
  const data = await res.json() as { run?: unknown };
  const run = data?.run;
  if (
    !run ||
    typeof run !== 'object' ||
    typeof (run as SpecialistRun).runId !== 'string' ||
    !(run as SpecialistRun).runId
  ) {
    throw new SpecialistRunHttpError('Run response was invalid.', res.status);
  }
  return { run: run as SpecialistRun };
}

export async function resumeSpecialistInterrupt(
  specialistId: string,
  runId: string,
  body: { interruptId: string; toolCallId: string; approved: boolean; answer?: unknown },
  signal?: AbortSignal,
): Promise<{ ok: boolean; runId?: string; status?: string }> {
  const res = await apiFetch(`/api/specialists/${enc(specialistId)}/runs/${enc(runId)}/interrupt`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      action: 'resume',
      interruptId: body.interruptId,
      toolCallId: body.toolCallId,
      approved: body.approved,
      ...(body.answer !== undefined ? { answer: body.answer } : {}),
    }),
    signal,
  });
  if (!res.ok) throw await readRunError(res, '');
  return await res.json() as { ok: boolean; runId?: string; status?: string };
}
