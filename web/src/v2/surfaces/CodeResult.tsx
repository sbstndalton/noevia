import { useEffect, useRef, useState } from 'react';
import { takeResult, taskFiles, type CodeChanges, type CodeTask } from '../../shared/code/api';
import { Button } from '../components/ui/button';
import { useArmed } from '../components/use-armed';
import type { Seen } from '../components/use-seen';
import { needsSize, readWhole } from '../data/code-whole';
import { refreshCodeTasks } from '../data/code-tasks';
import { isPausedRefusal, codePaused } from '../lib/code-tab-model';
import { takeable, takeRefused, type TaskResult } from '../lib/code-result';
import '../i18n/common';
import '../i18n/folders';
import { useT } from '../i18n';
import type { LinesHere } from './CodeAction';
import { pick, useDownload } from './FilesDownload';

const NOT_WHOLE = { too_large: 'folders.take.tooLong', too_long: 'folders.take.tooLong', changed: 'folders.take.changed' } as const;

/** What he can do with a finished task's work: have the files, and take it into the folder, so that the next task starts with it. Taking it is for the one version whose
 *  lines he has before him, all of them: it is asleep until their beginning and their end were in view (components/use-seen.ts), names that version, and a press counts only on a button that stood
 *  still. A file that is no text has no lines: it says so, with its sizes, and each of them must have been in view too (Security, Dec 25, 2026). */
export function CodeResult({ task, projectId, result, changes, lines, seen, filesSeen, onRead, onFile, onWhole, onDone }: {
  task: CodeTask; projectId: string | null; result: TaskResult; /** The version on the page. */ changes: Extract<CodeChanges, { available: true }> | null; lines: LinesHere; seen: Seen; /** Each file without lines was in view. */ filesSeen: boolean; onRead: () => void; onFile: () => void;
  /** The lines that were cut off are here. */
  onWhole: (changes: CodeChanges) => void; onDone: () => Promise<void>;
}) {
  const t = useT();
  const [busy, setBusy] = useState<'' | 'take' | 'lines'>('');
  const [problem, setProblem] = useState('');
  const has = result.state === 'apart' || result.state === 'taken';
  const download = useDownload(taskFiles(projectId, task.id), task.folder?.name || task.branch || task.id, `${result.head ?? ''} ${result.state}`, has);
  const act = async (what: 'take' | 'lines', work: () => Promise<void>, words: (e: unknown) => string) => {
    if (busy) return;
    setBusy(what); setProblem('');
    try { await work(); } catch (e) { setProblem(isPausedRefusal(e) ? codePaused() : words(e)); }
    setBusy('');
  };
  const codeOf = (e: unknown) => (e as { code?: string } | null)?.code;
  const take = () => { const { head } = result; if (head) void act('take', async () => { try { await takeResult(projectId, task.id, head); } finally { await onDone(); void refreshCodeTasks(); } }, (e) => takeRefused(codeOf(e))); };
  const armed = useArmed('once', `${task.id} ${result.head ?? ''}`, take);
  // The sizes of files without lines come by themselves: they are few words, and nothing can be taken before them.
  const version = result.canTake && lines === 'all' && changes?.files.some(needsSize) ? `${task.id} ${changes.headSha}` : '';
  const sized = useRef('');
  const restRef = useRef(() => undefined as void);
  restRef.current = () => { if (changes) void act('lines', async () => onWhole(await readWhole(projectId, task.id, changes)), (e) => t(pick(NOT_WHOLE, codeOf(e)) ?? 'folders.take.unread')); };
  useEffect(() => { if (!version) sized.current = ''; if (!version || sized.current === version) return; sized.current = version; restRef.current(); }, [version]);
  if (!has) return null;
  const offered = takeable(result, changes, lines);
  const why = result.state !== 'apart' ? '' : !result.canTake ? (result.code === 'not_allowed' ? '' : takeRefused(result.code ?? undefined)) : lines === 'cut' ? t('folders.take.cut') : lines === 'none' ? t('folders.take.unread') : '';
  const unsized = result.canTake && lines === 'all' && !!changes && changes.files.some(needsSize);
  const rest = () => restRef.current();
  const ends = task.status === 'completed' || result.state !== 'apart' ? '' : t('folders.take.unfinished');
  return (
    <div data-code-result={result.state} className="code-result">
      {ends && <p data-result-unfinished="">{ends}</p>}
      {why && <p className="code-quiet">{why}</p>}
      {problem && <p role="alert" className="code-problem">{problem}</p>}
      {result.canTake && (lines === 'cut' || (unsized && !!problem)) && <button type="button" data-result-rest="" className="code-result-more" disabled={!!busy} onClick={rest}>{t(busy === 'lines' ? 'folders.take.restComing' : unsized ? 'common.tryAgain' : 'folders.take.rest')}</button>}
      {offered && (seen === 'below' || seen === 'above') && <button type="button" data-question-more="" className="code-result-more" onClick={onRead}>{t(seen === 'above' ? 'common.beginsAbove' : 'common.goesOnBelow')}</button>}
      {offered && seen === 'seen' && !filesSeen && <button type="button" data-result-files-unseen="" className="code-result-more" onClick={onFile}>{t('folders.take.unseen')}</button>}
      {download.problem && <p role="alert" className="code-problem">{download.problem}</p>}
      {download.note}
      <div>
        {download.button}
        {offered && <Button data-result-take="" className="h-auto whitespace-normal phone:min-h-touch" disabled={!!busy || seen !== 'seen' || !filesSeen} {...armed}>{t(busy === 'take' ? 'folders.take.taking' : 'folders.take.take')}</Button>}
      </div>
    </div>
  );
}
