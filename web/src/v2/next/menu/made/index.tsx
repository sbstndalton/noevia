// Make separates his agent outputs from files Novie shared. The shelf never reads private media.
import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { ArrowUpRight, Download, FilePlus2 } from 'lucide-react';
import { relativeTime } from '../../../../shared/spaces-format';
import { useAgentsAvailable, useAgentsProbeError, useAgentsProbeSettled } from '../../../data/agents-availability';
import { useMakeOutputs, useMakeSpaces } from '../../../data/make-data';
import { herIsHeld, useHer } from '../../../data/novie-mood';
import { novieTabOf } from '../../../data/novie-tab';
import { useSession } from '../../../data/session';
import { formatOutputMarkdown, outputDownloadName, type MakeOutputItem } from '../../../lib/make-model';
import { useNavFacts } from '../../../shell/nav-facts';
import { useNovieHome } from '../../../shell/novie-home';
import { goPath, useHashParts } from '../../../shell/routes';
import { HerFoot } from '../../chat/HerFoot';
import { SurfaceLayout } from '../../../shell/SurfaceLayout';
import { activeLocale, useT } from '../../../i18n';
import '../../../i18n/common';
import '../../../i18n/shell';
import '../../../i18n/nextMenu';
import '../../../i18n/next';
import '../menu.css';
import '../../alive/drop-menu.css';
import { EmptyHonest } from '../EmptyHonest';
import { AllSheMade } from './AllSheMade';
import './made.css';

const OUTPUTS_LIMIT = 24;

function HerShelfContent() {
  const t = useT();
  return (
    <section className="nxm-shelf" data-make-shelf="" data-her-shelf="" aria-labelledby="make-shelf">
      <h3 className="nx-row-title nxm-shelf-title" id="make-shelf">{t('next.make.shelf')}</h3>
      <p className="nx-row-meta nxm-shelf-empty">{t('next.make.shelfEmpty')}</p>
      <p className="nxm-shelf-note">{t('next.make.shelfNote')}</p>
    </section>
  );
}

function HerShelfHeldGate({ userId }: { userId: string }) {
  const tab = novieTabOf(userId);
  const state = useSyncExternalStore(tab.subscribe, tab.snapshot, tab.snapshot);
  const doing = tab.doing();
  if (state.at === 'locked' || state.at === 'unreachable') return null;
  if (state.at === 'open') {
    if (state.mood === 'asleep' || state.mood === 'away' || state.live?.asleepUntil) return null;
    if (doing?.kind === 'own' || doing?.kind === 'night') return null;
  }
  return <HerShelfContent />;
}

/** Calm Her shelf (HER-SHELF.md): separate from tasks, zero counts/badges/reminders/ranking.
 *  Strictly hidden (renders NOTHING!) when Novie is locked, sleeping, or in a private round. */
function HerShelf({ userId }: { userId: string }) {
  const her = useHer();
  if (her.at !== 'open' || her.mood !== 'awake' || her.asleepOver) return null;
  if (userId && herIsHeld()) return <HerShelfHeldGate userId={userId} />;
  return <HerShelfContent />;
}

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

