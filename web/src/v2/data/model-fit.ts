// S5 "Get a model with fit" (plan 2026-12-02-single-pane-models-providers §2.3, A1, A3, A4): whether one quant of a model fits the engine machine, worked out
// from the machine's own readings (S4 devices: the cards that run models, and the RAM share of the automatic budget) and the quant's size. Plain functions,
// type imports only, so a test loads this alone. Honesty: no size or no reading means "unknown", never a guess; nothing is read from a model's or card's name.
// Two placements (owner, 2026-12-08):
//   single-gpu  one graphics card, then system RAM; the other cards stay free for other models.
//   all-gpus    every graphics card, and system RAM only when they are not enough.
import type { DeviceMachine } from './engine-devices-parse';
import { engineGpus, type AutoBudget } from './engine-health';

export type Placement = 'single-gpu' | 'all-gpus';
export const PLACEMENTS: readonly Placement[] = ['single-gpu', 'all-gpus'];

export type FitVerdict = 'fits' | 'tight' | 'tooBig' | 'unknown';
/** Why: on the graphics memory; part of it in RAM; all of it in RAM; more than the placement has; no size; no reading for the machine; the model service's own
 *  check; the server's plan says no (its own sentence says why). */
export type FitReason = 'gpu' | 'ramSpill' | 'ramOnly' | 'needs' | 'noSize' | 'noReading' | 'service' | 'plan';
/** `gpus`: the numbers of the cards used (empty when only the total graphics memory is known). `ramBytes`: what spills into system RAM. */
export interface Fit { verdict: FitVerdict; reason: FitReason; gpus?: number[]; ramBytes?: number; needBytes?: number; haveBytes?: number }

/** The engine machine's memory for models: each card that runs models (bytes, in the server's order), and the RAM the engine may spill into (null: not known).
 *  `used` is what each card holds now (to pick between equal cards). `vramBytes` is the server's own total graphics memory, for a machine whose cards were
 *  not read: only the all-cards placement can use it. */
export interface Hardware { cards: number[]; ramBytes: number | null; used?: (number | null)[]; vramBytes?: number | null }

/** Room on top of the file for the context memory and the engine's buffers. An estimate until the server's own (plan A1) replaces it. */
export const OVERHEAD = 1.1;
/** The share of a card a model may fill; the rest is the driver's own and the context's growth. */
export const CARD_SHARE = 0.9;
const GIB = 1024 ** 3;
export const MIB = 1024 ** 2;

/** The hardware baseline of the engine machine: its model cards (as S4 marks them; all cards when the server marks none) and the automatic budget's RAM share.
 *  Graphics that share the computer's RAM are not counted as a card when there are real cards: their memory is the RAM figure. */
export function hardwareOf(machine: DeviceMachine | null, budget: AutoBudget | null): Hardware | null {
  const ramBytes = budget && budget.ramGib > 0 ? budget.ramGib * GIB : null;
  const vramBytes = budget && budget.vramGib > 0 ? budget.vramGib * GIB : null;
  const all = machine ? engineGpus(machine).inference.filter((d) => typeof d.memTotalBytes === 'number' && d.memTotalBytes > 0) : [];
  const own = all.filter((d) => !d.usesRam);
  const gpus = own.length > 0 ? own : all;
  if (!machine && vramBytes === null) return null;
  return { cards: gpus.map((d) => d.memTotalBytes as number), ramBytes, used: gpus.map((d) => d.memUsedBytes), vramBytes: gpus.length > 0 ? null : vramBytes };
}

/** GET /api/models/hardware, the server's own reading of the engine machine. Null when it cannot say (`supported: false`, no card with a size), so the
 *  S4 readings are used instead. Cards stay in the server's order, which is the order its plan numbers them in. */
export function hardwareFromServer(v: unknown): Hardware | null {
  const o = (v && typeof v === 'object' ? v : {}) as { supported?: unknown; devices?: unknown; ram?: { usableForModelsMib?: unknown } };
  if (o.supported !== true || !Array.isArray(o.devices)) return null;
  const cards = (o.devices as { index?: unknown; vramTotalMib?: unknown }[])
    .map((d, i) => ({ at: typeof d?.index === 'number' ? d.index : i, bytes: typeof d?.vramTotalMib === 'number' && d.vramTotalMib > 0 ? d.vramTotalMib * MIB : 0 }))
    .sort((a, b) => a.at - b.at).map((d) => d.bytes);
  if (!cards.some((b) => b > 0)) return null;
  const ram = o.ram?.usableForModelsMib;
  return { cards, ramBytes: typeof ram === 'number' && ram > 0 ? ram * MIB : null, vramBytes: null };
}

