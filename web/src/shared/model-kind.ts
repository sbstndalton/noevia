import { isSystemModel } from './model-system';
import type { ModelKind } from './types';

// Which models can answer a chat-generation prompt (#206, #228, #248).
// When the server sends `kind` (chat|vision|drafter|embedding|reranker|decision|projector|control|system) or
// explicit `chatCapable` / `servable` flags, those are authoritative. The name/label regex below is kept ONLY
// as a fallback for older servers that omit all three fields.
const NON_CHAT_LABEL = /^(embedding|embeddings|rerank|reranking|reranker)$/i;
const NON_CHAT_NAME = /embed|rerank/i;
const DRAFTER_PATTERN = /(?:^|[-_/])(dflash|dspark|draft|drafter|mtp|eagle)(?:$|[-_./])/i;
const PROJECTOR_PATTERN = /(?:^|[-_/])(mmproj|projector)(?:$|[-_./])/i;
const CONTROL_PATTERN = /(?:^|[-_/])(control|controlvector)(?:$|[-_./])/i;
const CHAT_KINDS = new Set<string>(['chat', 'vision']);
const ALL_KINDS = new Set<string>(['chat', 'vision', 'drafter', 'embedding', 'reranker', 'decision', 'projector', 'control', 'system']);

export function isChatGenerationModel(name: string, labels: readonly string[] = []): boolean {
  const n = String(name || '').trim();
  // The system decision model comes from the explicit system kind the server reports, never its name (#1179).
  if (!n || isSystemModel(n) || NON_CHAT_NAME.test(n)) return false;
  return !labels.some((l) => NON_CHAT_LABEL.test(l));
}

export interface ChatKindRow {
  name: string;
  labels?: readonly string[];
  kind?: ModelKind | string;
  chatCapable?: boolean;
  servable?: boolean;
  system?: boolean;
  sidecarProtected?: boolean;
  targetModel?: string | null;
  shape?: { arch?: string; label?: string } | null;
}

/** #248: whether a model row is a chat-kind model, independent of current runtime `servable`.
 *  Failed-load, `engine_unsupported`, and `projector_mismatch` chat models have `chatCapable: true` and
 *  `servable: false` on the live server; keeping kind separate from `servable` ensures they stay in Chat models
 *  (with their error state) instead of being misclassified as helpers, and stays aligned with server role rules.
 *  Falls back to the name/label regex ONLY when both `kind` and `chatCapable` are absent on an older server. */
export function isChatKindRow(row: ChatKindRow): boolean {
  if (row.system === true) return false;
  if (typeof row.kind === 'string' && ALL_KINDS.has(row.kind)) {
    return CHAT_KINDS.has(row.kind) && row.chatCapable !== false;
  }
  if (row.chatCapable !== undefined) {
    return row.chatCapable !== false;
  }
  return isChatGenerationModel(row.name, row.labels ?? []);
}

/** #228 / #248: whether a model row can be offered/listed as a servable chat model right now. */
export function isChatModelRow(row: ChatKindRow): boolean {
  return isChatKindRow(row) && row.servable !== false;
}

/** #228: whether the picker lists a row. Kept as an alias/helper for callers that only have flag fields. */
export const isListableChatRow = (row: { kind?: ModelKind | string; chatCapable?: boolean; servable?: boolean; system?: boolean }): boolean => {
  if (row.system === true) return false;
  if (typeof row.kind === 'string' && ALL_KINDS.has(row.kind)) {
    return CHAT_KINDS.has(row.kind) && row.chatCapable !== false && row.servable !== false;
  }
  return row.chatCapable !== false && row.servable !== false;
};

/** Classify a non-chat helper model into its plain role kind for badge display. */
export function helperKindOf(row: ChatKindRow): Exclude<ModelKind, 'chat' | 'vision'> | 'other' {
  if (typeof row.kind === 'string' && ALL_KINDS.has(row.kind) && !CHAT_KINDS.has(row.kind)) {
    return row.kind as Exclude<ModelKind, 'chat' | 'vision'>;
  }
  if (row.system === true) return 'decision';
  const labels = row.labels ?? [];
  const arch = row.shape?.arch ?? '';
  const name = row.name ?? '';
  if (labels.some((l) => /rerank/i.test(l)) || /rerank/i.test(name)) return 'reranker';
  if (labels.some((l) => /embed/i.test(l)) || /embed/i.test(name) || /bert|embedding/i.test(arch)) return 'embedding';
  if (labels.some((l) => /draft|speculat|mtp|eagle|dflash/i.test(l)) || DRAFTER_PATTERN.test(name) || /dflash|mtp|eagle/i.test(arch)) return 'drafter';
  if (labels.some((l) => /proj|mmproj/i.test(l)) || PROJECTOR_PATTERN.test(name)) return 'projector';
  if (labels.some((l) => /control/i.test(l)) || CONTROL_PATTERN.test(name) || /controlvector/i.test(arch)) return 'control';
  if (labels.some((l) => /decision|router/i.test(l))) return 'decision';
  return 'other';
}

/** Extract the target model name for a drafter helper when the server provides `targetModel` or prefixes the name (`dspark-<target>`, `dflash-<target>`, `draft-<target>`). */
export function drafterTargetOf(row: Pick<ChatKindRow, 'name' | 'targetModel'>): string | null {
  if (typeof row.targetModel === 'string' && row.targetModel.trim()) return row.targetModel.trim();
  const m = /^(?:dspark|dflash|draft|drafter)[-_](.+)$/i.exec(String(row.name || '').trim());
  return m && m[1] ? m[1].trim() : null;
}

/** #1895: the installed models a chat could answer with. The composer pill's label is picked from this list only, so an
 *  embedding, reranking or system model that happens to be loaded is never shown as the chat's model. Same rule as
 *  pickInspectorModel (inspector-model.ts). Null (catalogue unknown) stays null. */
export function chatGenerationModels<T extends ChatKindRow>(models: readonly T[] | null | undefined): T[] | null {
  return models ? models.filter((m) => isChatModelRow(m)) : null;
}

/** Split benchmark sections into chat models and the rest, using the installed
 *  list's labels where a section appears there. */
export function splitChatSections(sections: readonly string[], installed: readonly ChatKindRow[]): { chat: string[]; excluded: string[] } {
  const chat: string[] = [], excluded: string[] = [];
  for (const s of sections) {
    const row = installed.find((m) => m.name === s);
    (row ? isChatModelRow(row) : isChatGenerationModel(s, []) ? true : false) ? chat.push(s) : excluded.push(s);
  }
  return { chat, excluded };
}
