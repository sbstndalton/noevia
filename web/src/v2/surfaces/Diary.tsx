import { useEffect, useState } from 'react';
import { plainError } from '../lib/errors';
import { CalendarDays, Lock } from 'lucide-react';
import { cn } from '../lib/utils';
import { Button } from '../components/ui/button';
import { Badge } from '../components/ui/badge';
import { Textarea } from '../components/ui/textarea';
import { Popover, PopoverContent, PopoverTrigger } from '../components/ui/popover';
import { Column, SurfaceLayout } from '../shell/SurfaceLayout';
import { NoeviaMark } from '../components/NoeviaMark';
import { DIARY_MONTHS } from '../data/mock';
import { useShowUnfinished } from '../lib/unfinished';
import { fetchDiaryMonth, fetchDiarySource } from '../../api';
import { splitDays } from '../../diary-data';
import { MarkdownPreview } from '../../components/DiaryModal';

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

/**
 * The normal view: what the Diary can really do in v2 today is read. The months come from the server
 * (GET /api/diary/source) and each month's text from GET /api/diary/today?month=; nothing is invented,
 * and writing stays in the classic Diary until v2 can save an entry.
 */
function DiaryReader() {
  const [months, setMonths] = useState<{ id: string; label: string }[] | null>(null);
  const [open, setOpen] = useState<string | null>(null);
  const [days, setDays] = useState<[string, string][] | null>(null);
  const [error, setError] = useState('');
  useEffect(() => {
    let live = true;
    fetchDiarySource().then((r) => {
      if (!live) return;
      const rows = [...new Map(r.months.map((m) => [m.id, m])).values()].sort((a, b) => b.id.localeCompare(a.id));
      setMonths(rows);
      setOpen((cur) => cur ?? rows[0]?.id ?? null);
    }).catch((e: unknown) => { if (live) setError(plainError(e, 'Could not read your Diary right now.')); });
    return () => { live = false; };
  }, []);
  useEffect(() => {
    if (!open) { setDays(null); return; }
    let live = true;
    setDays(null);
    setError('');
    fetchDiaryMonth(open)
      .then((c) => { if (live) setDays(Object.entries(splitDays(c.todayLog ?? '')).sort((a, b) => b[0].localeCompare(a[0]))); })
      .catch((e: unknown) => { if (live) setError(plainError(e, 'Could not read that month right now.')); });
    return () => { live = false; };
  }, [open]);
  return (
    <SurfaceLayout title="Diary">
      <Column width="diary" className="flex flex-col gap-6 py-12">
        <div className="flex flex-col gap-1">
          <span className="mb-2 flex items-center gap-2 text-xs text-fg-subtle"><NoeviaMark tone="mono" className="size-4" />Private journal</span>
          <h1 className="font-display font-display-greeting text-display">Diary</h1>
          <p className="text-base text-fg-muted">Read what you have written. Writing a new entry is in the classic Diary for now.</p>
        </div>
        <Button asChild className="self-start"><a href="/diary">Open the Diary in classic Noevia</a></Button>
        {error && <p role="alert" className="text-sm text-danger">{error}</p>}
        {!error && months === null && <p className="text-sm text-fg-subtle">Reading your Diary…</p>}
        {months?.length === 0 && <p className="text-sm text-fg-subtle">No Diary entries yet.</p>}
        {months && months.length > 0 && (
          <div role="radiogroup" aria-label="Month" className="flex flex-wrap gap-1.5">
            {months.map((m) => (
              <button key={m.id} type="button" role="radio" aria-checked={open === m.id} onClick={() => setOpen(m.id)}
                className={cn('inline-flex h-7 items-center rounded-full border px-3 text-xs transition-colors duration-instant', open === m.id ? 'border-transparent bg-selected font-medium text-fg' : 'border-border text-fg-muted hover:border-border-strong hover:text-fg')}>
                {m.label}
              </button>
            ))}
          </div>
        )}
        {open && days === null && !error && <p className="text-sm text-fg-subtle">Reading that month…</p>}
        {days?.length === 0 && <p className="text-sm text-fg-subtle">Nothing written in this month.</p>}
        {days?.map(([day, text]) => (
          <article key={day} className="flex flex-col gap-1.5 border-t border-border pt-4">
            <h2 className="text-sm font-medium text-fg-muted">{day}</h2>
            <div className="break-words text-prose text-fg"><MarkdownPreview text={text} /></div>
          </article>
        ))}
      </Column>
    </SurfaceLayout>
  );
}

/** Diary: the preview (sample calendar, no saving). Shown only with "Show unfinished features". */
export function DiarySurface() {
  return useShowUnfinished() ? <DiaryPreview /> : <DiaryReader />;
}

/** Diary preview: its own calm register. No model chip, no tool rows, no agent chrome; explicit Save. */
function DiaryPreview() {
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
