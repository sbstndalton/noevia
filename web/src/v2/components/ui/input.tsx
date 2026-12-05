import * as React from 'react';
import { cn } from '../../lib/utils';

function Input({ className, ...props }: React.ComponentProps<'input'>) {
  return (
    <input
      data-slot="input"
      className={cn('h-control w-full rounded-md bg-field px-3 text-sm text-fg outline-none placeholder:text-fg-subtle focus-visible:ring-2 focus-visible:ring-ring', className)}
      {...props}
    />
  );
}

export { Input };
