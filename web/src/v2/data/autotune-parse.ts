// Plain parsing of GET /api/models/autotune (no imports, so it can be tested alone).
export interface TuneStep { id: string; label: string; status: string }
export interface TuneStatus {
  job: { model: string; status: string; phase: string; error: string; steps: TuneStep[]; models: { model: string; base: string }[] } | null;
  history: { at: number; specLabel: string; generation: number | null }[];
}

export function parseAutotune(v: Record<string, unknown>): TuneStatus {
  const j = v.job && typeof v.job === 'object' ? (v.job as Record<string, unknown>) : null;
  const objs = (x: unknown): Record<string, unknown>[] => (Array.isArray(x) ? x : []).filter((i): i is Record<string, unknown> => !!i && typeof i === 'object');
  const models = j ? objs(j.models) : [];
  // The current job shape keeps its steps under models[].phases[]; the old top-level `steps` is the fallback.
  const phaseSteps = models.flatMap((m) => objs(m.phases).flatMap((ph) => objs(ph.steps)));
  const steps = j ? (phaseSteps.length > 0 ? phaseSteps : objs(j.steps)) : [];
  const history = Array.isArray(v.history) ? (v.history as Record<string, unknown>[]) : [];
  return {
    job: j ? {
      model: String(j.model ?? ''), status: String(j.status ?? ''), phase: String(j.phase ?? ''), error: typeof j.error === 'string' ? j.error : '',
      models: models.map((m) => ({ model: String(m.model ?? ''), base: String(m.base ?? '') })),
      steps: steps.map((s) => ({ id: String(s.id ?? s.label ?? ''), label: String(s.label ?? ''), status: String(s.status ?? '') })).filter((s) => s.label),
    } : null,
    history: history.map((h) => ({ at: typeof h.at === 'number' ? h.at : 0, specLabel: String(h.specLabel ?? ''), generation: typeof h.generation === 'number' ? h.generation : null })),
  };
}
