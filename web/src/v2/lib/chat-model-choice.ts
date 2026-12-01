import type { ChatMeta } from '../../shared/types';

// #223 The model chosen for one chat. Pure, no React. A chat holds at most one choice: a named model (`manual`) or true Auto. No choice at all means the chat
// follows its project or the account's routing default, which is what every chat did before. The two saved fields mirror a project's `routing` and `model`.

export type ChatModelChoice = { routing: 'auto' } | { routing: 'manual'; model: string };

/** The Auto choice, and a named model. */
export const AUTO_CHOICE: ChatModelChoice = { routing: 'auto' };
export const modelChoice = (model: string): ChatModelChoice => ({ routing: 'manual', model });

/** What a chat's saved meta holds. A manual choice with no model, or any other value, is no choice (read defensively: the server decides what it stores). */
export function choiceOf(meta: Pick<ChatMeta, 'routing' | 'model'> | null | undefined): ChatModelChoice | null {
  if (!meta) return null;
  if (meta.routing === 'auto') return AUTO_CHOICE;
  if (meta.routing === 'manual' && typeof meta.model === 'string' && meta.model.trim()) return modelChoice(meta.model);
  return null;
}

/** The two fields a message sends in its request body: nothing without a choice, `{ routing: 'auto' }` for Auto, `{ routing: 'manual', model }` for a model. */
export function requestFields(choice: ChatModelChoice | null): { routing?: 'auto' | 'manual'; model?: string } {
  if (!choice) return {};
  return choice.routing === 'auto' ? { routing: 'auto' } : { routing: 'manual', model: choice.model };
}

/** The two fields saved on the chat. Auto keeps no model: `model: null` is sent only when the chat held one, so the server drops it (a key left out keeps the stored value). */
export function metaFields(choice: ChatModelChoice, before: Pick<ChatMeta, 'model'> | null | undefined): Pick<ChatMeta, 'routing' | 'model'> {
  if (choice.routing === 'manual') return { routing: 'manual', model: choice.model };
  return before?.model ? { routing: 'auto', model: null } : { routing: 'auto' };
}

/** Taking the chat's choice away: both saved fields sent as null (the server's "key present with null clears"), so the chat follows its project again. */
export const clearedFields = (): Pick<ChatMeta, 'routing' | 'model'> => ({ routing: null, model: null });

export const sameChoice = (a: ChatModelChoice | null, b: ChatModelChoice | null): boolean =>
  !a || !b ? a === b : a.routing === b.routing && (a.routing === 'auto' || (b.routing === 'manual' && a.model === b.model));

/** The chip's words: the chosen model through `display` (the picker's own name helper), else Auto. A chat with no choice reads as Auto, as it answers. */
export const chipName = (choice: ChatModelChoice | null, autoWord: string, display: (model: string) => string): string =>
  choice?.routing === 'manual' ? display(choice.model) : autoWord;
