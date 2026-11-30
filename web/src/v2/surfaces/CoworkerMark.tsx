import { cn } from '../lib/utils';
import { glyphOf } from '../../shared/coworker-form';
import { tintClasses } from '../lib/coworkers-model';

/** A coworker's mark: its symbol (or the first letter of its name) in its colour. */
export function CoworkerMark({ coworker, large }: { coworker: { glyph: string; name: string; tint: string }; large?: boolean }) {
  return <span aria-hidden className={cn('flex shrink-0 items-center justify-center rounded-full font-medium', large ? 'size-12 text-xl' : 'size-8 text-base', tintClasses(coworker.tint))}>{glyphOf(coworker)}</span>;
}
