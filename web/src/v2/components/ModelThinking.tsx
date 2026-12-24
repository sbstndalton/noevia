import { useEffect, useId, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent, type ReactNode, type RefObject } from 'react';
import { Check, ChevronDown, ChevronRight } from 'lucide-react';
import { cn } from '../lib/utils';
import './model-thinking.css';

// Which model answers and how much it thinks, IN the message box (owner, Dec 24, 2026: "But in the box."). One word in the box's row; a press opens the slider in
// the box itself, above the text. The words come from the caller, so this file knows no language and no surface: Novie has it first, Chat and Code get the same.

export interface Step { id: string; name: string }
export interface ModelOption { id: string; name: string; more?: string }
export interface ModelThinkingProps {
  /** What the button and the panel are called, for a screen reader. */
  title: string;
  thinkingTitle: string;
  modelsTitle?: string;
  /** Null: not known, so not said. */
  model: string | null;
  /** Several: a small arrow beside the name leads to them, in the same place. */
  models?: readonly ModelOption[];
  modelNow?: string;
  /** One or none: no slider. */
  steps: readonly Step[];
  now: string | null;
  /** A choice is on its way: it is shown, and nothing else can be chosen meanwhile. */
  busy?: boolean;
  /** Under the slider: from when and for what it holds, or that it didn't work. */
  note?: ReactNode;
  onStep: (id: string) => void;
  onModel?: (id: string) => void;
}

/** One wide pill with a dot for each step. The knob follows the finger and rests on a step; nothing is chosen before it is let go. */
export function StepSlider({ title, steps, now, busy = false, onStep, onOver }: { title: string; steps: readonly Step[]; now: string; busy?: boolean; onStep: (id: string) => void; /** The step under the finger. */ onOver?: (id: string | null) => void }) {
  const last = steps.length - 1;
  const at = Math.max(0, steps.findIndex((s) => s.id === now));
  const track = useRef<HTMLDivElement>(null);
  const [drag, setDrag] = useState<number | null>(null);
  const [want, setWant] = useState<number | null>(null);
  const later = useRef<number | undefined>(undefined);
  // What was chosen stays under the knob until the answer is there; then the answer counts, also when it is the old step.
  const wasBusy = useRef(false);
  useEffect(() => { if (wasBusy.current && !busy) setWant(null); wasBusy.current = busy; }, [busy]);
  useEffect(() => () => window.clearTimeout(later.current), []);
  const stands = want ?? at;
  const p = drag ?? stands / last;
  const nearest = (v: number) => Math.round(v * last);
  const choose = (i: number) => { onOver?.(null); if (i === at) { setWant(null); return; } setWant(i); onStep(steps[i]!.id); };
  const where = (e: PointerEvent) => {
    const r = track.current!.getBoundingClientRect(), knob = 24;
    const v = Math.min(1, Math.max(0, (e.clientX - r.left - knob) / Math.max(1, r.width - 2 * knob)));
    return getComputedStyle(track.current!).direction === 'rtl' ? 1 - v : v;
  };
  const key = (e: KeyboardEvent) => {
    const to = { ArrowRight: stands + 1, ArrowUp: stands + 1, ArrowLeft: stands - 1, ArrowDown: stands - 1, Home: 0, End: last }[e.key];
    if (to === undefined || busy) return;
    e.preventDefault();
    const i = Math.min(last, Math.max(0, to));
    setWant(i);
    onOver?.(steps[i]!.id);
    // Several presses are one choice.
    window.clearTimeout(later.current);
    later.current = window.setTimeout(() => choose(i), 450);
  };
  const shown = drag === null ? stands : nearest(drag);
  return (
    <div
      ref={track} role="slider" tabIndex={0} data-own-swipe="" data-step-slider="" data-dragging={drag === null ? undefined : ''} className="step-slider" style={{ '--p': p } as CSSProperties}
      aria-label={title} aria-valuemin={0} aria-valuemax={last} aria-valuenow={shown} aria-valuetext={steps[shown]!.name} aria-disabled={busy || undefined}
      onKeyDown={key}
      onPointerDown={(e) => { if (busy || e.button !== 0) return; e.currentTarget.setPointerCapture?.(e.pointerId); const v = where(e); setDrag(v); onOver?.(steps[nearest(v)]!.id); }}
      onPointerMove={(e) => { if (drag === null) return; const v = where(e); setDrag(v); onOver?.(steps[nearest(v)]!.id); }}
      onPointerUp={(e) => { if (drag === null) return; const i = nearest(where(e)); setDrag(null); choose(i); }}
      onPointerCancel={() => { setDrag(null); onOver?.(null); }}
    >
      <span aria-hidden className="step-fill" />
      {steps.map((s, i) => <span key={s.id} aria-hidden data-step={s.id} data-under={i / last <= p + 0.001 ? '' : undefined} className="step-dot" style={{ '--at': i / last } as CSSProperties} />)}
      <span aria-hidden className="step-knob" />
    </div>
  );
}

