import type { Provider } from '../../shared/types';
import type { ProviderStatusEntry } from '../../shared/providers-api';

// A connected cloud model as a chat's own choice (L2's contract, dormant until the server builds it): ONE combined id in the chat's `model` field,
// `provider:<row-id>/<model>`. The row id is [A-Za-z0-9._-]{1,64}, the model plain text [A-Za-z0-9._:/-] up to 128 with no `//`, `..` or leading `/` (no address
// can hide in it). Such a turn runs without Diary or brain context.

export const CLOUD_PREFIX = 'provider:';
const ROW_ID = /^[A-Za-z0-9._-]{1,64}$/;
const MODEL_ID = /^[A-Za-z0-9._:/-]{1,128}$/;

/** Whether a chat's model string names a cloud model (the server's own test: it starts with `provider:`). */
export const isCloudModel = (model: string | null | undefined): boolean => typeof model === 'string' && model.startsWith(CLOUD_PREFIX);

/** The combined id for one provider row's model, or null when either part is not plain text. */
export function cloudModelId(rowId: string, modelId: string): string | null {
  if (!ROW_ID.test(rowId) || !MODEL_ID.test(modelId)) return null;
  if (modelId.includes('//') || modelId.includes('..') || modelId.startsWith('/')) return null;
  return `${CLOUD_PREFIX}${rowId}/${modelId}`;
}

/** The model's own name inside a combined id (what the chip and the row show). */
export function cloudModelName(id: string): string {
  if (!isCloudModel(id)) return id;
  const at = id.indexOf('/');
  return at > 0 ? id.slice(at + 1) : id.slice(CLOUD_PREFIX.length);
}

export interface CloudGroup { providerId: string; label: string; models: { id: string; name: string }[] }

/** The cloud models a person may pick for one chat: rows that are enabled, are not the engine, answered "ready", and their chat models that did not fail.
 *  Anything whose id is not plain text is left out. Empty when there is none (the group is then not drawn). */
export function cloudGroups(providers: Provider[] | null | undefined, status: ProviderStatusEntry[] | null | undefined): CloudGroup[] {
  if (!providers || !status) return [];
  const out: CloudGroup[] = [];
  for (const p of providers) {
    if (p.enabled === false || p.driver === 'noevia-engine') continue;
    const s = status.find((x) => x.id === p.id);
    if (!s || s.status !== 'ready') continue;
    const models = (s.models ?? []).filter((m) => m.kind === 'chat' && !m.failed).flatMap((m) => { const id = cloudModelId(p.id, m.id); return id ? [{ id, name: m.id }] : []; });
    if (models.length) out.push({ providerId: p.id, label: p.label, models });
  }
  return out;
}