export function NextMadePage() {
  const t = useT();
  const locale = activeLocale();
  const facts = useNavFacts(), hers = useNovieHome().on;
  const { user } = useSession();
  const userId = user?.id ?? '';
  const agentsAvailable = useAgentsAvailable();
  const agentsSettled = useAgentsProbeSettled();
  const agentsProbeError = useAgentsProbeError();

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
  const agentsOff = (!agentsAvailable && !agentsFailed && agentsSettled) || (!outputsState.loading && !outputsState.allowed && agentsAvailable);
  const outputs = outputsState.outputs;
  const selected = useHashParts()[2];
  useEffect(() => {
    if (!selected || !outputs.length) return;
    const match = [...document.querySelectorAll<HTMLElement>('[data-next-made-output]')].find((el) => el.dataset.nextMadeOutput === selected);
    match?.focus();
  }, [selected, outputs]);
  // An empty list is meaningful only after the agent backend has answered.
  const nothing = !agentsOff && !agentsFailed && !agentsLoading && !outputsState.loading && !outputsState.error && outputs.length === 0;

  return (
    <SurfaceLayout bare runs title={t('next.bar.made')}>
      <div className="nx-scroll run-scroll" data-sky-scroll=""><div data-sky-stage="" aria-hidden="true" />
      <div className="nx-page" data-next-page="made">
        <h1 className="nx-title">{t('next.bar.made')}</h1>
        <section data-make-owner="his" aria-labelledby="make-his">
          <h2 className="nx-heading" id="make-his">{t('next.make.his')}</h2>
          {nothing && <p className="nx-row-meta" data-make-empty="his">{t('next.make.hisEmpty')}</p>}
          {!nothing && <section aria-label={t('nextMenu.made.oldAgentsTitle')} data-next-made-old-agents="">
            <p className="nx-row-meta">{t('nextMenu.made.oldAgentsTitle')}</p>

            {facts.spacesAvailable && spacesState.error && (
              <div className="nx-unknown" role="alert" data-next-made-spaces-error="">
                <p className="nx-row-title m-0">{t('nextMenu.made.spacesFailed')}</p>
                <div className="nx-actions">
                  <button
                    type="button"
                    className="nx-btn"
                    data-next-made-spaces-retry=""
                    onClick={() => void spacesState.reload()}
                  >
                    {t('nextMenu.made.retry')}
                  </button>
                </div>
              </div>
            )}

            {outputs.length > 0 && facts.spacesAvailable && spacesState.spaces.length > 1 && (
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

            {agentsFailed && (
              <EmptyHonest
                kind="unreachable"
                surface="made-old-agents"
                role="alert"
                rootProps={{ 'data-next-made': 'error' }}
                message={t('nextMenu.made.unknown')}
                action={(
                  <button
                    type="button"
                    className="nx-btn"
                    data-next-made-retry=""
                    onClick={agentsProbeError.retry}
                  >
                    {t('nextMenu.made.retry')}
                  </button>
                )}
              />
            )}

            {agentsOff && (
              <EmptyHonest
                kind="unreachable"
                surface="made-old-agents"
                rootProps={{ 'data-next-made': 'unavailable' }}
                message={t('nextMenu.made.unavailable')}
              />
            )}

            {(agentsLoading || (!agentsOff && !agentsFailed && outputsState.loading)) && (
              <p className="nx-empty" role="status" data-next-made="loading">
                {t('nextMenu.made.loading')}
              </p>
            )}

            {!agentsOff && !agentsFailed && !outputsState.loading && outputsState.error && (
              <EmptyHonest
                kind="unreachable"
                surface="made-old-agents"
                role="alert"
                rootProps={{ 'data-next-made': 'error' }}
                message={t('nextMenu.made.unknown')}
                action={(
                  <button
                    type="button"
                    className="nx-btn"
                    data-next-made-retry=""
                    onClick={() => void outputsState.reload()}
                  >
                    {t('nextMenu.made.retry')}
                  </button>
                )}
              />
            )}

            {!agentsOff && !agentsFailed && !agentsLoading && !outputsState.loading && !outputsState.error && outputs.length > 0 && (
              <>
                <div className="nxm-grid" data-next-made-outputs="">
                  {outputs.map((out) => {
                    const saved = savedOutputIds[out.id];
                    return (
                      <article tabIndex={-1} key={out.id} className="nx-card nxm-pic" data-next-made-output={out.id}>
                        <b className="nx-row-title">{out.title}</b>
                        {out.createdAt > 0 && (
                          <small className="nx-row-meta">{relativeTime(out.createdAt, locale)}</small>
                        )}
                        {out.points.length > 0 ? (
                          <ul className="nx-prose list-disc pl-5 m-0 mt-1">
                            {out.points.slice(0, 2).map((pt, i) => (
                              <li key={`${i}-${pt}`}>{pt}</li>
                            ))}
                          </ul>
                        ) : out.body ? (
                          <p className="nx-prose line-clamp-3 m-0 mt-1">{out.body}</p>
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
                          {saved ? (
                            <a
                              href={`#/spaces/${encodeURIComponent(saved.spaceId)}/${encodeURIComponent(saved.pageId)}`}
                              className="nx-chip"
                              data-next-made-open-space={out.id}
                              onClick={(e) => {
                                if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
                                e.preventDefault();
                                goPath('spaces', saved.spaceId, saved.pageId);
                              }}
                            >
                              <span>{t('nextMenu.made.openInSpace')}</span>
                              <ArrowUpRight className="size-4" aria-hidden />
                            </a>
                          ) : facts.spacesAvailable && selectedSpaceId ? (
                            <button
                              type="button"
                              className="nx-chip"
                              data-next-made-save={out.id}
                              disabled={savingOutputId !== null}
                              onClick={() => void handleSaveOutputToSpace(out)}
                            >
                              <FilePlus2 className="size-4" aria-hidden />
                              <span>{t('shell.make.saveToSpace')}</span>
                            </button>
                          ) : null}
                        </div>
                      </article>
                    );
                  })}
                </div>
                {outputs.length >= OUTPUTS_LIMIT && (
                  <p className="nx-empty" data-next-made-limit="">
                    {t('nextMenu.made.onlyNewest')}
                  </p>
                )}
              </>
            )}
          </section>}
        </section>

        {hers && (
          <section data-make-owner="hers" aria-labelledby="make-hers">
            <h2 className="nx-heading" id="make-hers">{t('next.make.hers')}</h2>
            <AllSheMade userId={userId} />
            <HerShelf userId={userId} />
          </section>
        )}
      </div></div>
      <HerFoot runs />
    </SurfaceLayout>
  );
}
