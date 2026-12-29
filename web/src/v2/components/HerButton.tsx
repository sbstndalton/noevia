import type { AnchorHTMLAttributes, ButtonHTMLAttributes, ReactNode, Ref } from 'react';
import { cn } from '../lib/utils';
import '../look.css';
import './her-button.css';

/**
 * Every button on Novie's pages in the new look is one of these five (drawing of 29 Dec 2026, concept/full.html). Nobody styles one of their own: it takes no class and no style.
 *  - `round`  a bare sign: the header's two ends, a file, the microphone.
 *  - `go`     filled: the ONE thing that moves on. With words, or round with a sign alone. Never two in one card, and never beside Allow and Deny.
 *  - `pill`   every other choice. Two equal answers are both this.
 *  - `text`   folds something out, or leads on.
 *  - `end`    red and round: ends something or throws it away.
 * Allow and Deny are not among them: they keep their own guarded parts. A row of a list and a place in the bar are no buttons in this sense; they carry `data-row`.
 */
export type HerButtonKind = 'round' | 'go' | 'pill' | 'text' | 'end';

type Shared = {
  /** A sign before the words, or alone. */
  icon?: ReactNode;
  /** As wide as its place. */
  wide?: boolean;
  /** Takes no class and no style. */
  className?: never; style?: never;
};
/** With words, or with a sign alone and then a name for who can't see it. */
type Said = { children: ReactNode; label?: string } | { children?: undefined; icon: ReactNode; label: string };
type Kinds = (Said & { kind: 'go' | 'pill' | 'text' }) | { kind: 'round' | 'end'; children?: undefined; icon: ReactNode; label: string };
type AsButton = { href?: undefined; ref?: Ref<HTMLButtonElement> } & Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'className' | 'style' | 'children' | 'aria-label'>;
type AsLink = { href: string; ref?: Ref<HTMLAnchorElement> } & Omit<AnchorHTMLAttributes<HTMLAnchorElement>, 'className' | 'style' | 'children' | 'aria-label' | 'href'>;
export type HerButtonProps = Shared & Kinds & (AsButton | AsLink);

export function HerButton({ kind, icon, label, wide, children, className: _class, style: _style, ...rest }: HerButtonProps) {
  const alone = children === undefined;
  const looks = {
    className: cn('hb nv-press', alone && 'hb-alone'), 'data-kind': kind, 'data-wide': wide ? '' : undefined,
    'aria-label': label, title: rest.title ?? (alone ? label : undefined),
  };
  const inside = <>{icon != null && <span aria-hidden="true" className="hb-sign">{icon}</span>}{!alone && <span>{children}</span>}</>;
  if (rest.href !== undefined) return <a {...(rest as AsLink)} {...looks}>{inside}</a>;
  // `submit` only where it is asked for: a button in a form would send it.
  return <button type="button" {...(rest as AsButton)} {...looks}>{inside}</button>;
}
