import { useEffect, useRef, useState } from 'react';
import { ChevronRight, Copy, GitBranch, RotateCcw } from 'lucide-react';
import { cn } from '../lib/utils';
import { Composer } from '../components/Composer';
import { useLastModel } from '../components/ModelPicker';
import { Button } from '../components/ui/button';
import { ScrollArea } from '../components/ui/scroll-area';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '../components/ui/collapsible';
import { Column, SurfaceLayout } from '../shell/SurfaceLayout';
import { go } from '../shell/routes';
import { MODELS } from '../data/mock';

interface Message { id: number; role: 'user' | 'assistant'; text: string; model?: string; thinking?: string }

const STARTERS = ['Summarise my HomeLab notes', 'Plan meals for the week', 'Explain Rust lifetimes simply'];

function greeting() {
  const h = new Date().getHours();
  if (h < 5 || h >= 22) return "It's a late-night jam session.";
  if (h < 12) return 'Good morning, Sebastian.';
  if (h < 18) return "What's up next, Sebastian?";
  return 'Good evening, Sebastian.';
}

/** G1: centred Chat / Agent segment. */
function ModeSegment() {
  return (
    <div role="tablist" aria-label="Mode" className="inline-flex rounded-full bg-surface p-1 text-sm">
      <button role="tab" aria-selected className="h-7 rounded-full bg-selected px-3 font-medium">Chat</button>
      <button role="tab" aria-selected={false} onClick={() => go('agents')} className="h-7 rounded-full px-3 text-fg-muted hover:text-fg">Agent</button>
    </div>
  );
}

function AssistantMessage({ m }: { m: Message }) {
  return (
    <div className="group flex flex-col gap-2">
      {m.thinking && (
        <Collapsible>
          <CollapsibleTrigger className="group/think flex items-center gap-1 text-sm text-fg-subtle hover:text-fg-muted">
            <ChevronRight className="size-3.5 transition-transform duration-fast group-data-[state=open]/think:rotate-90" />
            Thought for 3 seconds
          </CollapsibleTrigger>
          <CollapsibleContent className="mt-1 border-l border-border pl-3 text-sm text-fg-muted">{m.thinking}</CollapsibleContent>
        </Collapsible>
      )}
      <p className="text-prose text-fg">{m.text}</p>
      <div className="flex items-center gap-1 opacity-0 transition-opacity duration-fast group-hover:opacity-100 focus-within:opacity-100">
        <Button variant="ghost" size="icon-sm" aria-label="Copy"><Copy /></Button>
        <Button variant="ghost" size="icon-sm" aria-label="Retry"><RotateCcw /></Button>
        <Button variant="ghost" size="icon-sm" aria-label="Branch"><GitBranch /></Button>
        <span className="ml-1 text-xs text-fg-subtle">{m.model}</span>
      </div>
    </div>
  );
}

export function ChatSurface() {
  const { model } = useLastModel();
  const modelName = MODELS.find((m) => m.id === model)?.name ?? model;
  const [messages, setMessages] = useState<Message[]>([]);
  const endRef = useRef<HTMLDivElement>(null);

  useEffect(() => { endRef.current?.scrollIntoView({ block: 'end' }); }, [messages]);

  const send = (text: string) => {
    const id = Date.now();
    setMessages((prev) => [
      ...prev,
      { id, role: 'user', text },
      {
        id: id + 1,
        role: 'assistant',
        model: modelName,
        thinking: 'The user wants a short answer. This preview shell does not call a model yet.',
        text: 'This is the Phase 1 preview shell, so no model is called yet. In Phase 2 this reply streams from your last-used model.',
      },
    ]);
  };

  const empty = messages.length === 0;

  return (
    <SurfaceLayout title={empty ? 'New chat' : 'Preview chat'} center={<ModeSegment />} bare>
      {empty ? (
        <ScrollArea className="flex-1">
        <div className="flex flex-col items-center px-4 pt-greeting pb-8">
          <Column width="composer" className="flex flex-col items-center gap-6 px-0">
            <h1 className="flex items-center gap-3 text-center font-display font-display-greeting text-display text-fg">
              <span aria-hidden className="size-5 rounded-sm bg-brand" />
              {greeting()}
            </h1>
            <Composer placeholder="How can I help you today?" onSend={send} />
            <div className="flex flex-wrap justify-center gap-2">
              {STARTERS.map((s) => (
                <button key={s} type="button" onClick={() => send(s)} className="rounded-full border border-border px-3 py-1 text-sm text-fg-muted hover:bg-hover hover:text-fg">
                  {s}
                </button>
              ))}
            </div>
          </Column>
        </div>
        </ScrollArea>
      ) : (
        <>
          <ScrollArea className="flex-1">
            <Column className="flex flex-col gap-6 py-8">
              {messages.map((m) => m.role === 'user' ? (
                <div key={m.id} className={cn('ml-auto max-w-4/5 animate-message-in rounded-lg bg-elevated px-4 py-2 text-base')}>{m.text}</div>
              ) : (
                <AssistantMessage key={m.id} m={m} />
              ))}
              <div ref={endRef} />
            </Column>
          </ScrollArea>
          <Column width="composer" className="pb-4"><Composer onSend={send} /></Column>
        </>
      )}
    </SurfaceLayout>
  );
}
