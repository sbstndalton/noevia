import { useState } from 'react';
import { Download } from 'lucide-react';
import { fetchResultFiles, takeResult, type CodeTask } from '../../shared/code/api';
import { Button } from '../components/ui/button';
import { useArmed } from '../components/use-armed';
import { refreshCodeTasks } from '../data/code-tasks';
import { isPausedRefusal, codePaused } from '../lib/code-tab-model';
import { takeRefused, type TaskResult } from '../lib/code-result';
import { saveBlob } from '../lib/download';
import '../i18n/common';
import '../i18n/folders';
import { useT } from '../i18n';
import type { LinesHere } from './CodeAction';

const said = (e: unknown): string => (isPausedRefusal(e) ? codePaused() : takeRefused((e as { code?: string } | null)?.code));

/** What he can do with a finished task's work: have the files, and take it into the folder, so that the next task starts with it. Taking it is for the one version whose
 *  lines he has before him: it is asleep until their end was in view (components/use-seen.ts), names that version, and a press counts only on a button that stood still. */
export function CodeResult({ task, projectId, result, head, lines, seen, onRead, onDone }: {
  task: CodeTask; projectId: string | null; result: TaskResult; /** The version on the page. */ head: string | null; lines: LinesHere; seen: 'unknown' | 'below' | 'seen'; onRead: () => void; onDone: () => Promise<void>;
}) {
  const t = useT();
  const [busy, setBusy] = useState<'' | 'take' | 'files'>('');
  const [problem, setProblem] = useState('');
  const act = async (what: 'take' | 'files', work: () => Promise<void>) => {
    if (busy) return;
    setBusy(what); setProblem('');
    try { await work(); } catch (e) { setProblem(what === 'files' && !(e as { code?: string }).code ? t('folders.take.noFiles') : said(e)); }
    setBusy('');
  };
  const take = () => { if (head) void act('take', async () => { try { await takeResult(projectId, task.id, head); } finally { await onDone(); void refreshCodeTasks(); } }); };
  const armed = useArmed('once', `${task.id} ${head ?? ''}`, take);
  if (result.state === 'none' || result.state === 'unknown') return null;
  const offered = result.canTake && !!head && lines === 'all';
  const why = result.state !== 'apart' ? '' : !result.canTake ? takeRefused(result.code ?? undefined) : lines === 'cut' ? t('folders.take.cut') : lines === 'none' ? t('folders.take.unread') : '';
  return (
    <div data-code-result={result.state} className="code-result">
      {why && <p className="code-quiet">{why}</p>}
      {problem && <p role="alert" className="code-problem">{problem}</p>}
      {offered && seen === 'below' && <button type="button" data-question-more="" className="code-result-more" onClick={onRead}>{t('common.goesOnBelow')}</button>}
      <div>
        <Button variant="secondary" data-result-files="" className="phone:min-h-touch" disabled={!!busy} onClick={() => void act('files', async () => saveBlob(await fetchResultFiles(projectId, task.id), `${task.folder?.name || task.branch || task.id}.zip`.replace(/[\\/:]/g, '-')))}><Download aria-hidden />{t(busy === 'files' ? 'folders.take.loading' : 'folders.take.files')}</Button>
        {offered && <Button data-result-take="" className="h-auto whitespace-normal phone:min-h-touch" disabled={!!busy || seen !== 'seen'} {...armed}>{t(busy === 'take' ? 'folders.take.taking' : 'folders.take.take')}</Button>}
      </div>
    </div>
  );
}
