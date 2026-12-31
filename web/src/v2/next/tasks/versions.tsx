// Result versions, "Not quite", and reopening a done task (piece G, rev 2).
// Concept reference: hub/design/novie-v62/index.html (lines ~1085-1097, 1282: again, ver, see).
// Strictly off unless the server advertises versions support; never fabricates a version that isn't stored.
import { useEffect, useRef, useState } from 'react';
import { Chip } from './Chip';
import {
  missingFileCount,
  type TaskVersionFile,
  type TaskVersionSummary,
  type TaskVersionsStore,
  useVersionsOf,
} from './versions-model';
import { useVersionsT } from './versions-i18n';
import { useTooSoon } from '../chat/too-soon';
import { formatSize } from '../../i18n/format';
import { useT } from '../../i18n';
import '../../i18n/novie';
import { LOOKS, type MadeState } from '../../data/novie-made';
import { plain } from '../../surfaces/NovieTasks';
import './versions.css';

const formatTime = (ms: number, locale: string): string => {
  try {
    return new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short' }).format(new Date(ms));
  } catch {
    return new Date(ms).toISOString().slice(0, 16).replace('T', ' ');
  }
};

export interface TaskVersionsSectionProps {
  taskId: string;
  taskTitle: string;
  /** Current server task state (e.g. 'ready', 'done', 'working', 'waiting'). */
  state: string;
  store: TaskVersionsStore;
  lost?: boolean;
  onOpenFile?: (file: TaskVersionFile) => void;
  onSaveFile?: (file: TaskVersionFile) => void;
  fileStates?: MadeState['cards'];
}

/**
 * Displays stored result versions for a task:
 * - While viewing a version: full reader with "Close", "Version N" / "Version N, the earlier one", text, and files.
 * - While ready/done with stored versions: latest stored result card + chips for each earlier stored version.
 * - When `summary` is null (e.g. after a restart): shows version number and time, never invented words.
 * - While working/waiting with prior stored versions: "The version before" card.
 * Renders nothing when the server does not support versions or when `versions` is empty (pre-feature tasks).
 */
