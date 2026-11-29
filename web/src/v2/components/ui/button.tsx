import * as React from 'react';
import { Slot } from 'radix-ui';
import { cva, type VariantProps } from 'class-variance-authority';
import { cn } from '../../lib/utils';

const buttonVariants = cva(
  'inline-flex shrink-0 items-center justify-center gap-2 whitespace-nowrap rounded-md text-sm font-medium transition-colors duration-instant outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:pointer-events-none disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:size-4 [&_svg]:shrink-0',
  {
    variants: {
      variant: {
        default: 'bg-primary text-primary-foreground hover:opacity-90',
        brand: 'bg-brand text-brand-fg hover:opacity-90',
        destructive: 'bg-destructive text-brand-fg hover:opacity-90',
        outline: 'border border-border-strong bg-transparent hover:bg-hover',
        secondary: 'bg-surface text-fg hover:bg-hover',
        ghost: 'text-fg-muted hover:bg-hover hover:text-fg',
        link: 'text-brand underline-offset-4 hover:underline',
      },
      size: {
        default: 'h-control px-4',
        sm: 'h-8 px-3',
        lg: 'h-11 px-6',
        icon: 'size-control',
        'icon-sm': 'size-8',
        round: 'size-8 rounded-full',
      },
    },
    defaultVariants: { variant: 'default', size: 'default' },
  },
);

function Button({
  className,
  variant,
  size,
  asChild = false,
  ...props
}: React.ComponentProps<'button'> & VariantProps<typeof buttonVariants> & { asChild?: boolean }) {
  const Comp = asChild ? Slot.Root : 'button';
  // Icon-only buttons have no visible text: give them a hover tooltip from their accessible name.
  const iconOnly = size === 'icon' || size === 'icon-sm' || size === 'round';
  const title = props.title ?? (iconOnly && typeof props['aria-label'] === 'string' ? props['aria-label'] : undefined);
  return <Comp data-slot="button" className={cn(buttonVariants({ variant, size, className }))} {...props} title={title} />;
}

export { Button, buttonVariants };
