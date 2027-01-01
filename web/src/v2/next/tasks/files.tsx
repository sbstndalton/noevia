// Files and voice in the Tasks box (row 10, PLAN-TASKS-FILES.md).
// Reuses Hearing/putIn (data/hearing.ts), LONGEST_S (lib/plain-sound.ts) and NovieFiles helpers (data/novie-files.ts).
// Files are off unless GET /tasks advertises `files`. Voice is off unless `novieHears` is on (or test deps are passed).
// Spoken words land in the draft box as text; nothing is recorded or sent before he presses. Diary box is untouched.
import { useEffect, useRef, useState, useSyncExternalStore, type DragEvent, type RefObject } from 'react';
import { Textarea } from '../../components/ui/textarea';
import { useFeature } from '../../data/features';
import { useT } from '../../i18n';
import { Hearing, putIn, type HearDeps, type Heard, type HearWhy } from '../../data/hearing';
import { LONGEST_S } from '../../lib/plain-sound';
import { showDirectionControls } from '../../../shared/visible-controls';
import { composerKeyAction, useAccountPreferences } from '../../../shared/user-preferences';
import { Chip } from './Chip';
import { filesText, type TaskFilesKey } from './files-i18n';
import {
  TaskFileBags,
  type HeldTaskFile,
  type TalkFile,
  type TaskFilesCap,
  type TaskFileWhy,
  type TaskWaitingFile,
} from './files-contract';
import './files.css';

const FILE_WHY_KEY: Record<TaskFileWhy, TaskFilesKey> = {
  too_large: 'files.tooLarge',
  empty: 'files.empty',
  bad_type: 'files.badType',
  pdf_not_yet: 'files.pdfNotYet',
  heic: 'files.heic',
  no_room: 'files.noRoom',
  no_folder: 'files.noFolder',
  file_broken: 'files.broken',
  locked: 'files.locked',
  lost: 'files.lost',
  wrong: 'files.wrong',
  gone: 'files.gone',
};

const HEAR_WHY_KEY: Record<HearWhy, TaskFilesKey> = {
  refused: 'voice.refused',
  not_ready: 'voice.notReady',
  reload: 'voice.reload',
  none: 'voice.none',
  in_use: 'voice.inUse',
  cannot: 'voice.cannot',
  nothing: 'voice.nothing',
  too_long: 'voice.tooLong',
  busy: 'voice.busy',
  no_room: 'voice.noRoom',
  away: 'voice.away',
  broken: 'voice.broken',
};

const RETRYABLE = (why: TaskFileWhy) => !['heic', 'empty', 'too_large', 'bad_type', 'pdf_not_yet', 'gone'].includes(why);
const clock = (seconds: number) => `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`;
const mbOf = (bytes: number) => Math.max(1, Math.round(bytes / (1024 * 1024)));

/** Subscribes to the waiting file bag for one spot only. */
export function useTaskFiles(bags: TaskFileBags, spot: string) {
  const snap = useSyncExternalStore(bags.subscribe, bags.snapshot, bags.snapshot);
  const files = snap.spots[spot] ?? [];
  const tooMany = snap.tooMany[spot] === true;
  const ready = files.every((f) => f.id !== null);
  const hasError = files.some((f) => f.why !== null);
  const uploading = files.some((f) => f.id === null && f.why === null);
  return { files, tooMany, ready, hasError, uploading };
}

