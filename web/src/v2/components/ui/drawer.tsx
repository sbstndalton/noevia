import * as React from 'react';
import { Drawer as DrawerPrimitive } from 'vaul';
import { useFocusReturn } from '../../lib/focus-return';
import { cn } from '../../lib/utils';
import { useGlass } from '../../shell/glass';

// Mobile bottom sheets (model picker, inspector, approval mode), shadcn's Vaul Drawer.
function Drawer(props: React.ComponentProps<typeof DrawerPrimitive.Root>) {
  return <DrawerPrimitive.Root data-slot="drawer" {...props} />;
}
const DrawerTrigger = DrawerPrimitive.Trigger;
const DrawerClose = DrawerPrimitive.Close;

/** Looks at the frames while a sheet is on screen. It sits inside the sheet, because DrawerContent itself is there with the page, sheet closed. */
function WatchGlass() {
  useGlass();
  return null;
}

/**
 * Vaul leaves the focus on the page behind, so Tab would walk through what the sheet covers. Every sheet takes it itself: the sheet, not a field in it, which would
 * bring a phone's keyboard up. A caller with a place of its own for the focus passes onOpenAutoFocus and prevents the default.
 */
function takeFocus(e: Event, own?: (e: Event) => void) {
  own?.(e);
  if (e.defaultPrevented) return;
  e.preventDefault();
  (e.currentTarget as HTMLElement | null)?.focus({ preventScroll: true });
}

/** Closed, the sheet gives the focus back to what opened it, unless he has gone on to something else by then. */
function movedOn(e: Event, own?: (e: Event) => void) {
  own?.(e);
  const at = document.activeElement;
  if (at && at !== document.body && !(e.target instanceof Node && e.target.contains(at))) e.preventDefault();
}

function DrawerContent({ className, children, onOpenAutoFocus, onCloseAutoFocus, ...props }: React.ComponentProps<typeof DrawerPrimitive.Content>) {
  // Some sheets are opened by code, without a trigger the focus could go back to by itself.
  const focus = useFocusReturn((e) => takeFocus(e, onOpenAutoFocus), (e) => movedOn(e, onCloseAutoFocus));
  return (
    <DrawerPrimitive.Portal>
      <DrawerPrimitive.Overlay data-slot="drawer-overlay" className="nv-overlay nv-glass-scrim fixed inset-0 z-overlay" />
      <DrawerPrimitive.Content
        data-slot="drawer-content"
        aria-modal="true"
        {...focus}
        className={cn('nv-drawer nv-glass fixed inset-x-0 bottom-0 z-overlay flex max-h-sheet flex-col rounded-t-xl text-fg pb-safe outline-none', className)}
        {...props}
      >
        <WatchGlass />
        <div aria-hidden className="mx-auto mt-3 mb-1 h-1 w-10 shrink-0 rounded-full bg-border-strong" />
        {children}
      </DrawerPrimitive.Content>
    </DrawerPrimitive.Portal>
  );
}

function DrawerTitle({ className, ...props }: React.ComponentProps<typeof DrawerPrimitive.Title>) {
  return <DrawerPrimitive.Title className={cn('px-4 pt-2 pb-1 text-sm font-medium', className)} {...props} />;
}
function DrawerDescription({ className, ...props }: React.ComponentProps<typeof DrawerPrimitive.Description>) {
  return <DrawerPrimitive.Description className={cn('sr-only', className)} {...props} />;
}

export { Drawer, DrawerTrigger, DrawerClose, DrawerContent, DrawerTitle, DrawerDescription };
