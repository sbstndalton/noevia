// S5 "Get a model with fit" (plan 2026-12-02-single-pane-models-providers §2.3, A1, A3, A4): whether one quant of a model fits the engine machine, worked out
// from the machine's own readings (S4 devices: the cards that run models, and the RAM share of the automatic budget) and the quant's size. Plain functions,
// type imports only, so a test loads this alone. Honesty: no size or no reading means "unknown", never a guess; nothing is read from a model's or card's name.
import type { DeviceMachine } from './engine-devices-parse';
import { engineGpus, type AutoBudget } from './engine-health';

export type FitVerdict = 'fits' | 'tight' | 'tooBig' | 'unknown';
/** Why: one card; spread over `cards` cards; part of it in RAM; more than the machine has; no size; no reading for the machine; the model service's own check. */
export type FitReason = 'oneCard' | 'cards' | 'ramSpill' | 'needs' | 'noSize' | 'noReading' | 'service';
export interface Fit { verdict: FitVerdict; reason: FitReason; cards?: number; needBytes?: number; haveBytes?: number }

/** The engine machine's memory for models: each card that runs models (bytes), and the RAM the engine may spill into (null: not known). */
export interface Hardware { cards: number[]; ramBytes: number | null }

/** Room on top of the file for the context memory and the engine's buffers. An estimate until the server's own (plan A1) replaces it. */
export const OVERHEAD = 1.1;
/** The share of a card a model may fill; the rest is the driver's own and the context's growth. */
export const CARD_SHARE = 0.9;
const GIB = 1024 ** 3;

/** The hardware baseline of the engine machine: its model cards (as S4 marks them; all cards when the server marks none) and the automatic budget's RAM share. */
export function hardwareOf(machine: DeviceMachine | null, budget: AutoBudget | null): Hardware | null {
  if (!machine) return null;
  const cards = engineGpus(machine).inference.map((d) => d.memTotalBytes).filter((b): b is number => typeof b === 'number' && b > 0);
  return { cards, ramBytes: budget && budget.ramGib > 0 ? budget.ramGib * GIB : null };
}

const SERVICE: Record<string, FitVerdict> = { fits: 'fits', tight: 'tight', slow: 'tight', oom: 'tooBig', impossible: 'tooBig' };

/** The fit of `bytes` on `hw`. Without a reading of the machine the model service's own verdict for the file is used (`serviceVerdict`), said as such. */
export function estimateFit(bytes: number | null | undefined, hw: Hardware | null, serviceVerdict: string | null = null): Fit {
  if (typeof bytes !== 'number' || !Number.isFinite(bytes) || bytes <= 0) return { verdict: 'unknown', reason: 'noSize' };
  const cards = (hw?.cards ?? []).filter((c) => c > 0).sort((a, b) => b - a);
  if (cards.length === 0) {
    const v = serviceVerdict ? SERVICE[serviceVerdict] : undefined;
    return v ? { verdict: v, reason: 'service' } : { verdict: 'unknown', reason: 'noReading' };
  }
  const need = bytes * OVERHEAD;
  let room = 0;
  for (let i = 0; i < cards.length; i += 1) {
    room += cards[i] * CARD_SHARE;
    if (need <= room) return i === 0 ? { verdict: 'fits', reason: 'oneCard' } : { verdict: 'fits', reason: 'cards', cards: i + 1 };
  }
  const ram = hw?.ramBytes ?? 0;
  if (ram > 0 && need <= room + ram) return { verdict: 'tight', reason: 'ramSpill' };
  return { verdict: 'tooBig', reason: 'needs', needBytes: need, haveBytes: room + ram };
}

/** "Only show models that fit": hides only what is known not to fit. An unknown fit stays (it is not known to be too big). */
export const shownWhenFitOnly = (fit: Fit, fitOnly: boolean) => !fitOnly || fit.verdict !== 'tooBig';

/** Bytes still to download for one quant: none once its files are in the models folder, the rest of a running download, else all of it (null: size unknown). */
export function remainingBytes(total: number | null, have: boolean, doneBytes: number | null): number | null {
  if (have) return 0;
  if (typeof total !== 'number' || !(total > 0)) return null;
  return doneBytes !== null && doneBytes > 0 ? Math.max(0, total - doneBytes) : total;
}
