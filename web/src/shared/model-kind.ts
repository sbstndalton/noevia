import { isSystemModel } from './model-system';
// Which models can answer a chat-generation prompt (#206). Mirrors
// server/chat-model-kind.cjs, which rejects the same models server-side.
// The two patterns below are DATA copied from the server's own rule, not a judgement about any named model: noevia-rs
// `bins/noevia-server/src/model_kind.rs` `is_chat_generation_model` (the name contains "embed" or "rerank", or a label is one of the
// embedding / reranking words, both folded to lower case in ASCII). `bins/noevia-server/src/auto_roles_routes.rs` `prepared` applies it to every role.
const NON_CHAT_LABEL = /^(embedding|embeddings|rerank|reranking|reranker)$/i;
const NON_CHAT_NAME = /embed|rerank/i;

export function isChatGenerationModel(name: string, labels: readonly string[] = []): boolean {
  const n = String(name || '').trim();
  // The system decision model comes from the explicit system kind the server reports, never its name (#1179).
  if (!n || isSystemModel(n) || NON_CHAT_NAME.test(n)) return false;
  return !labels.some((l) => NON_CHAT_LABEL.test(l));
}

/** #228: whether the picker lists a row. The server's `chatCapable` / `servable` say a model cannot answer a chat or cannot be served; only an exact `false`
 *  hides it. A flag that is absent (an older server) is ignored, so nothing is hidden because of it.
 *  `servable` is the server's CHAT-servable answer (false for system/decision/sidecar models and ones served elsewhere): use this only for chat lists.
 *  A non-chat job list (embedding, rerank, decision) uses `!failed && !missingFile` instead. */
export const isListableChatRow = (row: { chatCapable?: boolean; servable?: boolean }): boolean => row.chatCapable !== false && row.servable !== false;

/** #1895: the installed models a chat could answer with. The composer pill's label is picked from this list only, so an
 *  embedding, reranking or system model that happens to be loaded is never shown as the chat's model. Same rule as
 *  pickInspectorModel (inspector-model.ts). Null (catalogue unknown) stays null. */
export function chatGenerationModels<T extends { name: string; labels?: readonly string[] }>(models: readonly T[] | null | undefined): T[] | null {
  return models ? models.filter((m) => isChatGenerationModel(m.name, m.labels ?? [])) : null;
}

/** Split benchmark sections into chat models and the rest, using the installed
 *  list's labels where a section appears there. */
export function splitChatSections(sections: readonly string[], installed: readonly { name: string; labels: string[]; system?: boolean }[]): { chat: string[]; excluded: string[] } {
  const chat: string[] = [], excluded: string[] = [];
  for (const s of sections) {
    const row = installed.find((m) => m.name === s);
    (row?.system !== true && isChatGenerationModel(s, row?.labels ?? []) ? chat : excluded).push(s);
  }
  return { chat, excluded };
}
