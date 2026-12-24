// What he can choose for Novie from her message box. Everything comes from her door: what is set now, and what there is to choose. The page shows what the
// door says, never what it last sent. A part that her door can't read is missing, and then nothing of it is shown.
export interface NovieChoices {
  /** An empty list: only this one, so its name is a plain word. */
  model: { now: string; name: string } | null;
  /** `rereads`: after a change she reads the whole talk again once. */
  thinking: { now: string; list: string[]; holds: 'talk' | 'everywhere'; rereads: boolean } | null;
}
export type ChoiceKind = 'thinking';

const text = (v: unknown): v is string => typeof v === 'string' && v !== '';
export function readChoices(answer: unknown): NovieChoices | null {
  const { model: m, thinking: t } = (answer ?? {}) as { model?: Record<string, unknown>; thinking?: Record<string, unknown> };
  const model = m && text(m.now) ? { now: m.now, name: text(m.name) ? m.name : m.now } : null;
  const thinking = t && text(t.now) && Array.isArray(t.list) && t.list.every(text) && t.list.includes(t.now) && (t.holds === 'talk' || t.holds === 'everywhere')
    ? { now: t.now, list: t.list as string[], holds: t.holds, rereads: t.rereads === true } as const : null;
  return model || thinking ? { model, thinking } : null;
}