export function TaskVersionsSection({
  taskId,
  taskTitle,
  state,
  store,
  lost = false,
  onOpenFile,
  onSaveFile,
  fileStates,
}: TaskVersionsSectionProps) {
  const vt = useVersionsT();
  const t = useT();
  const snap = useVersionsOf(store);
  if (!snap.supported) return null;

  const versions = snap.byTask[taskId] ?? [];
  if (!versions.length) return null;

  const latest = versions[versions.length - 1]!;
  const earlier = versions.slice(0, -1);
  const over = state === 'ready' || state === 'done';
  const active = snap.viewing && snap.viewing.task === taskId ? snap.viewing : null;

  if (active) {
    const isEarlier = active.version < latest.version;
    const label = isEarlier
      ? vt('nextVersions.versionEarlier', { n: String(active.version) })
      : vt('nextVersions.version', { n: String(active.version) });
    const missing = active.detail ? missingFileCount(active.detail) : 0;

    return (
      <section className="nxv-view" data-version-viewer={active.version} aria-label={label}>
        <div className="nxv-head">
          <Chip data-version-close="" onClick={() => store.closeVersion()}>
            {vt('nextVersions.close')}
          </Chip>
          <span className="nxv-head-label" data-version-label="">{label}</span>
        </div>

        {active.how === 'loading' && (
          <p role="status" className="nxv-meta" data-version-loading="">
            {vt('nextVersions.loading')}
          </p>
        )}

        {active.how === 'missing' && (
          <p role="alert" className="nxv-err" data-version-missing="">
            {vt('nextVersions.missing')}
          </p>
        )}

        {active.how === 'lost' && (
          <div className="nxv-acts">
            <p role="alert" className="nxv-err" data-version-lost="">
              {vt('nextVersions.loadLost')}
            </p>
            <Chip
              data-version-retry=""
              disabled={lost}
              onClick={() => {
                void store.openVersion(taskId, active.version);
              }}
            >
              {vt('nextVersions.retry')}
            </Chip>
          </div>
        )}

        {active.how === 'here' && active.detail && (
          <>
            {active.detail.gone ? (
              <p role="status" className="nxv-meta" data-version-gone="">
                {vt('nextVersions.gone')}
              </p>
            ) : (
              <>
                {active.detail.text !== null && (
                  <p className="nxv-body" dir="auto" data-version-text="">
                    {plain(active.detail.text)}
                  </p>
                )}
                {active.detail.cut && (
                  <p className="nxv-meta" data-version-cut="">
                    {vt('nextVersions.cut')}
                  </p>
                )}
              </>
            )}

            {!active.detail.kept && (
              <p className="nxv-meta" data-version-not-kept="">
                {vt('nextVersions.notKept')}
              </p>
            )}

            {!active.detail.gone && (active.detail.files.length > 0 || missing > 0) && (
              <>
                <h3 className="nxv-files-heading">{vt('nextVersions.files')}</h3>
                {active.detail.files.length > 0 && (
                  <ul className="nxv-files" data-version-files="" aria-label={vt('nextVersions.files')}>
                    {active.detail.files.map((file) => {
                      const how = fileStates?.[file.made];
                      const gone = how === 'gone';
                      return (
                        <li key={file.made} className="nxv-file" data-version-file={file.made} data-gone={gone ? 'true' : undefined} data-how={how}>
                          <div className="nxv-file-info">
                            <span className="nxv-file-name" dir="auto">
                              <bdi>{plain(file.name)}</bdi>
                            </span>
                            <span className="nxv-file-meta">
                              {formatSize(file.size).replace(/\s/g, '\u00a0')}
                            </span>
                          </div>
                          {(onOpenFile || onSaveFile) && (
                            <div className="nxv-file-acts">
                              {onOpenFile && LOOKS[file.type] !== null && (
                                <Chip
                                  data-version-file-open={file.made}
                                  aria-disabled={gone || undefined}
                                  onClick={() => { if (!gone) onOpenFile(file); }}
                                >
                                  {vt('nextVersions.openFile')}
                                </Chip>
                              )}
                              {onSaveFile && (
                                <Chip
                                  kind="quiet"
                                  data-version-file-save={file.made}
                                  aria-disabled={gone || undefined}
                                  onClick={() => { if (!gone) onSaveFile(file); }}
                                >
                                  {vt('nextVersions.saveFile')}
                                </Chip>
                              )}
                            </div>
                          )}
                          <p role="status" className="nxv-file-status" data-version-file-status={how ?? undefined}>
                            {how === 'fetching' ? t('novie.made.fetching') : how ? t(how === 'gone' ? 'novie.made.gone' : 'novie.made.lost') : ''}
                          </p>
                        </li>
                      );
                    })}
                  </ul>
                )}
                {missing > 0 && (
                  <p className="nxv-meta" data-version-files-missing={missing}>
                    {vt.plural('nextVersions.filesMissing', missing)}
                  </p>
                )}
              </>
            )}
          </>
        )}
      </section>
    );
  }

  const cardSubtitle = (v: TaskVersionSummary): string => {
    if (!over) return vt('nextVersions.before');
    if (v.summary) return plain(v.summary);
    return `${vt('nextVersions.version', { n: String(v.version) })} · ${formatTime(v.at, vt.locale)}`;
  };

  return (
    <div className="nxv-wrap" data-task-versions={versions.length}>
      <button
        type="button"
        className="nxv-shot"
        data-sky-glass=""
        data-version-card={latest.version}
        disabled={lost}
        onClick={() => {
          void store.openVersion(taskId, latest.version);
        }}
      >
        <span className="nxv-cap">
          <b dir="auto">{plain(taskTitle)}</b>
          <small dir="auto">{cardSubtitle(latest)}</small>
        </span>
        <span className="nxv-open-word">
          {vt('nextVersions.open')} · {vt('nextVersions.version', { n: String(latest.version) })}
        </span>
      </button>

      {over && earlier.length > 0 && (
        <ul className="nxv-list" aria-label={vt('nextVersions.listLabel')}>
          {earlier.map((v) => (
            <li key={v.version}>
              <Chip
                kind="quiet"
                data-version-open={v.version}
                disabled={lost}
                onClick={() => {
                  void store.openVersion(taskId, v.version);
                }}
              >
                {v.summary
                  ? vt('nextVersions.version', { n: String(v.version) })
                  : `${vt('nextVersions.version', { n: String(v.version) })} · ${formatTime(v.at, vt.locale)}`}
              </Chip>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

export interface TaskVersionActionsProps {
  taskId: string;
  state: string;
  store: TaskVersionsStore;
  lost?: boolean;
  /** Only he presses Done: this is never invoked automatically. */
  onDone?: () => void;
  doneDisabled?: boolean;
  /** Stop always wins: invokes parent Stop and clears any pending version action UI state. */
  onStop?: () => void;
  stopDisabled?: boolean;
}

/**
 * Action bar for versioned tasks:
 * - On `ready`: Done (only when `onDone` is supplied) + "Not quite" (opens required words box).
 * - On `done`: "Open again" (opens required words box).
 * - When queued in the waiting line: hides both acts and says honestly that it waits in line.
 * - While running (`onStop` provided): Stop button that always wins.
 * Renders nothing when the server does not advertise versions support.
 */
export function TaskVersionActions({
  taskId,
  state,
  store,
  lost = false,
  onDone,
  doneDisabled = false,
  onStop,
  stopDisabled = false,
}: TaskVersionActionsProps) {
  const vt = useVersionsT();
  const snap = useVersionsOf(store);
  const [noteOpen, setNoteOpen] = useState(false);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const reopenSeq = useRef(0);
  const wasReopen = useRef(false);

  useEffect(() => {
    if (noteOpen) inputRef.current?.focus();
  }, [noteOpen]);

  const isQueued = !!snap.queuedTasks[taskId];
  const queuedPlace = snap.queuedPlace[taskId] ?? null;
  const can = snap.canByTask[taskId] ?? { notQuite: false, reopen: false };
  const pending = snap.pending[taskId] ?? null;
  const draft = snap.drafts[taskId] ?? '';
  const error = snap.errors[taskId] ?? null;
  const showNotQuite = snap.supported && !isQueued && state === 'ready' && can.notQuite;
  const showReopen = snap.supported && !isQueued && state === 'done' && can.reopen;
  if (showReopen && !wasReopen.current) reopenSeq.current += 1;
  wasReopen.current = showReopen;
  const reopenTooSoon = useTooSoon(showReopen ? `reopen:${taskId}:${reopenSeq.current}` : '');

  if (!snap.supported) return null;
  const showDone = state === 'ready' && !!onDone;
  const showStop = !!onStop && !showNotQuite && !showReopen;
  const showBox = (showNotQuite || showReopen) && (noteOpen || draft.length > 0);

  if (!isQueued && !showNotQuite && !showReopen && !showDone && !showStop && !error) return null;

  const disabled = lost || pending !== null;
  const submit = () => {
    if (showReopen && reopenTooSoon) return;
    if (!noteOpen && !draft.trim()) {
      setNoteOpen(true);
      return;
    }
    if (showNotQuite) void store.notQuite(taskId, draft);
    else if (showReopen) void store.reopen(taskId, draft);
  };

  return (
    <div className="nxv-acts-wrap" data-version-actions={state}>
      <div className="nxv-acts">
        {showDone && (
          <Chip kind="main" data-version-done="" disabled={lost || doneDisabled} onClick={onDone}>
            {vt('nextVersions.done')}
          </Chip>
        )}

        {showNotQuite && (
          <Chip data-version-not-quite="" disabled={disabled} onClick={submit}>
            {pending?.act === 'not_quite' ? vt('nextVersions.sending') : vt('nextVersions.notQuite')}
          </Chip>
        )}

        {showReopen && (
          <Chip kind="main" data-version-reopen="" disabled={disabled || reopenTooSoon} onClick={submit}>
            {pending?.act === 'reopen' ? vt('nextVersions.sending') : vt('nextVersions.reopen')}
          </Chip>
        )}

        {showStop && (
          <Chip
            data-version-stop=""
            disabled={stopDisabled}
            onClick={() => {
              onStop?.();
              store.stopWin(taskId);
            }}
          >
            {vt('nextVersions.stop')}
          </Chip>
        )}
      </div>

      {isQueued && (
        <p role="status" className="nxv-meta" data-version-queued="">
          {queuedPlace
            ? vt('nextVersions.inLinePlace', { n: String(queuedPlace) })
            : vt('nextVersions.inLine')}
        </p>
      )}

      {showBox && (
        <div className="nxv-acts-wrap">
          <textarea
            ref={inputRef}
            className="nxv-note"
            data-version-note=""
            aria-label={vt('nextVersions.noteLabel')}
            placeholder={vt(showReopen ? 'nextVersions.reopenPlaceholder' : 'nextVersions.notePlaceholder')}
            value={draft}
            disabled={disabled}
            required
            rows={2}
            onChange={(e) => store.setDraft(taskId, e.target.value)}
          />
          <div className="nxv-acts">
            <Chip kind="main" data-version-send="" disabled={disabled} onClick={submit}>
              {pending ? vt('nextVersions.sending') : vt('nextVersions.sendNote')}
            </Chip>
          </div>
        </div>
      )}

      {error && (
        <p role="alert" className="nxv-err" data-version-error={error}>
          {vt(`nextVersions.err.${error}`)}
        </p>
      )}
    </div>
  );
}
