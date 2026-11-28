import { useState } from 'react';
import { CalendarDays, Lock } from 'lucide-react';
import { cn } from '../lib/utils';
import { Button } from '../components/ui/button';
import { Badge } from '../components/ui/badge';
import { Textarea } from '../components/ui/textarea';
import { Popover, PopoverContent, PopoverTrigger } from '../components/ui/popover';
import { Column, SurfaceLayout } from '../shell/SurfaceLayout';
import { NoeviaMark } from '../components/NoeviaMark';
import { DIARY_MONTHS } from '../data/mock';

const PROMPTS = ['How was today?', 'Something I\'m grateful for', 'What\'s on my mind'];

function MiniCalendar() {
  const today = new Date();
  const first = new Date(today.getFullYear(), today.getMonth(), 1).getDay();
  const days = new Date(today.getFullYear(), today.getMonth() + 1, 0).getDate();
  return (
    <div className="grid grid-cols-7 gap-1 text-center text-xs">
      {['S', 'M', 'T', 'W', 'T', 'F', 'S'].map((d, i) => <span key={i} className="text-fg-subtle">{d}</span>)}
      {Array.from({ length: first }, (_, i) => <span key={`b${i}`} />)}
      {Array.from({ length: days }, (_, i) => (
        <button key={i} type="button" className={cn('rounded-sm py-1 hover:bg-hover', i + 1 === today.getDate() && 'bg-selected font-medium')}>{i + 1}</button>
      ))}
    </div>
  );
}

/** Diary: its own calm register. No model chip, no tool rows, no agent chrome; explicit Save. */
export function DiarySurface() {
  const [text, setText] = useState('');
  const [saved, setSaved] = useState<string | null>(null);
  const [focused, setFocused] = useState(false);
  const date = new Date().toLocaleDateString('en-GB', { weekday: 'long', day: 'numeric', month: 'long' });

  return (
    <SurfaceLayout
      title="Diary"
      actions={
        <Popover>
          <PopoverTrigger asChild>
            <Button variant="ghost" size="icon-sm" aria-label="Calendar"><CalendarDays strokeWidth={1.75} /></Button>
          </PopoverTrigger>
          <PopoverContent align="end" className="w-64 p-3"><MiniCalendar /></PopoverContent>
        </Popover>
      }
      inspectorTitle="Memory and storage"
      inspector={
        <div className="flex flex-col gap-4 text-sm">
          <div className="flex items-center justify-between gap-2">
            <span>Agent read permission</span>
            <Badge variant="outline"><Lock /> Off</Badge>
          </div>
          <p className="text-fg-muted">Agents can never write here. Reading needs your explicit opt-in, per session.</p>
          <div className="flex flex-col gap-1">
            <span className="text-xs text-fg-subtle">Stored as</span>
            <span className="font-mono text-xs text-fg-muted">diary/2026/11/28.md</span>
          </div>
          <div className="flex flex-col gap-1">
            <span className="text-xs text-fg-subtle">Browse</span>
            {DIARY_MONTHS.map((m) => <a key={m} href="#/diary" className="text-sm">{m}</a>)}
          </div>
        </div>
      }
    >
      <Column width="diary" className="flex flex-col gap-6 py-12">
        <div className="flex flex-col gap-1">
          <span className="mb-2 flex items-center gap-2 text-xs text-fg-subtle"><NoeviaMark tone="mono" className="size-4" />Private journal</span>
          <h1 className="font-display font-display-greeting text-display">{date}</h1>
          <p className="text-base text-fg-muted">Take a breath. What stood out today?</p>
        </div>
        <div className={cn('rounded-lg p-3 transition-colors duration-base', focused ? 'bg-elevated shadow-raised' : 'bg-transparent')}>
          <Textarea
            value={text}
            onChange={(e) => { setText(e.target.value); setSaved(null); }}
            onFocus={() => setFocused(true)}
            onBlur={() => setFocused(false)}
            placeholder="Start writing…"
            aria-label="Diary entry"
            className="min-h-40 font-display font-display-body text-prose"
          />
        </div>
        {!text && (
          <div className="flex flex-wrap gap-2">
            {PROMPTS.map((p) => (
              <button key={p} type="button" onClick={() => setText(`${p}\n\n`)} className="rounded-full border border-border px-3 py-1 text-sm text-fg-muted hover:bg-hover hover:text-fg">{p}</button>
            ))}
          </div>
        )}
        <div className="flex items-center gap-3">
          <Button onClick={() => setSaved(new Date().toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }))} disabled={!text.trim()}>Save entry</Button>
          {saved && <span className="text-sm text-fg-subtle">Saved at {saved}</span>}
          <div className="flex-1" />
          <Button variant="ghost" disabled={!saved}>Reflect on this</Button>
        </div>
      </Column>
    </SurfaceLayout>
  );
}
