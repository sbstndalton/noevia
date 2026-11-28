import * as React from 'react';
import { cn } from '../../lib/utils';

function Input({ className, ...props }: React.ComponentProps<'input'>) {
  return (
    <input
      data-slot="input"
      className={cn('h-control w-full rounded-md border border-border bg-transparent px-3 text-sm text-fg outline-none placeholder:text-fg-subtle focus-visible:border-brand', className)}
      {...props}
    />
  );
}

export { Input };
