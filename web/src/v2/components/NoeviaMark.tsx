import type { SVGProps } from 'react';
import { cn } from '../lib/utils';

/**
 * The Noevia mark (Sculpted Waystone): two balanced sanctuary vaults parted by a flowing
 * diagonal path (via) cradling a warm inner hearthstone (noesis). Drawn on a 24×24 grid
 * with a uniform 2.45-unit negative-space moat so ink and accent never touch at small sizes.
 * Vaults follow `currentColor`; the hearthstone takes `--logo-spark` / `--accent` (or the season
 * colour, src/v2/lib/season.ts) unless `tone="mono"`. Geometry mirrors src/v2/assets/favicon.svg
 * (which uses a slightly opened 2.75-unit moat for 16 px browser tabs) — change both together.
 */
export const NOEVIA_VAULT_TL =
  'M2.50 14.32V7.90A5.40 5.40 0 0 1 7.90 2.50H14.32A2.12 2.12 0 0 1 14.32 6.75H12.00A5.25 5.25 0 0 0 6.75 12.00V14.32A2.12 2.12 0 0 1 2.50 14.32Z';
export const NOEVIA_VAULT_BR =
  'M21.50 9.68V16.10A5.40 5.40 0 0 1 16.10 21.50H9.68A2.12 2.12 0 0 1 9.68 17.25H12.00A5.25 5.25 0 0 0 17.25 12.00V9.68A2.12 2.12 0 0 1 21.50 9.68Z';

export function NoeviaMark({
  tone = 'duo', className, title, ...props
}: SVGProps<SVGSVGElement> & { tone?: 'duo' | 'mono'; title?: string }) {
  return (
    <svg
      viewBox='0 0 24 24'
      fill='none'
      role={title ? 'img' : undefined}
      aria-hidden={title ? undefined : true}
      className={cn('size-6 shrink-0', className)}
      {...props}
    >
      {title && <title>{title}</title>}
      <path d={NOEVIA_VAULT_TL} className="fill-current" />
      <path d={NOEVIA_VAULT_BR} className="fill-current" />
      <circle cx={12} cy={12} r={2.8} className={tone === 'duo' ? 'fill-spark' : 'fill-current'} />
    </svg>
  );
}
