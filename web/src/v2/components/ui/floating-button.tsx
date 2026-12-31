import * as React from 'react';
import { createPortal } from 'react-dom';
import { cn } from '../../lib/utils';

/** A small button that stands over the page beside something else; who uses it places it by `left` and `top`. In the page's own end: what blurs its background (the row with the
 *  message box) would otherwise be what it is measured from. */
export function FloatingButton({ className, ...props }: React.ComponentProps<'button'>) {
  return createPortal(<button type="button" data-slot="floating-button" className={cn('fixed z-overlay', className)} {...props} />, document.body);
}
