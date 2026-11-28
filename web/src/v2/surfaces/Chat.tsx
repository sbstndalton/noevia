import { useEffect, useRef, useState } from 'react';
import { ArrowUpRight, Check, ChevronRight, Copy, Download, GitBranch, Pin, PinOff, RotateCcw, Server, UtensilsCrossed, Wifi, type LucideIcon } from 'lucide-react';
import { downloadText } from '../lib/download';
import { cn } from '../lib/utils';
import { Composer } from '../components/Composer';
import { NoeviaMark } from '../components/NoeviaMark';
import { useLastModel } from '../components/ModelPicker';
import { Button } from '../components/ui/button';
import { ScrollArea } from '../components/ui/scroll-area';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '../components/ui/collapsible';
import { Column, SurfaceLayout } from '../shell/SurfaceLayout';
import { go } from '../shell/routes';
import { useShell } from '../shell/shell-context';
import { MODELS, SUGGESTIONS } from '../data/mock';

interface Message { id: number; role: 'user' | 'assistant'; text: string; model?: string; thinking?: string }

const SUGGESTION_ICON: Record<(typeof SUGGESTIONS)[number]['icon'], LucideIcon> = { lab: Server, plan: UtensilsCrossed, fix: Wifi };

function greeting() {
  const h = new Date().getHours();
  if (h < 5 || h >= 22) return "It's a late\u2011night jam session.";
  if (h < 12) return 'Good morning, Sebastian.';
  if (h < 18) return "What's up next, Sebastian?";
  return 'Good evening, Sebastian.';
}

/** G1 Chat / Agent segment: under the empty composer by default, or in the top bar (Settings → Layout). */
function ModeSegment() {
  return (
    <div role="tablist" aria-label="Mode" className="inline-flex rounded-full bg-surface p-1 text-sm shadow-raised">
      <button type="button" role="tab" aria-selected className="h-7 rounded-full bg-selected px-4 font-medium">Chat</button>
      <button type="button" role="tab" aria-selected={false} onClick={() => go('agents', 'feed')} className="h-7 rounded-full px-4 text-fg-muted hover:text-fg">Agent</button>
    </div>
  );
}

function AssistantMessage({ m }: { m: Message }) {
  const [copied, setCopied] = useState(false);
  const copy = () => {
    navigator.clipboard?.writeText(m.text).catch(() => {});
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1500);
  };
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
        <Button variant="ghost" size="icon-sm" aria-label={copied ? 'Copied' : 'Copy'} onClick={copy}>
          {copied ? <Check className="text-success" /> : <Copy />}
        </Button>
        <Button variant="ghost" size="icon-sm" aria-label="Retry"><RotateCcw /></Button>
        <Button variant="ghost" size="icon-sm" aria-label="Branch"><GitBranch /></Button>
        <span className="ml-1 text-xs text-fg-subtle">{m.model}</span>
      </div>
    </div>
  );
}

