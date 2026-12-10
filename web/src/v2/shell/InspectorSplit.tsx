import type { ReactNode } from "react";
import { ScrollArea } from "../components/ui/scroll-area";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "../components/ui/resizable";

export function InspectorSplit({ canvas, inspectorTitle, inspector }: { canvas: ReactNode; inspectorTitle?: string; inspector: ReactNode }) {
  return (
    <ResizablePanelGroup orientation="horizontal" id="noevia-inspector">
      <ResizablePanel id="canvas" minSize="40%">
        <div className="flex size-full min-h-0 flex-col">{canvas}</div>
      </ResizablePanel>
      <ResizableHandle />
      <ResizablePanel id="inspector" defaultSize="360px" minSize="320px" maxSize="520px">
        <aside aria-label={inspectorTitle} className="flex size-full print:hidden min-h-0 flex-col bg-surface">
          <div className="flex h-10 shrink-0 items-center px-4 text-sm font-medium">{inspectorTitle}</div>
          <ScrollArea className="flex-1"><div className="px-4 pb-6">{inspector}</div></ScrollArea>
        </aside>
      </ResizablePanel>
    </ResizablePanelGroup>
  );
}