/** Whether the panel is open. A press outside the box's parts for it closes it, and Escape, which gives the focus back to the button. */
export function useBoxPanel(): { open: boolean; setOpen: (open: boolean) => void; button: RefObject<HTMLButtonElement | null>; panel: RefObject<HTMLDivElement | null>; id: string } {
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const id = useId();
  useEffect(() => {
    if (!open) return undefined;
    const inside = (t: EventTarget | null) => t instanceof Node && (panel.current?.contains(t) || button.current?.contains(t));
    const away = (e: Event) => { if (!inside(e.target)) setOpen(false); };
    const key = (e: globalThis.KeyboardEvent) => {
      if (e.key !== 'Escape' || e.isComposing) return;
      e.preventDefault(); e.stopPropagation();
      if (panel.current?.contains(document.activeElement)) button.current?.focus();
      setOpen(false);
    };
    document.addEventListener('pointerdown', away, true);
    document.addEventListener('keydown', key, true);
    return () => { document.removeEventListener('pointerdown', away, true); document.removeEventListener('keydown', key, true); };
  }, [open]);
  return { open, setOpen, button, panel, id };
}
type Panel = ReturnType<typeof useBoxPanel>;
/** A press here takes no focus from the text, so a phone's keyboard stays. */
const keepsFocus = { onMouseDown: (e: { preventDefault: () => void }) => e.preventDefault() };

const canChoose = (p: ModelThinkingProps) => p.steps.length > 1 && p.now !== null || (p.models?.length ?? 0) > 1;

/** In the box's row: "Model · Level", always what is really set. A plain word where there is nothing to choose. */
export function ModelThinkingButton({ panel, ...p }: ModelThinkingProps & { panel: Panel }) {
  const level = p.steps.find((s) => s.id === p.now)?.name ?? null;
  const words = <>{p.model && <><span className="mt-model" dir="auto">{p.model}</span>{level && <span className="mt-model mt-dot"> · </span>}</>}{level && <span className="mt-level">{level}</span>}</>;
  if (!p.model && !level) return null;
  if (!canChoose(p)) return <span className="mt-word" data-model-thinking="">{words}</span>;
  return (
    <button ref={panel.button} type="button" className="mt-word" data-model-thinking="" aria-expanded={panel.open} aria-controls={panel.id} aria-label={[p.title, p.model, level].filter(Boolean).join(', ')} {...keepsFocus} onClick={() => panel.setOpen(!panel.open)}>
      {words}<ChevronDown aria-hidden strokeWidth={1.75} />
    </button>
  );
}

/** In the box, above the text. */
export function ModelThinkingPanel({ panel, ...p }: ModelThinkingProps & { panel: Panel }) {
  const [over, setOver] = useState<string | null>(null);
  const [list, setList] = useState(false);
  useEffect(() => { if (!panel.open) { setList(false); setOver(null); } }, [panel.open]);
  if (!canChoose(p)) return null;
  const level = p.steps.find((s) => s.id === (over ?? p.now))?.name ?? null;
  const several = (p.models?.length ?? 0) > 1;
  return (
    <div className="mt-panel" data-open={panel.open ? '' : undefined} id={panel.id} ref={panel.panel} role="group" aria-label={p.title} inert={!panel.open} {...keepsFocus}>
      <div>
        <div className="mt-inside">
          <p className="mt-line">
            {p.model && (several
              ? <button type="button" data-models="" aria-expanded={list} onClick={() => setList(!list)}><span dir="auto">{p.model}</span><ChevronRight aria-hidden strokeWidth={1.75} className={cn(list && 'rotate-90')} /></button>
              : <span dir="auto">{p.model}</span>)}
            {level && !list && <b>{level}</b>}
          </p>
          {list && p.models ? (
            <div role="group" aria-label={p.modelsTitle} className="mt-models">
              {p.models.map((m) => <button key={m.id} type="button" data-model={m.id} aria-pressed={m.id === p.modelNow} disabled={p.busy} onClick={() => { if (m.id !== p.modelNow) p.onModel?.(m.id); setList(false); }}><span dir="auto">{m.name}</span>{m.more && <small>{m.more}</small>}{m.id === p.modelNow && <Check aria-hidden strokeWidth={1.75} />}</button>)}
            </div>
          ) : p.steps.length > 1 && p.now !== null && <StepSlider title={p.thinkingTitle} steps={p.steps} now={p.now} busy={p.busy} onStep={p.onStep} onOver={setOver} />}
          {p.note}
        </div>
      </div>
    </div>
  );
}
