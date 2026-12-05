// The engine Status block of the AI page (plan 2026-12-02-single-pane-models-providers §2.3, §2.4, A6, S4), as plain functions: which machine of the devices
// answer is the engine's, its graphics cards split into the ones that run models and the others, and the automatic memory budget in words. Honesty rules as in
// engine-devices-parse.ts: nothing is guessed from a device's name, and a figure the server did not send stays out of the sum.
import type { DeviceMachine, DeviceReading, DevicesReading } from './engine-devices-parse';

/** The engine's machine in the devices answer: the one with the provider's machine id, else the only machine marked as an engine that has readings, else the
 *  only engine machine. Never the app's own server (kind "server"): its readings describe the web host, not the models. Null when it cannot be told. */
export function engineMachine(reading: DevicesReading | null, machineId: string | null | undefined): DeviceMachine | null {
  const machines = reading?.machines ?? [];
  if (machineId) {
    const own = machines.find((m) => m.id === machineId);
    if (own) return own.kind === 'server' ? null : own;
  }
  const engines = machines.filter((m) => m.kind === 'engine');
  const read = engines.filter((m) => m.devices.length > 0);
  if (read.length === 1) return read[0];
  return engines.length === 1 ? engines[0] : null;
}

const isGraphics = (d: DeviceReading) => d.kind === 'gpu' || d.kind === 'igpu';

/** The machine's graphics devices, the ones the engine runs models on first. `marked` is false when the server says this for none of them: then the list is in
 *  the server's order and the screen marks nothing (it is not known). */
export interface EngineGpus { inference: DeviceReading[]; other: DeviceReading[]; marked: boolean }
export function engineGpus(m: DeviceMachine): EngineGpus {
  const gpus = m.devices.filter(isGraphics);
  const marked = gpus.some((d) => d.inference !== null);
  if (!marked) return { inference: gpus, other: [], marked };
  return { inference: gpus.filter((d) => d.inference === true), other: gpus.filter((d) => d.inference !== true), marked };
}

/** The machine's RAM reading, when it sent one. */
export const engineRam = (m: DeviceMachine): DeviceReading | null => m.devices.find((d) => d.kind === 'ram') ?? null;

/** The automatic memory budget the server worked out (GET /api/models/inference-budget `auto`): engine VRAM plus the RAM the models may use, which is
 *  min(RAM − reserve − other services, the engine's own limit). `ramGib` is that RAM share. Null when the server sent no usable figure: the line is then left out. */
export interface AutoBudget { gib: number; vramGib: number; ramGib: number }
const num = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v) && v >= 0;
export function autoBudget(raw: unknown): AutoBudget | null {
  if (!raw || typeof raw !== 'object') return null;
  const a = (raw as { auto?: unknown }).auto;
  if (!a || typeof a !== 'object') return null;
  const { gib, vramGib, ramTotalGib, reserveGib, otherServicesGib, engineLimitGib } = a as Record<string, unknown>;
  if (!num(gib) || !num(vramGib) || !(gib > 0) || vramGib > gib) return null;
  // The RAM share the server's own figures give; when they are all there it must agree with gib − vramGib, or the figures disagree and nothing is shown.
  const ramGib = gib - vramGib;
  if (num(ramTotalGib) && num(reserveGib) && num(otherServicesGib) && num(engineLimitGib)) {
    const expected = Math.max(0, Math.min(ramTotalGib - reserveGib - otherServicesGib, engineLimitGib));
    if (Math.abs(expected - ramGib) > 0.15) return null;
  }
  return { gib, vramGib, ramGib };
}
