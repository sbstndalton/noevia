import type { SVGProps } from 'react';
import { cn } from '../lib/utils';

/**
 * The Noevia mark: a single-stroke geometric N whose path ("via") climbs into a four-point spark
 * ("new"). Drawn on a 24×24 grid with a 3-unit stroke so it stays crisp at 16 px (2 px stroke),
 * 24 px in the rail and 36 px on the empty-state greeting. The N follows `currentColor`; the spark
 * takes the semantic accent (`text-brand`) unless `tone="mono"`, so it reads in both themes.
 * Geometry is mirrored in src/v2/assets/favicon.svg — change both together.
 */
export const NOEVIA_N = 'M5 19.5V5.5l12 14v-6';
export const NOEVIA_SPARK = 'M17 2q.7 3.3 4 4q-3.3.7-4 4q-.7-3.3-4-4q3.3-.7 4-4Z';

export function NoeviaMark({
  tone = 'duo', className, title, ...props
}: SVGProps<SVGSVGElement> & { tone?: 'duo' | 'mono'; title?: string }) {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      role={title ? 'img' : undefined}
      aria-hidden={title ? undefined : true}
      className={cn('size-6 shrink-0', className)}
      {...props}
    >
      {title && <title>{title}</title>}
      <path d={NOEVIA_N} stroke="currentColor" strokeWidth={3} strokeLinecap="round" strokeLinejoin="round" />
      <path d={NOEVIA_SPARK} className={tone === 'duo' ? 'fill-brand' : 'fill-current'} />
    </svg>
  );
}