/** The server's plan for one file, as a fit chip: it replaces the browser's estimate for that file. */
export function planFit(plan: { fits: boolean; devices: number[]; estimate: { ramMib: number } | null }): Fit {
  if (!plan.fits) return { verdict: 'tooBig', reason: 'plan' };
  const ramBytes = (plan.estimate?.ramMib ?? 0) * MIB;
  if (plan.devices.length === 0) return { verdict: 'tight', reason: 'ramOnly', ramBytes };
  const gpus = [...plan.devices].sort((a, b) => a - b);
  return ramBytes > 0 ? { verdict: 'tight', reason: 'ramSpill', gpus, ramBytes } : { verdict: 'fits', reason: 'gpu', gpus };
}

/** The card numbers in the order a placement fills them: the largest first; between equal cards the emptier one, then the first. */
function fillOrder(hw: Hardware): number[] {
  return hw.cards.map((bytes, i) => ({ i, bytes, used: hw.used?.[i] ?? 0 }))
    .filter((c) => c.bytes > 0)
    .sort((a, b) => b.bytes - a.bytes || a.used - b.used || a.i - b.i)
    .map((c) => c.i);
}

const SERVICE: Record<string, FitVerdict> = { fits: 'fits', tight: 'tight', slow: 'tight', oom: 'tooBig', impossible: 'tooBig' };

/** The fit of `bytes` on `hw` under a placement. Without a reading of the machine the model service's own verdict for the file is used (`serviceVerdict`),
 *  said as such. */
export function placeFit(bytes: number | null | undefined, hw: Hardware | null, placement: Placement, serviceVerdict: string | null = null): Fit {
  if (typeof bytes !== 'number' || !Number.isFinite(bytes) || bytes <= 0) return { verdict: 'unknown', reason: 'noSize' };
  const order = hw ? fillOrder(hw) : [];
  // Cards not read: the total graphics memory says something only about using all of it.
  const total = order.length === 0 && placement === 'all-gpus' ? hw?.vramBytes ?? 0 : 0;
  if (order.length === 0 && !(total > 0)) {
    const v = serviceVerdict ? SERVICE[serviceVerdict] : undefined;
    return v ? { verdict: v, reason: 'service' } : { verdict: 'unknown', reason: 'noReading' };
  }
  const need = bytes * OVERHEAD;
  const usable = placement === 'single-gpu' ? order.slice(0, 1) : order;
  const used: number[] = [];
  let room = total * CARD_SHARE;
  if (total > 0 && need <= room) return { verdict: 'fits', reason: 'gpu', gpus: [] };
  for (const i of usable) {
    room += (hw as Hardware).cards[i] * CARD_SHARE;
    used.push(i);
    if (need <= room) return { verdict: 'fits', reason: 'gpu', gpus: used.sort((a, b) => a - b) };
  }
  const gpus = used.sort((a, b) => a - b);
  const ram = hw?.ramBytes ?? 0;
  if (ram > 0 && need <= room + ram) return { verdict: 'tight', reason: 'ramSpill', gpus, ramBytes: need - room };
  return { verdict: 'tooBig', reason: 'needs', needBytes: need, haveBytes: room + ram };
}

/** Full-precision weights: the same model at far more memory than its quantised files, so never the suggestion when a quantised file will do. */
const isFullPrecision = (quant: string | null) => /^(?:BF16|F16|FP16|F32|FP32)$/i.test(quant ?? '');

/** The file to suggest for a placement: the largest quantised one that sits wholly on the cards, else the largest of any kind that does, else the one that
 *  spills the least into RAM, else the smallest (so there is always something selected to look at). Null only for an empty list. */
export function bestChoice<T extends { bytes: number; quant: string | null }>(choices: readonly T[], fitOf: (c: T) => Fit): T | null {
  const sized = choices.filter((c) => c.bytes > 0).sort((a, b) => b.bytes - a.bytes);
  const fits = sized.filter((c) => fitOf(c).verdict === 'fits');
  if (fits.length) return fits.find((c) => !isFullPrecision(c.quant)) ?? fits[0];
  const smallestFirst = [...sized].reverse();
  return smallestFirst.find((c) => fitOf(c).verdict === 'tight') ?? smallestFirst[0] ?? choices[0] ?? null;
}

/** "Only show models that fit": hides only what is known not to fit. An unknown fit stays (it is not known to be too big). */
export const shownWhenFitOnly = (fit: Fit, fitOnly: boolean) => !fitOnly || fit.verdict !== 'tooBig';

/** Bytes still to download for one quant: none once its files are in the models folder, the rest of a running download, else all of it (null: size unknown). */
export function remainingBytes(total: number | null, have: boolean, doneBytes: number | null): number | null {
  if (have) return 0;
  if (typeof total !== 'number' || !(total > 0)) return null;
  return doneBytes !== null && doneBytes > 0 ? Math.max(0, total - doneBytes) : total;
}
