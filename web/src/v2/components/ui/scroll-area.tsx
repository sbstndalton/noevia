import * as React from 'react';
import { ScrollArea as ScrollAreaPrimitive } from 'radix-ui';
import { cn } from '../../lib/utils';

function ScrollArea({ className, children, viewportRef, onViewportScroll, onViewportWheel, onViewportKeyDown, onViewportTouchStart, onViewportTouchMove, onViewportTouchEnd, ...props }: React.ComponentProps<typeof ScrollAreaPrimitive.Root> & {
  /** The scrolling element, for scroll-to-end and "Jump to latest". */
  viewportRef?: React.Ref<HTMLDivElement>;
  onViewportScroll?: React.UIEventHandler<HTMLDivElement>;
  onViewportWheel?: React.WheelEventHandler<HTMLDivElement>;
  onViewportKeyDown?: React.KeyboardEventHandler<HTMLDivElement>;
  /** Touch handlers are passive (React registers touchstart/touchmove that way): they read, they never preventDefault. */
  onViewportTouchStart?: React.TouchEventHandler<HTMLDivElement>;
  onViewportTouchMove?: React.TouchEventHandler<HTMLDivElement>;
  /** Fired for both touchend and touchcancel. */
  onViewportTouchEnd?: React.TouchEventHandler<HTMLDivElement>;
}) {
  return (
    <ScrollAreaPrimitive.Root data-slot="scroll-area" className={cn('relative min-h-0', className)} {...props}>
      <ScrollAreaPrimitive.Viewport ref={viewportRef} onScroll={onViewportScroll} onWheel={onViewportWheel} onKeyDown={onViewportKeyDown} onTouchStart={onViewportTouchStart} onTouchMove={onViewportTouchMove} onTouchEnd={onViewportTouchEnd} onTouchCancel={onViewportTouchEnd} data-slot="scroll-area-viewport" className="size-full rounded-inherit outline-none overscroll-contain">
        {children}
      </ScrollAreaPrimitive.Viewport>
      <ScrollBar />
      <ScrollAreaPrimitive.Corner />
    </ScrollAreaPrimitive.Root>
  );
}

function ScrollBar({ className, orientation = 'vertical', ...props }: React.ComponentProps<typeof ScrollAreaPrimitive.ScrollAreaScrollbar>) {
  return (
    <ScrollAreaPrimitive.ScrollAreaScrollbar
      data-slot="scroll-area-scrollbar"
      orientation={orientation}
      className={cn('flex touch-none p-px select-none', orientation === 'vertical' ? 'h-full w-2.5' : 'h-2.5 flex-col', className)}
      {...props}
    >
      <ScrollAreaPrimitive.ScrollAreaThumb className="relative flex-1 rounded-full bg-border" />
    </ScrollAreaPrimitive.ScrollAreaScrollbar>
  );
}

export { ScrollArea, ScrollBar };
