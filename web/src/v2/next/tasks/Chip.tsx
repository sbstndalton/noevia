import type { ButtonHTMLAttributes } from 'react';

/** A button of the look (`.nx-chip`, next/look.css): `main` moves on, `quiet` stands back. What stands under a question to be allowed is none of these: that keeps its own guarded parts. */
export function Chip({ kind, ...rest }: { kind?: 'main' | 'quiet' } & Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'className' | 'style'>) {
  return <button type="button" {...rest} className={kind ? `nx-chip nx-chip-${kind}` : 'nx-chip'} />;
}
