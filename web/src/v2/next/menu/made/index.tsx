// What she made page for the next front end: honest notice for Novie's files (plus optional NovieMade cards when supplied) and a separate section for the old agents' outputs.
import { useEffect, useRef, useState } from 'react';
import { ArrowUpRight, Download, FilePlus2 } from 'lucide-react';
import { relativeTime } from '../../../../shared/spaces-format';
import { useOptionalActiveTasks } from '../../../data/active-tasks';
import { useAgentsAvailable, useAgentsProbeError, useAgentsProbeSettled } from '../../../data/agents-availability';
import { useMakeOutputs, useMakeSpaces } from '../../../data/make-data';
import type { Made, NovieMadeStore } from '../../../data/novie-made';
import { useSession } from '../../../data/session';
import { formatOutputMarkdown, outputDownloadName, type MakeOutputItem } from '../../../lib/make-model';
import { useNavFacts } from '../../../shell/nav-facts';
import { go, goPath } from '../../../shell/routes';
import { SurfaceLayout } from '../../../shell/SurfaceLayout';
import { NovieMadeCards, NovieMadeOpen } from '../../../surfaces/NovieMade';
import { activeLocale, useT } from '../../../i18n';
import '../../../i18n/common';
import '../../../i18n/shell';
import '../../../i18n/nextMenu';

function downloadMarkdown(title: string, markdown: string): void {
  if (typeof document === 'undefined' || typeof URL === 'undefined') return;
  const blob = new Blob([markdown], { type: 'text/markdown;charset=utf-8' });
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = outputDownloadName(title);
  document.body.appendChild(a);
  a.click();
  a.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 30_000);
}