/** Reuses Hearing + putIn so spoken words land in this task box's draft, never auto-sent. */
export function useTaskVoice(
  writeDown: (sound: Uint8Array<ArrayBuffer>, signal: AbortSignal) => Promise<Heard>,
  getDraft: () => string,
  setDraft: (text: string) => void,
  boxRef: RefObject<HTMLTextAreaElement | null>,
  deps?: HearDeps,
) {
  const cbRef = useRef({ writeDown, getDraft, setDraft, boxRef });
  cbRef.current = { writeDown, getDraft, setDraft, boxRef };
  const [hearing] = useState(
    () =>
      new Hearing(
        (sound, signal) => cbRef.current.writeDown(sound, signal),
        (heard) => {
          const cur = cbRef.current.getDraft();
          const el = cbRef.current.boxRef.current;
          const own = !!el && el.value === cur && (document.activeElement === el || el.selectionEnd > 0);
          const { text, end } = putIn(cur, own ? el.selectionStart : cur.length, own ? el.selectionEnd : cur.length, heard);
          cbRef.current.setDraft(text);
          if (el && window.matchMedia?.('(pointer: fine)').matches) {
            requestAnimationFrame(() => {
              el.focus();
              el.setSelectionRange(end, end);
            });
          }
        },
        deps,
      ),
  );
  const state = useSyncExternalStore(hearing.subscribe, hearing.snapshot, hearing.snapshot);
  useEffect(() => {
    const onHidden = () => { if (document.visibilityState === 'hidden') hearing.hidden(); };
    const onGone = () => hearing.cancel();
    document.addEventListener('visibilitychange', onHidden);
    window.addEventListener('pagehide', onGone);
    return () => {
      document.removeEventListener('visibilitychange', onHidden);
      window.removeEventListener('pagehide', onGone);
      hearing.cancel();
    };
  }, [hearing]);
  return { hearing, ...state };
}

/** Waiting file chips inside one task's box, with remove (`×`) and plain-word errors. */
export function TaskFilesRow({
  files,
  maxBytes,
  onRemove,
  onRetry,
  locale,
}: {
  files: TaskWaitingFile[];
  maxBytes: number;
  onRemove: (key: string) => void;
  onRetry: (key: string) => void;
  locale?: string;
}) {
  if (!files.length) return null;
  const maxMb = mbOf(maxBytes);
  return (
    <div className="nxtf-files" role="list" aria-label={filesText('files.list', undefined, locale)} data-task-files="">
      {files.map((f) => {
        const percent = Math.round(f.part * 100);
        const safeName = showDirectionControls(f.name);
        const note = f.why
          ? filesText(FILE_WHY_KEY[f.why], { max: maxMb }, locale)
          : f.id
            ? filesText('files.ready', undefined, locale)
            : filesText('files.going', { percent }, locale);
        return (
          <div
            key={f.key}
            role="listitem"
            className="nxtf-file"
            data-task-file={f.why ?? (f.id ? 'ready' : 'going')}
            data-task-file-key={f.key}
            data-state={f.why ? 'error' : f.id ? 'ready' : 'going'}
          >
            <span className="nxtf-file-info">
              <span className="nxtf-file-name">
                <bdi>{safeName}</bdi>
              </span>
              <small className="nxtf-file-note" role={f.why ? 'alert' : undefined}>
                {note}
              </small>
              {!f.id && !f.why && <progress className="nxtf-file-prog" max={100} value={percent} aria-label={safeName} />}
            </span>
            {f.why && RETRYABLE(f.why) && (
              <button
                type="button"
                className="nxtf-file-act"
                data-task-file-retry=""
                aria-label={filesText('files.retry', { name: safeName }, locale)}
                onClick={() => onRetry(f.key)}
              >
                ↻
              </button>
            )}
            <button
              type="button"
              className="nxtf-file-act"
              data-task-file-remove=""
              aria-label={filesText('files.remove', { name: safeName }, locale)}
              onClick={() => onRemove(f.key)}
            >
              ×
            </button>
          </div>
        );
      })}
    </div>
  );
}

/** Attached files returned on a GET /task talk line (names alone or objects; `id` is used only as a key). */
export function TaskTalkFiles({ files, locale }: { files: TalkFile[]; locale?: string }) {
  if (!files.length) return null;
  return (
    <ul className="nxtf-talk-files" aria-label={filesText('files.attached', undefined, locale)} data-task-talk-files="">
      {files.map((f) => (
        <li key={f.key} className="nxtf-talk-file" data-task-talk-file={f.key}>
          <bdi>{showDirectionControls(f.name)}</bdi>
        </li>
      ))}
    </ul>
  );
}

