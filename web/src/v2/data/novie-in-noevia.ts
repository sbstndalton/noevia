import { apiFetch } from '../../shared/api';

// "Novie can work in Noevia" (/api/novie-door): the one switch for her way in, and what she did last. The server answers one account only and
// says 404 to everybody else, and while it isn't set up: then there is nothing to show. No answer holds a title, a text or a token.

export interface Door {
  on: boolean;
  /** Milliseconds; null while it was never moved. */
  changedAt: number | null;
  /** Whether she has a live key for it. Without one nothing comes in, whatever the switch says. */
  hasKey: boolean;
}

export const DOOR_KINDS = ['projects', 'project', 'goal', 'instructions', 'memory', 'document', 'chat', 'code', 'code_task', 'waiting', 'other'] as const;
export const DOOR_RESULTS = ['ok', 'missing', 'diary_off', 'off', 'slow'] as const;
export type DoorKind = (typeof DOOR_KINDS)[number];
/** `unclear`: a word this page doesn't know. It is never shown as if it had gone well. */
export type DoorResult = (typeof DOOR_RESULTS)[number] | 'unclear';
export interface DoorEntry {
  at: number;
  kind: DoorKind;
  /** null: not about one project. A project without a name was deleted. */
  project: { name: string | null } | null;
  diary: boolean;
  result: DoorResult;
  times: number;
}

export class DoorError extends Error {
  constructor(readonly code: string, readonly status: number) { super(code); }
  /** This account has no such switch, or not any more. */
  get absent(): boolean { return [401, 403, 404, 405].includes(this.status); }
  /** The door is there, but the server couldn't read or save its state. Only the one account ever gets this answer. */
  get unavailable(): boolean { return this.status === 503 && this.code === 'unavailable'; }
}

const PATH = '/api/novie-door';
/** An answer that doesn't come is no answer: the page then says that it doesn't know. */
const PATIENCE_MS = 20_000;

const record = (v: unknown): Record<string, unknown> => (v && typeof v === 'object' && !Array.isArray(v) ? v as Record<string, unknown> : {});
const seconds = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) && v > 0 && v < 1e11 ? v * 1000 : null);

/** A damaged answer is an error, never "off". */
export function parseDoor(value: unknown): Door {
  const v = record(value);
  if (typeof v.on !== 'boolean') throw new DoorError('bad_reply', 200);
  return { on: v.on, changedAt: seconds(v.changedAt), hasKey: typeof record(v.token).id === 'string' };
}

export function parseDoorEntries(value: unknown): DoorEntry[] {
  const list = record(value).entries;
  if (!Array.isArray(list)) throw new DoorError('bad_reply', 200);
  return list.flatMap((raw): DoorEntry[] => {
    const v = record(raw);
    const at = seconds(v.at);
    if (at === null) return [];
    const name = record(v.project).name;
    return [{
      at,
      kind: DOOR_KINDS.find((k) => k === v.kind) ?? 'other',
      project: v.project && typeof v.project === 'object' ? { name: typeof name === 'string' && name.trim() ? name : null } : null,
      diary: v.diary === true,
      result: DOOR_RESULTS.find((r) => r === v.result) ?? 'unclear',
      times: typeof v.times === 'number' && Number.isInteger(v.times) && v.times > 1 ? v.times : 1,
    }];
  });
}

async function ask(path: string, init: RequestInit = {}): Promise<unknown> {
  const r = await apiFetch(path, { ...init, signal: AbortSignal.timeout(PATIENCE_MS) });
  const body: unknown = await r.json().catch(() => null);
  if (!r.ok) {
    const code = record(body).error;
    throw new DoorError(typeof code === 'string' ? code : 'unknown', r.status);
  }
  return body;
}

export const fetchDoor = async (): Promise<Door> => parseDoor(await ask(PATH));
/** The answer to "off" comes when every open connection of hers has ended. */
export const setDoor = async (on: boolean): Promise<Door> =>
  parseDoor(await ask(PATH, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ on }) }));
export const fetchDoorEntries = async (): Promise<DoorEntry[]> => parseDoorEntries(await ask(`${PATH}/last`));