export function ChatSurface() {
  const { model } = useLastModel();
  const { layout, isMobile } = useShell();
  // The top bar has no centre slot on phones, so the segment stays under the composer there.
  const segmentInTopbar = layout.modeSwitch === 'topbar' && !isMobile;
  const modelName = MODELS.find((m) => m.id === model)?.name ?? model;
  const [messages, setMessages] = useState<Message[]>([]);
  const endRef = useRef<HTMLDivElement>(null);

  useEffect(() => { endRef.current?.scrollIntoView({ block: 'end' }); }, [messages]);

  // Mock streaming so Stop (legacy parity) has something to stop: words reveal on a timer.
  const timer = useRef<number | null>(null);
  const [streaming, setStreaming] = useState(false);
  const stop = () => {
    if (timer.current !== null) window.clearInterval(timer.current);
    timer.current = null;
    setStreaming(false);
  };
  useEffect(() => stop, []);
  const send = (text: string) => {
    stop();
    const id = Date.now();
    const full = 'This is the Phase 1 preview shell, so no model is called yet. In Phase 2 this reply streams from your last-used model.'.split(' ');
    setMessages((prev) => [
      ...prev,
      { id, role: 'user', text },
      { id: id + 1, role: 'assistant', model: modelName, thinking: 'The user wants a short answer. This preview shell does not call a model yet.', text: '' },
    ]);
    let n = 0;
    setStreaming(true);
    timer.current = window.setInterval(() => {
      n += 1;
      setMessages((prev) => prev.map((m) => (m.id === id + 1 ? { ...m, text: full.slice(0, n).join(' ') } : m)));
      if (n >= full.length) stop();
    }, 60);
  };

  const empty = messages.length === 0;
  const [pinned, setPinned] = useState(false);
  const [copiedChat, setCopiedChat] = useState(false);
  const transcript = () => messages.map((m) => `**${m.role === 'user' ? 'You' : `Noevia (${m.model})`}**\n\n${m.text}`).join('\n\n');
  const chatActions = empty ? null : (
    <>
      <Button variant="ghost" size="icon-sm" aria-label={pinned ? 'Unpin chat' : 'Pin chat'} aria-pressed={pinned} onClick={() => setPinned(!pinned)}>
        {pinned ? <PinOff strokeWidth={1.75} /> : <Pin strokeWidth={1.75} />}
      </Button>
      <Button
        variant="ghost"
        size="icon-sm"
        aria-label={copiedChat ? 'Copied chat' : 'Copy chat'}
        onClick={() => { navigator.clipboard?.writeText(transcript()).catch(() => {}); setCopiedChat(true); window.setTimeout(() => setCopiedChat(false), 1500); }}
      >
        {copiedChat ? <Check className="text-success" /> : <Copy strokeWidth={1.75} />}
      </Button>
      <Button variant="ghost" size="icon-sm" aria-label="Export chat as Markdown" onClick={() => downloadText('preview-chat.md', `# Preview chat\n\n${transcript()}\n`)}>
        <Download strokeWidth={1.75} />
      </Button>
    </>
  );

  return (
    <SurfaceLayout title={empty ? 'New chat' : 'Preview chat'} actions={chatActions} center={segmentInTopbar ? <ModeSegment /> : undefined} bare>
      {empty ? (
        <ScrollArea className="flex-1">
          <div className="relative flex flex-col items-center px-4 pt-greeting pb-8">
            <div aria-hidden className="pointer-events-none absolute inset-0 bg-ambient" />
            <Column width="composer" className="relative flex flex-col items-center gap-5 px-0">
              <NoeviaMark className="size-9 text-fg" />
              <h1 className="-mt-2 text-center text-balance font-display font-display-greeting text-display text-fg">{greeting()}</h1>
              <Composer placeholder="How can I help you today?" onSend={send} />
              {layout.modeSwitch !== 'hidden' && !segmentInTopbar && <ModeSegment />}
              {layout.suggestions === 'show' && <ul aria-label="Suggestions" className="flex w-full flex-col gap-0.5 px-1 pt-2">
                {SUGGESTIONS.map((g) => {
                  const Icon = SUGGESTION_ICON[g.icon];
                  return (
                    <li key={g.id}>
                      <button
                        type="button"
                        onClick={() => send(g.text)}
                        className="group flex min-h-10 w-full items-center gap-3 rounded-md px-3 py-2 text-left text-base text-fg-muted transition-colors duration-instant hover:bg-hover hover:text-fg"
                      >
                        <Icon className="size-4 shrink-0 text-fg-subtle transition-colors duration-instant group-hover:text-fg-muted" strokeWidth={1.75} />
                        <span className="min-w-0 flex-1">{g.text}</span>
                        <ArrowUpRight className="size-3.5 shrink-0 text-fg-subtle opacity-0 transition-opacity duration-fast group-hover:opacity-100" strokeWidth={1.75} />
                      </button>
                    </li>
                  );
                })}
              </ul>}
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
          <Column width="composer" className="pb-4"><Composer onSend={send} streaming={streaming} onStop={stop} /></Column>
        </>
      )}
    </SurfaceLayout>
  );
}
