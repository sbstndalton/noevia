// Stub of the PLAN-TASKS-FILES.md contract for client tests and browser QA.
// Never touches the network or real data; keeps everything in memory.
import type { FileDeps } from '../../data/novie-files';
import type { HearDeps, Heard } from '../../data/hearing';
import { DEFAULT_MAX_BYTES, DEFAULT_MAX_FILES, type TalkFile } from './files-contract';

export interface TaskFilesStubOptions {
  /** Null/false simulates an older server without task file uploads. */
  files?: false | true | { max_count?: number; max_bytes?: number; accept?: string[] };
  /** Force a specific upload refusal code for testing. */
  refuseCode?: string | null;
  /** Words returned by the stubbed listening service. */
  heardText?: string;
}

export interface StubCallLog {
  uploads: { name: string; size: number; id: string }[];
  drops: string[][];
  sends: { spot: string; text: string; files: string[] }[];
  talkFiles: Record<string, TalkFile[]>;
  hears: number;
}

/** Creates an in-memory stub matching PLAN-TASKS-FILES.md for GET /tasks, file upload/drop, POST /task and /hear. */
export function createTaskFilesStub(opts: TaskFilesStubOptions = {}) {
  let seq = 0;
  const uuid = () => `00000000-0000-4000-8000-${String(++seq).padStart(12, '0')}`;
  const stored = new Map<string, { name: string; size: number }>();
  const log: StubCallLog = { uploads: [], drops: [], sends: [], talkFiles: {}, hears: 0 };

  let filesField: TaskFilesStubOptions['files'] = opts.files ?? {
    max_count: DEFAULT_MAX_FILES,
    max_bytes: DEFAULT_MAX_BYTES,
    accept: ['image/png', 'image/jpeg', 'image/gif', 'image/webp', 'text/plain'],
  };
  let refuseCode: string | null = opts.refuseCode ?? null;
  let heardText = opts.heardText ?? 'Sort the balcony receipts';
  let hearError: string | null = null;

  const fileDeps: FileDeps = {
    upload: async (blob, said, progress) => {
      const p = new URLSearchParams(said);
      const name = p.get('name') ?? 'file';
      const size = Number(p.get('size') ?? blob.size);
      // P2: mirror server 3524cd897 — task uploads must include for=task.
      if (p.get('for') !== 'task') {
        const err = new Error('bad_type') as Error & { code: string };
        err.code = 'bad_type';
        throw err;
      }
      if (p.get('type') === 'application/pdf' && filesField && typeof filesField === 'object' && Array.isArray(filesField.accept) && !filesField.accept.includes('application/pdf')) {
        const err = new Error('pdf_not_yet') as Error & { code: string };
        err.code = 'pdf_not_yet';
        throw err;
      }
      progress(0.5);
      if (refuseCode) {
        const err = new Error(refuseCode) as Error & { code: string };
        err.code = refuseCode;
        throw err;
      }
      const id = uuid();
      stored.set(id, { name, size });
      log.uploads.push({ name, size, id });
      progress(1);
      return id;
    },
    toJpeg: async (blob) => blob,
    preview: async () => null,
    sha256: async () => '0'.repeat(64),
    drop: async (ids) => {
      log.drops.push([...ids]);
      for (const id of ids) stored.delete(id);
    },
    uuid,
    rest: async () => {},
  };

  /** Fake microphone that yields a short non-silent sample and closes cleanly on stop/abort. */
  let micOpen = false;
  let micStops = 0;
  const hearDeps: HearDeps = {
    open: async (_ended, gone) => {
      if (gone.aborted) throw new Error('aborted');
      micOpen = true;
      const close = () => { micOpen = false; micStops += 1; };
      gone.addEventListener('abort', close, { once: true });
      return {
        rate: 16_000,
        stop: async () => {
          close();
          const buf = new Float32Array(8000);
          for (let i = 0; i < buf.length; i += 1) buf[i] = Math.sin(i * 0.1) * 0.2;
          return [buf];
        },
      };
    },
    now: () => Date.now(),
    every: () => () => {},
  };

  const writeDown = async (_sound: Uint8Array<ArrayBuffer>, signal: AbortSignal): Promise<Heard> => {
    log.hears += 1;
    if (signal.aborted) return null;
    if (hearError) return { why: hearError as Extract<Heard, { why: string }>['why'] };
    return { text: heardText };
  };

  const tasksListPayload = () => ({
    tasks: [],
    needs_you: 0,
    number: 1,
    ...(filesField ? { files: filesField } : {}),
  });

  const recordSend = (spot: string, text: string, files: string[]) => {
    log.sends.push({ spot, text, files: [...files] });
    const list: TalkFile[] = [];
    for (const id of files) {
      const meta = stored.get(id);
      if (meta) list.push({ key: id, id, name: meta.name, size: meta.size });
    }
    if (list.length) log.talkFiles[spot] = [...(log.talkFiles[spot] ?? []), ...list];
  };

  return {
    log,
    stored,
    fileDeps,
    hearDeps,
    writeDown,
    tasksListPayload,
    recordSend,
    get micOpen() { return micOpen; },
    get micStops() { return micStops; },
    setFilesCap: (next: TaskFilesStubOptions['files']) => { filesField = next; },
    setRefuse: (code: string | null) => { refuseCode = code; },
    setHeard: (text: string) => { heardText = text; hearError = null; },
    setHearError: (code: string | null) => { hearError = code; },
  };
}
