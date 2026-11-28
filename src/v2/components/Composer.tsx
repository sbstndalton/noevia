import { useState, type ReactNode } from 'react';
import { ArrowUp, FileText, FolderOpen, Paperclip, Plus, Wrench } from 'lucide-react';
import { cn } from '../lib/utils';
import { Button } from './ui/button';
import { Textarea } from './ui/textarea';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from './ui/dropdown-menu';
import { ModelPicker } from './ModelPicker';

interface Props {
  placeholder?: string;
  onSend?: (text: string) => void;
  /** G5: a strip fused to the composer's top edge (Agents: choose project). */
  topBar?: ReactNode;
  /** Extra chips on the left of the footer (Agents: approval chip). */
  chips?: ReactNode;
  /** Inline content above the text box (Agents: first-message harness chooser). */
  inline?: ReactNode;
  showModel?: boolean;
  className?: string;
}

/** C2 composer: 14px box, chip row underneath, quiet model text, G4 round send. No stub voice button (NEON §2 cut list). */
export function Composer({ placeholder = 'Reply to Noevia…', onSend, topBar, chips, inline, showModel = true, className }: Props) {
  const [text, setText] = useState('');
  const send = () => {
    const t = text.trim();
    if (!t) return;
    onSend?.(t);
    setText('');
  };
  return (
    <div className={cn('flex w-full flex-col', className)}>
      {topBar && (
        <div className="mx-3 flex items-center gap-2 rounded-t-lg border border-b-0 border-border bg-surface px-3 py-1.5 text-xs text-fg-muted">
          {topBar}
        </div>
      )}
      <div className="flex flex-col gap-2.5 rounded-xl bg-elevated px-4 py-3 shadow-raised transition-shadow duration-fast focus-within:ring-1 focus-within:ring-border-strong">
        {inline}
        <Textarea
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault();
              send();
            }
          }}
          placeholder={placeholder}
          aria-label="Message"
          rows={1}
          className="max-h-96 px-0.5"
        />
        <div className="flex items-center gap-1.5">
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button variant="ghost" size="icon-sm" aria-label="Add"><Plus strokeWidth={1.75} /></Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="start">
              <DropdownMenuItem><Paperclip /> Add files</DropdownMenuItem>
              <DropdownMenuItem><FolderOpen /> Project context</DropdownMenuItem>
              <DropdownMenuItem><FileText /> From the vault</DropdownMenuItem>
              <DropdownMenuItem><Wrench /> Tools</DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
          {chips}
          <div className="flex-1" />
          {showModel && <ModelPicker />}
          <Button variant="brand" size="round" aria-label="Send" onClick={send} disabled={!text.trim()}>
            <ArrowUp strokeWidth={2} />
          </Button>
        </div>
      </div>
    </div>
  );
}