/** Optional `novieFiles` + `madeStore` let a caller show Novie's own files using NovieMadeCards / NovieMadeOpen verbatim. */
export function NextMadePage({
  novieFiles,
  madeStore,
}: {
  novieFiles?: Made[];
  madeStore?: NovieMadeStore;
}) {
  const t = useT();
  const locale = activeLocale();
  const facts = useNavFacts();
  const { user } = useSession();
  const userId = user?.id ?? '';
  const agentsAvailable = useAgentsAvailable();
  const agentsSettled = useAgentsProbeSettled();
  const agentsProbeError = useAgentsProbeError();
  const active = useOptionalActiveTasks();
  const sandboxTasks = active?.tasks ?? [];
  const sandboxError = Boolean(active?.error);

  const [selectedSpaceId, setSelectedSpaceId] = useState('');
  const spacesState = useMakeSpaces(Boolean(facts.spacesAvailable), selectedSpaceId, userId);
  const outputsState = useMakeOutputs(agentsAvailable, userId);

  const [savingOutputId, setSavingOutputId] = useState<string | null>(null);
  const [savedOutputIds, setSavedOutputIds] = useState<Record<string, { spaceId: string; pageId: string }>>({});
  const [saveError, setSaveError] = useState<string | null>(null);
  const userEpochRef = useRef(0);

  useEffect(() => {
    if (spacesState.spaces.length === 0) {
      setSelectedSpaceId('');
      return;
    }
    if (!selectedSpaceId || !spacesState.spaces.some((s) => s.id === selectedSpaceId)) {
      setSelectedSpaceId(spacesState.spaces[0]!.id);
    }
  }, [spacesState.spaces, selectedSpaceId]);

  useEffect(() => {
    userEpochRef.current += 1;
    setSelectedSpaceId('');
    setSavingOutputId(null);
    setSavedOutputIds({});
    setSaveError(null);
  }, [userId]);

  useEffect(() => () => {
    userEpochRef.current += 1;
  }, []);

  const handleSaveOutputToSpace = async (output: MakeOutputItem) => {
    if (!selectedSpaceId || savingOutputId) return;
    const epoch = userEpochRef.current;
    setSavingOutputId(output.id);
    setSaveError(null);
    try {
      const created = await spacesState.createNewPage(selectedSpaceId, output.title, formatOutputMarkdown(output));
      if (epoch !== userEpochRef.current) return;
      setSavedOutputIds((prev) => ({ ...prev, [output.id]: { spaceId: created.spaceId, pageId: created.id } }));
    } catch {
      if (epoch === userEpochRef.current) setSaveError(t('shell.make.pageCreateError'));
    } finally {
      if (epoch === userEpochRef.current) setSavingOutputId(null);
    }
  };

  const agentsFailed = !agentsAvailable && agentsProbeError.failed;
  const agentsLoading = !agentsAvailable && !agentsFailed && !agentsSettled;
  const agentsOff = !agentsAvailable && !agentsFailed && agentsSettled || (!outputsState.loading && !outputsState.allowed && agentsAvailable);
  const outputs = outputsState.outputs;

  return (
    <SurfaceLayout title={t('nextMenu.made.title')} ownHeading>
      <div className="nx-page" data-next-page="made">
        <h1 className="nx-title">{t('nextMenu.made.title')}</h1>

        <div className="nx-not-yet" data-next-made-not-yet="">
          <p className="m-0">{t('nextMenu.made.notYet')}</p>
          <div className="nx-actions">
            <a
              href="#/agents"
              className="nx-btn"
              data-next-made-open-chat=""
              onClick={(e) => {
                if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
                e.preventDefault();
                go('agents');
              }}
            >
              {t('nextMenu.made.openChat')}
            </a>
          </div>
        </div>

        {novieFiles && novieFiles.length > 0 && madeStore && (
          <section data-next-made-novie="">
            <NovieMadeCards made={novieFiles} store={madeStore} />
            <NovieMadeOpen store={madeStore} />
          </section>
        )}

        <section aria-label={t('nextMenu.made.oldAgentsTitle')} data-next-made-old-agents="">
          <h2 className="nx-heading">{t('nextMenu.made.oldAgentsTitle')}</h2>

          {facts.spacesAvailable && spacesState.spaces.length > 1 && (
            <div className="nx-actions">
              <select
                data-next-made-space-select=""
                aria-label={t('shell.make.spacePickerLabel')}
                className="nx-chip"
                value={selectedSpaceId}
                onChange={(e) => setSelectedSpaceId(e.target.value)}
              >
                {spacesState.spaces.map((sp) => (
                  <option key={sp.id} value={sp.id}>{sp.name}</option>
                ))}
              </select>
            </div>
          )}

          {saveError && (
            <div className="nx-unknown" role="alert" data-next-made-save-error="">
              <p className="m-0">{saveError}</p>
            </div>
          )}

          {sandboxError && (
            <div className="nx-unknown" role="alert" data-next-made-sandbox-error="">
              <p className="m-0">{t('nextMenu.made.unknown')}</p>
            </div>
          )}

          {sandboxTasks.length > 0 && (
            <div className="nx-group" data-next-made-sandbox="">
              {sandboxTasks.map((task) => {
                const stateMark = task.status === 'waiting_approval'
                  ? 'needs'
                  : task.status === 'running'
                    ? 'working'
                    : task.status === 'queued'
                      ? 'waiting'
                      : undefined;
                const statusText = task.status === 'waiting_approval'
                  ? t('shell.make.sandboxWaiting')
                  : task.status === 'running'
                    ? t('shell.make.sandboxRunning')
                    : t('shell.make.sandboxQueued');
                const meta = [task.projectName, statusText].filter(Boolean).join(' · ');
                return (
                  <div key={task.id} data-next-made-sandbox-row={task.id}>
                    <div className="nx-row">
                      <span className="nx-mark" data-state={stateMark} aria-hidden />
                      <span className="nx-row-title">{task.title || task.projectName || t('shell.make.sandboxTitle')}</span>
                      <span className="nx-row-meta">{meta}</span>
                    </div>
                    {task.projectId && (
                      <div className="nx-row-acts">
                        <a
                          href={`#/projects/${encodeURIComponent(task.projectId)}`}
                          className="nx-chip"
                          onClick={(e) => {
                            if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
                            e.preventDefault();
                            goPath('projects', task.projectId);
                          }}
                        >
                          <span>{t('shell.make.openSandbox')}</span>
                          <ArrowUpRight className="size-4" aria-hidden />
                        </a>
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          )}

          {agentsFailed && (
            <div className="nx-unknown" role="alert" data-next-made="error">
              <p className="nx-row-title">{t('nextMenu.made.unknown')}</p>
              <div className="nx-actions">
                <button
                  type="button"
                  className="nx-btn"
                  data-next-made-retry=""
                  onClick={agentsProbeError.retry}
                >
                  {t('nextMenu.made.retry')}
                </button>
              </div>
            </div>
          )}

          {agentsOff && (
            <p className="nx-not-yet" data-next-made="unavailable">
              {t('nextMenu.made.unavailable')}
            </p>
          )}

          {(agentsLoading || (!agentsOff && !agentsFailed && outputsState.loading)) && (
            <p className="nx-empty" role="status" data-next-made="loading">
              {t('nextMenu.made.loading')}
            </p>
          )}

          {!agentsOff && !agentsFailed && !outputsState.loading && outputsState.error && (
            <div className="nx-unknown" role="alert" data-next-made="error">
              <p className="nx-row-title">{t('nextMenu.made.unknown')}</p>
              <div className="nx-actions">
                <button
                  type="button"
                  className="nx-btn"
                  data-next-made-retry=""
                  onClick={() => void outputsState.reload()}
                >
                  {t('nextMenu.made.retry')}
                </button>
              </div>
            </div>
          )}

          {!agentsOff && !agentsFailed && !agentsLoading && !outputsState.loading && !outputsState.error && outputs.length === 0 && sandboxTasks.length === 0 && !sandboxError && (
            <p className="nx-empty" data-next-made="empty">
              {t('nextMenu.made.empty')}
            </p>
          )}

          {!agentsOff && !agentsFailed && !agentsLoading && !outputsState.loading && !outputsState.error && outputs.length > 0 && (
            <div className="flex flex-col gap-2" data-next-made-outputs="">
              {outputs.map((out) => (
                <article key={out.id} className="nx-card" data-next-made-output={out.id}>
                  <div className="nx-row-title">{out.title}</div>
                  {out.createdAt > 0 && (
                    <div className="nx-row-meta">{relativeTime(out.createdAt, locale)}</div>
                  )}
                  {out.points.length > 0 ? (
                    <ul className="nx-prose list-disc pl-5 m-0 mt-2">
                      {out.points.slice(0, 2).map((pt, i) => (
                        <li key={`${i}-${pt}`}>{pt}</li>
                      ))}
                    </ul>
                  ) : out.body ? (
                    <p className="nx-prose m-0 mt-2">{out.body}</p>
                  ) : null}
                  <div className="nx-actions">
                    {out.runId && (
                      <a
                        href={`#/agents/tasks/${encodeURIComponent(out.runId)}`}
                        className="nx-chip"
                        data-next-made-inspect={out.id}
                        onClick={(e) => {
                          if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
                          e.preventDefault();
                          goPath('agents', 'tasks', out.runId!);
                        }}
                      >
                        <span>{t('shell.make.inspectOutput')}</span>
                        <ArrowUpRight className="size-4" aria-hidden />
                      </a>
                    )}
                    <button
                      type="button"
                      className="nx-chip"
                      data-next-made-download={out.id}
                      onClick={() => downloadMarkdown(out.title, formatOutputMarkdown(out))}
                    >
                      <Download className="size-4" aria-hidden />
                      <span>{t('shell.make.downloadOutput')}</span>
                    </button>
                    {facts.spacesAvailable && selectedSpaceId && (
                      <button
                        type="button"
                        className="nx-chip"
                        data-next-made-save={out.id}
                        disabled={savingOutputId !== null}
                        onClick={() => void handleSaveOutputToSpace(out)}
                      >
                        <FilePlus2 className="size-4" aria-hidden />
                        <span>{savedOutputIds[out.id] ? t('shell.make.savedToSpace') : t('shell.make.saveToSpace')}</span>
                      </button>
                    )}
                  </div>
                </article>
              ))}
            </div>
          )}
        </section>
      </div>
    </SurfaceLayout>
  );
}
