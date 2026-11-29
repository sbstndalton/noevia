import * as React from 'react';
import { Group, Panel, Separator } from 'react-resizable-panels';
import { cn } from '../../lib/utils';

// The desktop inspector lives in the same flex row as the canvas (§3.1): no overlay, no z-index.
function ResizablePanelGroup({ className, ...props }: React.ComponentProps<typeof Group>) {
  return <Group data-slot="resizable-panel-group" className={cn('flex size-full min-h-0', className)} {...props} />;
}
function ResizablePanel(props: React.ComponentProps<typeof Panel>) {
  return <Panel data-slot="resizable-panel" {...props} />;
}
function ResizableHandle({ className, ...props }: React.ComponentProps<typeof Separator>) {
  return (
    <Separator
      data-slot="resizable-handle"
      className={cn('w-px shrink-0 print:hidden bg-border transition-colors duration-fast outline-none hover:bg-border-strong focus-visible:bg-brand focus-visible:ring-2 focus-visible:ring-ring', className)}
      {...props}
    />
  );
}

export { ResizablePanelGroup, ResizablePanel, ResizableHandle };