/** Shown when `can.retry` is false because her door no longer has the files from that message. */
export function TaskRetryFilesNote({ locale }: { locale?: string }) {
  return (
    <p role="status" className="nxtf-note" data-task-files-retry-gone="">
      {filesText('files.retryGone', undefined, locale)}
    </p>
  );
}

/** Shown on a waiting-line row (row 7) with `fits: false` because an uploaded file expired before its turn. */
export function TaskLineFilesNote({ locale }: { locale?: string }) {
  return (
    <p role="status" className="nxtf-note" data-task-files-line-gone="">
      {filesText('files.lineGone', undefined, locale)}
    </p>
  );
}

export interface TaskFilesBoxProps {
  /** `""` for adding a new task, or the open task's id. Files wait only in this spot. */
  spot: string;
  /** `reply` may send files without words; `add` and `answer` always require words. */
  kind?: 'add' | 'reply' | 'answer';
  /** From GET /tasks `files`. Null keeps all file UI off. */
  cap: TaskFilesCap | null;
  bags: TaskFileBags;
  draft: string;
  placeholder: string;
  busy?: boolean;
  locked?: boolean;
  /** Reused `tab.writeDown`. Voice stays off when absent or when `novieHears` is off (unless `hearDeps` is passed). */
  writeDown?: (sound: Uint8Array<ArrayBuffer>, signal: AbortSignal) => Promise<Heard>;
  hearDeps?: HearDeps;
  locale?: string;
  onType: (text: string) => void;
  /** Called only when he presses Send. Receives text + ready file ids (and held objects for giveBack). */
  onSend: (payload: { text: string; files: string[]; held: HeldTaskFile[] }) => void;
}

/** Keeps the voice bar, hear error, or a newly refused file note visible inside `.nxtf-tray` without scrolling the outer page. */
export function useTrayReveal(trayRef: RefObject<HTMLDivElement | null>, hearActive: boolean, hearWhy: HearWhy | null, errorKeys: string): void {
  const prevHear = useRef(false);
  const prevWhy = useRef<HearWhy | null>(null);
  const prevErrors = useRef('');
  useEffect(() => {
    const tray = trayRef.current;
    if (tray) {
      if ((hearActive && !prevHear.current) || (hearWhy && hearWhy !== prevWhy.current)) {
        tray.scrollTop = 0;
      } else if (errorKeys && errorKeys !== prevErrors.current) {
        const seen = new Set(prevErrors.current ? prevErrors.current.split('|') : []);
        const added = errorKeys.split('|').filter((k) => !seen.has(k));
        const newest = added[added.length - 1];
        if (newest) {
          const target = Array.from(tray.querySelectorAll<HTMLElement>('[data-task-file-key]'))
            .find((el) => el.dataset.taskFileKey === newest);
          if (target) {
            const tr = tray.getBoundingClientRect();
            const er = target.getBoundingClientRect();
            if (er.top < tr.top) tray.scrollTop -= tr.top - er.top;
            else if (er.bottom > tr.bottom) tray.scrollTop += er.bottom - tr.bottom;
          }
        }
      }
    }
    prevHear.current = hearActive;
    prevWhy.current = hearWhy;
    prevErrors.current = errorKeys;
  }, [trayRef, hearActive, hearWhy, errorKeys]);
}

