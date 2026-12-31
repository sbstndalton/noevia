import { cn } from '../lib/utils';
import { glyphOf } from '../../shared/assistant-form';
import { tintClasses } from '../lib/assistants-model';

/** An assistant's mark: its symbol (or the first letter of its name) in its colour. */
export function AssistantMark({ assistant, large }: { assistant: { glyph: string; name: string; tint: string }; large?: boolean }) {
  return <span aria-hidden className={cn('flex shrink-0 items-center justify-center rounded-full font-medium', large ? 'size-12 text-xl' : 'size-line-8 text-base', tintClasses(assistant.tint))}>{glyphOf(assistant)}</span>;
}
