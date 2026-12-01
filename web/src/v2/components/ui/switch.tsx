import * as React from 'react';
import { Switch as SwitchPrimitive } from 'radix-ui';
import { cn } from '../../lib/utils';

function Switch({ className, ...props }: React.ComponentProps<typeof SwitchPrimitive.Root>) {
  return (
    <SwitchPrimitive.Root
      data-slot="switch"
      className={cn('phone:tap inline-flex h-6 w-11 shrink-0 items-center rounded-full bg-selected p-0.5 transition-colors duration-fast data-[state=checked]:bg-brand', className)}
      {...props}
    >
      <SwitchPrimitive.Thumb className="block size-5 rounded-full bg-fg transition-transform duration-fast ease-snap data-[state=checked]:translate-x-5 data-[state=checked]:bg-brand-fg" />
    </SwitchPrimitive.Root>
  );
}

export { Switch };
