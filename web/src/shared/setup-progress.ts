// sbstndalton/noevia#2478: which of the setup wizard's optional steps the account has passed, kept on the
// server in the account's preferences record (`setupDone`), so a resumed wizard opens at the first step not
// passed: a member who leaves the Diary off and presses Continue resumes past it, and one who ticks the Diary
// but signs out before the storage choice resumes at the Diary step. Only loadSetupSteps and saveSetupSteps
// touch the network; the rest is pure.
import { apiFetch } from './api';

export type SetupStep = 'provider' | 'diary' | 'backup' | 'prefs' | 'passkey';

/** The steps in the wizard's order (the server keeps the same list, in this order). */
export const SETUP_STEPS: readonly SetupStep[] = ['provider', 'diary', 'backup', 'prefs', 'passkey'];

/** The steps a preferences record says were passed, in their own order. A record without the field has passed
 *  none; `null` means no record could be read, and the wizard falls back to what the account shows (#2474). */
export function recordedSteps(record: unknown): SetupStep[] | null {
  if (!record || typeof record !== 'object' || Array.isArray(record)) return null;
  const raw = (record as { setupDone?: unknown }).setupDone;
  const list: unknown[] = Array.isArray(raw) ? raw : [];
  return SETUP_STEPS.filter((s) => list.includes(s));
}

/** The passed steps once `step` is passed too: in their own order, each once. */
export function withStep(done: readonly SetupStep[], step: SetupStep): SetupStep[] {
  return SETUP_STEPS.filter((s) => s === step || done.includes(s));
}

/** Where a resumed wizard opens: the first step of `order` (the steps this account sees) not passed, the last
 *  one when every earlier one is. Without a record, `guess` (#2474's reading of the account). */
export function resumeAt<G extends string>(order: readonly SetupStep[], done: readonly SetupStep[] | null, guess: G): SetupStep | G {
  if (!done) return guess;
  return order.find((s) => !done.includes(s)) ?? order[order.length - 1] ?? guess;
}

/** The steps the account has passed, read from its preferences record; null when it cannot be read. */
export async function loadSetupSteps(): Promise<SetupStep[] | null> {
  try {
    const r = await apiFetch('/api/account/preferences');
    return r.ok ? recordedSteps(await r.json()) : null;
  } catch { return null; }
}

/** Records every step passed so far (the server keeps the whole list it is sent). */
export async function saveSetupSteps(steps: readonly SetupStep[]): Promise<void> {
  const r = await apiFetch('/api/account/preferences', { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ setupDone: steps }) });
  if (!r.ok) throw Error('Could not save the setup step.');
}