/** Concept-matched Tasks message box (`+`, waiting file chips, `Talk`, `Send`), safe against older servers. */
export function TaskFilesBox({
  spot,
  kind,
  cap,
  bags,
  draft,
  placeholder,
  busy = false,
  locked = false,
  writeDown,
  hearDeps,
  locale,
  onType,
  onSend,
}: TaskFilesBoxProps) {
  const { sendKey } = useAccountPreferences();
  const t = useT();
  const active = locale ?? t.locale;
  const hearsFlag = useFeature('novieHears').on;
  const mayHear = !!writeDown && (hearsFlag || !!hearDeps) && !locked;
  const filesOn = cap !== null && !locked;

  const boxRef = useRef<HTMLTextAreaElement>(null);
  const pickerRef = useRef<HTMLInputElement>(null);
  const trayRef = useRef<HTMLDivElement>(null);
  const draftRef = useRef(draft);
  draftRef.current = draft;

  const [dropping, setDropping] = useState(false);
  const dragDepth = useRef(0);

  const { files, tooMany, ready, hasError, uploading } = useTaskFiles(bags, spot);
  const noopWrite = async (): Promise<Heard> => null;
  const { hearing, at, seconds, why: hearWhy } = useTaskVoice(
    writeDown ?? noopWrite,
    () => draftRef.current,
    onType,
    boxRef,
    hearDeps,
  );
  const errorKeys = files.filter((f) => f.why).map((f) => f.key).join('|');
  useTrayReveal(trayRef, at !== 'off', hearWhy, errorKeys);

  // Stop listening cleanly when locked or when voice capability disappears.
  useEffect(() => {
    if (!mayHear && at !== 'off') hearing.cancel();
  }, [mayHear, at, hearing]);

  const addFiles = (chosen: File[]) => {
    if (!filesOn || !chosen.length) return;
    bags.add(spot, chosen);
  };

  const actionKind = kind ?? (spot === '' ? 'add' : 'reply');
  const needsWords = actionKind !== 'reply';
  const hasReadyFiles = files.some((f) => f.id !== null);
  const canSend = !busy && !locked && ready && (needsWords ? !!draft.trim() : !!draft.trim() || hasReadyFiles);

  const submit = () => {
    if (!canSend) return;
    hearing.cancel();
    const held = filesOn ? bags.take(spot) : [];
    const ids = held.filter((h) => h.id !== null).map((h) => h.id!);
    onSend({ text: draft, files: ids, held });
    if (window.matchMedia?.('(hover: hover) and (pointer: fine)').matches) boxRef.current?.focus();
  };

  const hasDraggedFiles = (e: DragEvent) => Array.from(e.dataTransfer?.types ?? []).includes('Files');
  const listening = at === 'listening';
  const hearStatus =
    at === 'off'
      ? ''
      : filesText(listening ? 'voice.listening' : at === 'asking' ? 'voice.asking' : 'voice.writing', undefined, active);

  return (
    <div
      className="nx-box nxt-box"
      data-task-box={spot || 'new'}
      data-task-files-on={filesOn ? '1' : '0'}
      data-task-hears={at}
    >
      {mayHear && <p role="status" className="sr-only">{hearStatus}</p>}
      {(mayHear || filesOn) && (
        <div ref={trayRef} className="nxtf-tray" data-task-tray="">
          {mayHear && (
            <>
              <p role={hearWhy ? 'alert' : undefined} className="nxtf-note" data-task-hear-why={hearWhy ?? undefined}>
                {hearWhy ? filesText(HEAR_WHY_KEY[hearWhy], undefined, active) : ''}
              </p>
              {hearStatus && (
                <div className="nxtf-hear" data-task-hear-bar="">
                  <span className="nxtf-hear-state" aria-hidden>
                    {listening && <i className="nxtf-hear-dot" />}
                    {hearStatus}
                  </span>
                  {listening && (
                    <span className="nxtf-hear-time" role="timer" aria-live="off">
                      {filesText('voice.time', { time: clock(seconds), max: clock(LONGEST_S) }, active)}
                    </span>
                  )}
                  <button
                    type="button"
                    className="nx-chip nx-chip-quiet nxtf-hear-cancel"
                    data-task-hear-cancel=""
                    onClick={() => hearing.cancel()}
                  >
                    {filesText('voice.cancel', undefined, active)}
                  </button>
                </div>
              )}
            </>
          )}

          {filesOn && (
            <>
              <TaskFilesRow
                files={files}
                maxBytes={cap.maxBytes}
                locale={active}
                onRemove={(key) => bags.remove(spot, key)}
                onRetry={(key) => bags.retry(spot, key)}
              />
              {tooMany && (
                <p role="alert" className="nxtf-note" data-task-files-too-many="">
                  {filesText('files.tooMany', { count: cap.maxCount }, active)}
                </p>
              )}
              {(uploading || hasError) && (
                <p role="status" className="nxtf-note" data-task-files-wait="">
                  {filesText('files.waitUpload', undefined, active)}
                </p>
              )}
              {needsWords && hasReadyFiles && !draft.trim() && !uploading && !hasError && (
                <p role="status" className="nxtf-note" data-task-files-need-words="">
                  {filesText('files.needWords', undefined, active)}
                </p>
              )}
            </>
          )}
        </div>
      )}

      <form
        className="nx-box-row"
        data-task-dropping={dropping ? '' : undefined}
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
        onKeyDown={(e) => {
          if (e.key === 'Escape' && at !== 'off') {
            e.preventDefault();
            hearing.cancel();
          }
        }}
        onDragEnter={(e) => {
          if (!filesOn || !hasDraggedFiles(e)) return;
          e.preventDefault();
          dragDepth.current += 1;
          setDropping(true);
        }}
        onDragOver={(e) => {
          if (!filesOn || !hasDraggedFiles(e)) return;
          e.preventDefault();
          e.dataTransfer.dropEffect = 'copy';
        }}
        onDragLeave={(e) => {
          if (!filesOn || !hasDraggedFiles(e)) return;
          dragDepth.current = Math.max(0, dragDepth.current - 1);
          if (!dragDepth.current) setDropping(false);
        }}
        onDrop={(e) => {
          if (!filesOn) return;
          const dropped = Array.from(e.dataTransfer?.files ?? []);
          if (!dropped.length && !hasDraggedFiles(e)) return;
          e.preventDefault();
          dragDepth.current = 0;
          setDropping(false);
          addFiles(dropped);
        }}
      >
        {filesOn && (
          <>
            <input
              ref={pickerRef}
              type="file"
              multiple
              hidden
              data-task-file-input=""
              accept={cap.accept ? cap.accept.join(',') : undefined}
              aria-label={filesText('files.add', undefined, active)}
              onChange={(e) => {
                const chosen = Array.from(e.target.files ?? []);
                e.target.value = '';
                addFiles(chosen);
              }}
            />
            <button
              type="button"
              className="nx-chip nx-chip-quiet nxtf-plus"
              data-task-plus=""
              aria-label={filesText('files.add', undefined, active)}
              disabled={files.length >= cap.maxCount}
              onClick={() => pickerRef.current?.click()}
            >
              +
            </button>
          </>
        )}

        <Textarea
          ref={boxRef}
          rows={1}
          autoComplete="off"
          value={draft}
          placeholder={placeholder}
          aria-label={placeholder}
          className="nx-box-input"
          data-task-input=""
          onChange={(e) => onType(e.target.value)}
          onPaste={(e) => {
            if (!filesOn) return;
            const pasted = Array.from(e.clipboardData?.files ?? []);
            if (pasted.length) {
              e.preventDefault();
              addFiles(pasted);
            }
          }}
          onKeyDown={(e) => {
            if (
              composerKeyAction(
                {
                  key: e.key,
                  shiftKey: e.shiftKey,
                  metaKey: e.metaKey,
                  ctrlKey: e.ctrlKey,
                  isComposing: e.nativeEvent.isComposing,
                },
                sendKey,
              ) !== 'send'
            ) {
              return;
            }
            e.preventDefault();
            submit();
          }}
        />

        <div className="nxtf-acts">
          {mayHear && (
            <button
              type="button"
              className="nx-chip nxtf-voice"
              data-task-speak={at}
              aria-pressed={listening}
              aria-label={filesText(listening ? 'voice.stopLabel' : 'voice.startLabel', undefined, active)}
              disabled={at === 'asking' || at === 'writing'}
              onClick={() => void (listening ? hearing.finish() : hearing.start())}
            >
              {filesText(listening ? 'voice.stop' : 'voice.talk', undefined, active)}
            </button>
          )}
          <Chip kind="main" type="submit" data-task-send="" disabled={!canSend}>
            {filesText('box.send', undefined, active)}
          </Chip>
        </div>
      </form>
    </div>
  );
}
