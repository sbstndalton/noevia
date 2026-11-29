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
const ENTRY_DAYS = new Set([3, 7, 11, 14, 19, 22, 25, 27]);
const MONTH_COUNTS: Record<string, number> = { 'November 2026': 14, 'October 2026': 21, 'September 2026': 18 };

function MiniCalendar({ selectedDay, onSelectDay }: { selectedDay: number; onSelectDay: (d: number) => void }) {
  const today = new Date();
  const first = new Date(today.getFullYear(), today.getMonth(), 1).getDay();
  const days = new Date(today.getFullYear(), today.getMonth() + 1, 0).getDate();
  const month = today.toLocaleDateString(undefined, { month: 'long', year: 'numeric' });
  return (
    <div className="flex flex-col gap-2">
    <p className="text-sm font-medium text-fg">{month}</p>
    <div className="grid grid-cols-7 gap-1 text-center text-xs tabular-nums">
      {['S', 'M', 'T', 'W', 'T', 'F', 'S'].map((d, i) => <span key={i} className="pb-1 text-fg-subtle">{d}</span>)}
      {Array.from({ length: first }, (_, i) => <span key={`b${i}`} />)}
      {Array.from({ length: days }, (_, i) => {
        const day = i + 1;
        const isSelected = day === selectedDay;
        const hasEntry = ENTRY_DAYS.has(day);
        return (
          <button
            key={day}
            type="button"
            aria-label={`${new Date(today.getFullYear(), today.getMonth(), day).toLocaleDateString(undefined, { weekday: 'long', day: 'numeric', month: 'long' })}${hasEntry ? ', has an entry' : ''}`}
            aria-pressed={isSelected}
            onClick={() => onSelectDay(day)}
            className={cn('relative flex flex-col items-center rounded-sm py-1 transition-colors duration-instant hover:bg-hover', isSelected && 'bg-selected font-medium text-fg')}
          >
            <span>{day}</span>
            <span aria-hidden className={cn('mt-0.5 size-1 rounded-full', hasEntry ? 'bg-brand' : 'bg-transparent')} />
          </button>
        );
      })}
    </div>
    </div>
  );
}

/** Diary: its own calm register. No model chip, no tool rows, no agent chrome; explicit Save. */
export function DiarySurface() {
  const today = new Date();
  const [selectedDay, setSelectedDay] = useState(today.getDate());
  const [text, setText] = useState('');
  const [focused, setFocused] = useState(false);
  const activeDate = new Date(today.getFullYear(), today.getMonth(), selectedDay);
  const date = activeDate.toLocaleDateString('en-GB', { weekday: 'long', day: 'numeric', month: 'long' });
  const filePath = `diary/${activeDate.getFullYear()}/${String(activeDate.getMonth() + 1).padStart(2, '0')}/${String(activeDate.getDate()).padStart(2, '0')}.md`;
  const words = text.trim() ? text.trim().split(/\s+/).length : 0;

  return (
    <SurfaceLayout
      title="Diary"
      preview="Sample entries and calendar; nothing here is read from or saved to your real Diary yet. Use the classic Diary for your own entries."
      actions={
        <Popover>
          <PopoverTrigger asChild>
            <Button variant="ghost" size="icon-sm" aria-label="Calendar"><CalendarDays strokeWidth={1.75} /></Button>
          </PopoverTrigger>
          <PopoverContent align="end" className="w-64 p-3"><MiniCalendar selectedDay={selectedDay} onSelectDay={setSelectedDay} /></PopoverContent>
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
            <span className="font-mono text-xs text-fg-muted">{filePath}</span>
          </div>
          <div className="flex flex-col gap-1">
            <span className="pb-0.5 text-xs text-fg-subtle">Browse</span>
            {DIARY_MONTHS.map((m) => (
              <a key={m} href="#/diary" className="flex items-center justify-between rounded-md px-2 py-1.5 text-sm text-fg transition-colors duration-instant hover:bg-hover">
                <span>{m}</span>
                <span className="text-xs text-fg-subtle tabular-nums">{MONTH_COUNTS[m] ?? 12} entries</span>
              </a>
            ))}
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
        <div className={cn('-mx-3 rounded-lg p-3 transition-colors duration-base', focused ? 'bg-elevated shadow-raised' : 'bg-transparent')}>
          <Textarea
            value={text}
            onChange={(e) => setText(e.target.value)}
            onFocus={() => setFocused(true)}
            onBlur={() => setFocused(false)}
            placeholder="Start writing…"
            aria-label="Diary entry"
            className="min-h-40 px-0 font-display font-display-body text-prose"
          />
        </div>
        {!text && (
          <div className="flex flex-wrap gap-2">
            {PROMPTS.map((p) => (
              <button key={p} type="button" onClick={() => setText(`${p}\n\n`)} className="rounded-full border border-border px-3 py-1 text-sm text-fg-muted transition-colors duration-instant hover:bg-hover hover:text-fg">{p}</button>
            ))}
          </div>
        )}
        <div className="flex flex-wrap items-center gap-3">
          {/* Saving is not wired: a button that said "Saved" here would lose a real entry. */}
          <Button disabled title="Saving needs the Diary backend wiring; write in the classic Diary for now">Save entry</Button>
          <span className="text-sm text-fg-muted">Not saved: this preview does not write to your Diary.{words > 0 ? ` (${words} ${words === 1 ? 'word' : 'words'} typed)` : ''}</span>
          <div className="flex-1" />
          <Button variant="ghost" disabled>Reflect on this</Button>
        </div>
      </Column>
    </SurfaceLayout>
  );
}
