import type { SVGProps } from 'react';
import { cn } from '../lib/utils';

/**
 * The Noevia mark: a single-stroke geometric N whose path ("via") climbs into a four-point spark
 * ("new"). Drawn on a 24×24 grid with a 2.5-unit stroke so inner counters stay open at 16 px,
 * 24 px in the rail and 36 px on the empty-state greeting. The N follows `currentColor`; the spark
 * takes the semantic accent (or the season's colour, src/v2/lib/season.ts) unless `tone="mono"`, so it reads in both themes.
 * Geometry is mirrored in src/v2/assets/favicon.svg — change both together.
 */
export const NOEVIA_N = 'M4.75 19.25V5.75l12.5 13.5v-5.75';
export const NOEVIA_SPARK = 'M17.25 2c.35 2.45 1.8 3.9 4.25 4.25c-2.45.35-3.9 1.8-4.25 4.25c-.35-2.45-1.8-3.9-4.25-4.25c2.45-.35 3.9-1.8 4.25-4.25Z';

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
      <path d={NOEVIA_N} stroke="currentColor" strokeWidth={2.5} strokeLinecap="round" strokeLinejoin="round" />
      <path d={NOEVIA_SPARK} className={tone === 'duo' ? 'fill-spark' : 'fill-current'} />
    </svg>
  );
}
