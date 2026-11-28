import * as React from 'react';
import { cn } from '../../lib/utils';

function Textarea({ className, ...props }: React.ComponentProps<'textarea'>) {
  return (
    <textarea
      data-slot="textarea"
      className={cn('field-sizing-content min-h-12 w-full resize-none bg-transparent text-base text-fg outline-none placeholder:text-fg-subtle', className)}
      {...props}
    />
  );
}

export { Textarea };
