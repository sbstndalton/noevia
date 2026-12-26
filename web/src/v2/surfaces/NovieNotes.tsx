// Her notes (`#/agents/notes` and `#/agents/notes/<id>`): list and one note, behind the same unlock as her talk.
// Held in memory only (data/novie-tab.ts); gone on lock, sign-out and account change. Read-only: never changes a note.
import { useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { ArrowLeft, Search, X } from 'lucide-react';
import { Button } from '../components/ui/button';
import { Sheet, SheetClose, SheetContent, SheetDescription, SheetTitle } from '../components/ui/sheet';
import { SessionContext } from '../data/session';
import { NOTE_KINDS, useNovieTab, type Code, type NoteDetail, type NoteKind, type NoteSummary, type NovieTab } from '../data/novie-tab';
import { useIsMobile } from '../lib/use-mobile';
import { goPath, useHashParts } from '../shell/routes';
import { SurfaceLayout } from '../shell/SurfaceLayout';
import { MarkdownPreview } from '../../shared/markdown-preview';
import { useT, type V2Key } from '../i18n';
import { formatLongDay, formatUtcDate } from '../i18n/format';
import { Locked, Unreachable } from './NovieChat';
import '../i18n/common';
import '../i18n/novie';
import './novie-notes.css';

const WHY = {
  bad_request: 'novie.why.wrong',
  door_failed: 'novie.why.wrong',
  not_found: 'novie.notes.notFound',
  already_sent: 'novie.why.wrong',
  too_large: 'novie.why.tooLarge',
  locked: 'novie.why.locked',
  touch_refused: 'novie.why.refused',
  challenge_over: 'novie.why.late',
  approval_over: 'novie.why.over',
  too_many: 'novie.why.tooMany',
  away: 'novie.why.away',
  lost: 'novie.why.lost',
  update: 'novie.why.update',
  cancelled: 'novie.why.cancelled',
  no_passkey: 'novie.why.noPasskey',
  not_now: 'novie.why.cancelled',
  full: 'novie.why.full',
  not_read: 'novie.why.notRead',
  no_older: 'novie.why.noOlder',
} satisfies Record<Code, V2Key>;

type GroupKey = NoteKind | 'none';
const GROUP_ORDER: readonly GroupKey[] = [...NOTE_KINDS, 'none'];

const KIND_GROUP_KEY = {
  project: 'novie.notes.kind.project',
  person: 'novie.notes.kind.person',
  decision: 'novie.notes.kind.decision',
  preference: 'novie.notes.kind.preference',
  system: 'novie.notes.kind.system',
  concept: 'novie.notes.kind.concept',
  source: 'novie.notes.kind.source',
  question: 'novie.notes.kind.question',
  idea: 'novie.notes.kind.idea',
  thing: 'novie.notes.kind.thing',
  lesson: 'novie.notes.kind.lesson',
  none: 'novie.notes.kind.none',
} satisfies Record<GroupKey, V2Key>;

const KIND_ONE_KEY = {
  project: 'novie.notes.kindOne.project',
  person: 'novie.notes.kindOne.person',
  decision: 'novie.notes.kindOne.decision',
  preference: 'novie.notes.kindOne.preference',
  system: 'novie.notes.kindOne.system',
  concept: 'novie.notes.kindOne.concept',
  source: 'novie.notes.kindOne.source',
  question: 'novie.notes.kindOne.question',
  idea: 'novie.notes.kindOne.idea',
  thing: 'novie.notes.kindOne.thing',
  lesson: 'novie.notes.kindOne.lesson',
  none: 'novie.notes.kindOne.none',
} satisfies Record<GroupKey, V2Key>;

type PropKey = 'noted' | 'because' | 'about' | 'source' | 'replaced';
const PROP_LABEL_KEY = {
  noted: 'novie.notes.prop.noted',
  because: 'novie.notes.prop.because',
  about: 'novie.notes.prop.about',
  source: 'novie.notes.prop.source',
  replaced: 'novie.notes.prop.replaced',
} satisfies Record<PropKey, V2Key>;

function asPropKey(key: string): PropKey | null {
  switch (key.toLowerCase()) {
    case 'noted': return 'noted';
    case 'because': return 'because';
    case 'about': return 'about';
    case 'source': return 'source';
    case 'replaced': return 'replaced';
    default: return null;
  }
}

const MONTHS: Record<string, number> = {
  jan: 0, january: 0, feb: 1, february: 1, mar: 2, march: 2, apr: 3, april: 3,
  may: 4, jun: 5, june: 5, jul: 6, july: 6, aug: 7, august: 7, sep: 8, sept: 8,
  september: 8, oct: 9, october: 9, nov: 10, november: 10, dec: 11, december: 11,
};

function parseNoteDate(raw: string, locale: string): { iso: string; label: string } | null {
  const s = raw.trim();
  let y = 0, m = -1, d = 0;
  let match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(s);
  if (match) {
    y = Number(match[1]); m = Number(match[2]) - 1; d = Number(match[3]);
  } else if ((match = /^([A-Za-z]+)\.?\s+(\d{1,2})(?:st|nd|rd|th)?,?\s+(\d{4})$/i.exec(s))) {
    m = MONTHS[match[1]!.toLowerCase()] ?? -1; d = Number(match[2]); y = Number(match[3]);
  } else if ((match = /^(\d{1,2})(?:st|nd|rd|th)?\s+([A-Za-z]+)\.?,?\s+(\d{4})$/i.exec(s))) {
    d = Number(match[1]); m = MONTHS[match[2]!.toLowerCase()] ?? -1; y = Number(match[3]);
  } else {
    return null;
  }
  if (m < 0 || m > 11 || d < 1 || d > 31 || y < 1000 || y > 9999) return null;
  const date = new Date(Date.UTC(y, m, d));
  if (date.getUTCFullYear() !== y || date.getUTCMonth() !== m || date.getUTCDate() !== d) return null;
  const iso = `${String(y).padStart(4, '0')}-${String(m + 1).padStart(2, '0')}-${String(d).padStart(2, '0')}`;
  const label = formatUtcDate(date, locale);
  return { iso, label };
}

interface NoteProp { key: string; value: string }
interface NoteListItem { lines: string[]; props: NoteProp[] }
type NoteBlock =
  | { kind: 'text'; text: string }
  | { kind: 'list'; ordered: boolean; items: NoteListItem[] };

const BULLET_RE = /^([*+-]|\d+\.)[ \t]+(.*)$/;
const INDENT_PROP_RE = /^[ \t]+([a-zA-Z][a-zA-Z0-9_-]*)::[ \t]*(.*)$/;
const FENCE_RE = /^[ \t]*(`{3,}|~{3,})/;

function parseNoteBlocks(text: string): NoteBlock[] {
  const lines = text.replace(/\r\n?/g, '\n').split('\n');
  const blocks: NoteBlock[] = [];
  let textBuf: string[] = [];
  let listBuf: { ordered: boolean; items: NoteListItem[] } | null = null;
  let fence = '';

  const flushText = () => {
    if (textBuf.length) {
      blocks.push({ kind: 'text', text: textBuf.join('\n') });
      textBuf = [];
    }
  };
  const flushList = () => {
    if (listBuf && listBuf.items.length) {
      blocks.push({ kind: 'list', ordered: listBuf.ordered, items: listBuf.items });
    }
    listBuf = null;
  };

  for (const line of lines) {
    const f = FENCE_RE.exec(line);
    if (f) {
      const marker = f[1]![0]!;
      if (!fence) {
        flushList();
        fence = marker;
      } else if (marker === fence) {
        fence = '';
      }
      textBuf.push(line);
      continue;
    }
    if (fence) {
      textBuf.push(line);
      continue;
    }
    const bullet = BULLET_RE.exec(line);
    if (bullet) {
      const ordered = /\d/.test(bullet[1]!);
      flushText();
      if (!listBuf || listBuf.ordered !== ordered) {
        flushList();
        listBuf = { ordered, items: [] };
      }
      listBuf.items.push({ lines: [bullet[2]!], props: [] });
      continue;
    }
    if (listBuf && listBuf.items.length) {
      const prop = INDENT_PROP_RE.exec(line);
      if (prop) {
        listBuf.items[listBuf.items.length - 1]!.props.push({ key: prop[1]!, value: prop[2]! });
        continue;
      }
      if (/^[ \t]+\S/.test(line)) {
        listBuf.items[listBuf.items.length - 1]!.lines.push(line.trim());
        continue;
      }
      flushList();
    }
    textBuf.push(line);
  }
  flushList();
  flushText();
  return blocks;
}

function renderTemplate(template: string, value: ReactNode): ReactNode {
  const at = template.indexOf('{value}');
  if (at === -1) return template;
  return <>{template.slice(0, at)}{value}{template.slice(at + '{value}'.length)}</>;
}

/** Distinct geometric mark per kind (shape + tone, never colour alone). */
function KindMark({ kind }: { kind: GroupKey }) {
  return (
    <svg className={`nn-mark nn-kind-${kind}`} width="11" height="11" viewBox="0 0 12 12" aria-hidden="true">
      {kind === 'project' && <rect x="1.5" y="1.5" width="9" height="9" rx="2" fill="currentColor" />}
      {kind === 'person' && <circle cx="6" cy="6" r="4.5" fill="currentColor" />}
      {kind === 'decision' && <polygon points="6,1 11,6 6,11 1,6" fill="currentColor" />}
      {kind === 'preference' && <polygon points="6,1.5 11,10 1,10" fill="currentColor" />}
      {kind === 'system' && <polygon points="3.2,1.2 8.8,1.2 11.2,6 8.8,10.8 3.2,10.8 0.8,6" fill="currentColor" />}
      {kind === 'concept' && <circle cx="6" cy="6" r="4" fill="none" stroke="currentColor" strokeWidth="2.2" />}
      {kind === 'source' && <rect x="1.5" y="2.5" width="9" height="7" rx="1" fill="none" stroke="currentColor" strokeWidth="2" />}
      {kind === 'question' && <polygon points="6,1 11,6 6,11 1,6" fill="none" stroke="currentColor" strokeWidth="2" />}
      {kind === 'idea' && <polygon points="6,0.8 7.5,4.2 11.2,4.6 8.4,7.1 9.2,10.8 6,8.8 2.8,10.8 3.6,7.1 0.8,4.6 4.5,4.2" fill="currentColor" />}
      {kind === 'thing' && <rect x="2.2" y="2.2" width="7.6" height="7.6" fill="currentColor" />}
      {kind === 'lesson' && <polygon points="1,2 11,2 6,10.5" fill="currentColor" />}
      {kind === 'none' && <circle cx="6" cy="6" r="3" fill="currentColor" />}
    </svg>
  );
}

const fold = (s: string) => s.toLowerCase().replace(/\s+/g, ' ').trim();

function changedLabel(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return '';
  return formatLongDay(d, d.getFullYear() !== new Date().getFullYear());
}

function linksLabel(count: number, t: ReturnType<typeof useT>): string {
  if (count >= 100) return t('novie.notes.links.many');
  if (count === 0) return t('novie.notes.links.zero');
  return t.plural('novie.notes.links', count);
}

export function NovieNotes({ tab: given }: { tab?: NovieTab }) {
  const t = useT();
  const user = useContext(SessionContext)?.user;
  const [state, tab] = useNovieTab(user?.id ?? '', given);
  const isMobile = useIsMobile();
  const parts = useHashParts();
  const routeNoteId = parts[0] === 'notes' && parts[1] ? parts[1] : null;
  const [query, setQuery] = useState('');
  const lastRowRef = useRef<string | null>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const wasOpenRef = useRef<string | null>(null);
  const { at, notes: ns } = state;

  // Ask again with `mark` whenever this page opens (after unlock).
  useEffect(() => {
    if (at === 'open') void tab.loadNotes();
  }, [at, tab]);

  // Keep the open note synced with the route `#/agents/notes/<id>`.
  useEffect(() => {
    if (at !== 'open') return;
    if (routeNoteId) {
      lastRowRef.current = routeNoteId;
      wasOpenRef.current = routeNoteId;
      void tab.openNote(routeNoteId);
    } else {
      tab.closeNote();
      if (wasOpenRef.current) {
        const restoreId = wasOpenRef.current;
        wasOpenRef.current = null;
        const safe = typeof CSS !== 'undefined' && typeof CSS.escape === 'function' ? CSS.escape(restoreId) : restoreId.replace(/["\\]/g, '\\$&');
        requestAnimationFrame(() => {
          const btn = listRef.current?.querySelector<HTMLButtonElement>(`[data-note-row="${safe}"]`);
          btn?.focus({ preventScroll: false });
        });
      }
    }
  }, [at, routeNoteId, tab]);

  // Clear local search text and row refs when locked or when the active account tab changes.
  useEffect(() => {
    setQuery('');
    lastRowRef.current = null;
    wasOpenRef.current = null;
  }, [tab]);
  useEffect(() => {
    if (at === 'locked') {
      setQuery('');
      lastRowRef.current = null;
      wasOpenRef.current = null;
    }
  }, [at]);

  const byId = useMemo(() => new Map(ns.notes.map((n) => [n.id, n])), [ns.notes]);

  const incomingById = useMemo(() => {
    const map = new Map<string, NoteSummary[]>();
    for (const n of ns.notes) {
      for (const targetId of n.links) {
        if (targetId === n.id || !byId.has(targetId)) continue;
        const list = map.get(targetId);
        if (list) list.push(n);
        else map.set(targetId, [n]);
      }
    }
    return map;
  }, [ns.notes, byId]);

  const needle = fold(query);
  const filtered = useMemo(() => {
    if (!needle) return ns.notes;
    return ns.notes.filter((n) => fold(n.title).includes(needle) || (n.line ? fold(n.line).includes(needle) : false));
  }, [ns.notes, needle]);

  const groups = useMemo(() => {
    const bucket = new Map<GroupKey, NoteSummary[]>();
    for (const n of filtered) {
      const k: GroupKey = n.kind ?? 'none';
      const list = bucket.get(k);
      if (list) list.push(n);
      else bucket.set(k, [n]);
    }
    return GROUP_ORDER.filter((k) => bucket.has(k)).map((k) => ({ kind: k, items: bucket.get(k)! }));
  }, [filtered]);

  const selectNote = useCallback((id: string) => {
    lastRowRef.current = id;
    goPath('agents', 'notes', id);
  }, []);

  const closeDetail = useCallback(() => {
    goPath('agents', 'notes');
  }, []);

  const activeDetail = routeNoteId && ns.openNote?.note === routeNoteId ? ns.openNote : null;
  const activeNames = useMemo(() => activeDetail?.names ?? {}, [activeDetail]);

  const resolveWikiLink = useCallback(({ target }: { target: string }) => {
    if (!target || !Object.hasOwn(activeNames, target)) return undefined;
    const id = activeNames[target];
    if (!id) return undefined;
    return () => selectNote(id);
  }, [activeNames, selectNote]);

  const selectedSummary = routeNoteId ? byId.get(routeNoteId) ?? null : null;
  const incoming = routeNoteId ? incomingById.get(routeNoteId) ?? [] : [];
  const outgoing = selectedSummary
    ? selectedSummary.links.map((id) => byId.get(id)).filter((n): n is NoteSummary => !!n && n.id !== selectedSummary.id)
    : [];

  const title = t('novie.notes.title');
  const notePaneContent = routeNoteId ? (
    <NoteBody
      summary={selectedSummary}
      detail={activeDetail}
      loading={ns.openLoading}
      error={ns.openError}
      outgoing={outgoing}
      incoming={incoming}
      byId={byId}
      resolveWikiLink={resolveWikiLink}
      onOpen={selectNote}
      onRetry={() => void tab.openNote(routeNoteId)}
      onClose={closeDetail}
      showBack={!isMobile}
    />
  ) : (
    <div className="nn-pick">
      <p>{t('novie.notes.pick')}</p>
    </div>
  );

  return (
    <SurfaceLayout bare ownHeading calm title={title}>
      <section className="nn" data-novie-notes={at} aria-label={title}>
        {isMobile ? (
          <h1 className="sr-only">{title}</h1>
        ) : (
          <header className="nn-bar">
            <Button type="button" variant="ghost" size="sm" className="nn-talk-back" onClick={() => goPath('agents')}>
              <ArrowLeft aria-hidden className="size-4" /> {t('novie.notes.backToTalk')}
            </Button>
            <h1>{title}</h1>
          </header>
        )}
        {at === 'checking' ? null
          : at === 'locked' ? <Locked state={state} tab={tab} />
          : at === 'unreachable' ? <Unreachable why={state.why ?? 'lost'} tab={tab} />
          : ns.available === false ? (
            <div className="nn-state" data-novie-notes-state="unsupported">
              <p>{t('novie.notes.notSupported')}</p>
              <Button type="button" variant="secondary" className="pointer-coarse:min-h-touch" onClick={() => goPath('agents')}>{t('novie.notes.backToTalk')}</Button>
            </div>
          ) : ns.reason === 'no_notebook' ? (
            <div className="nn-state" data-novie-notes-state="no_notebook">
              <p>{t('novie.notes.noNotebook')}</p>
            </div>
          ) : ns.reason === 'unreadable' ? (
            <div className="nn-state" data-novie-notes-state="unreadable">
              <p role="alert">{t('novie.notes.unreadable')}</p>
              <Button type="button" variant="secondary" className="pointer-coarse:min-h-touch" onClick={() => void tab.loadNotes(true)}>{t('common.tryAgain')}</Button>
            </div>
          ) : ns.error && !ns.notes.length ? (
            <div className="nn-state" data-novie-notes-state="error">
              <p role="alert">{t(WHY[ns.error])}</p>
              <Button type="button" variant="secondary" className="pointer-coarse:min-h-touch" onClick={() => void tab.loadNotes(true)}>{t('common.tryAgain')}</Button>
            </div>
          ) : (
            <div className="nn-layout" data-has-open={routeNoteId ? '' : undefined}>
              <div ref={listRef} className="nn-list-pane">
                <div className="nn-search-wrap">
                  <div className="nn-search-box">
                    <Search aria-hidden className="nn-search-icon size-4" />
                    <input
                      type="search"
                      value={query}
                      onChange={(e) => setQuery(e.target.value)}
                      placeholder={t('novie.notes.search')}
                      aria-label={t('novie.notes.search')}
                      aria-describedby="nn-search-hint"
                      data-notes-search=""
                      autoComplete="off"
                    />
                    {query && (
                      <button type="button" className="nn-clear" aria-label={t('novie.notes.clearSearch')} onClick={() => setQuery('')}>
                        <X aria-hidden className="size-4" />
                      </button>
                    )}
                  </div>
                  <p id="nn-search-hint" className="nn-hint">{t('novie.notes.searchHint')}</p>
                </div>

                {ns.loading && !ns.notes.length ? (
                  <div className="nn-state" role="status"><p>{t('novie.notes.loading')}</p></div>
                ) : (
                  <div className="nn-list-scroll">
                    <p className="nn-count" role="status" data-notes-count="" data-left-out={ns.leftOut}>
                      {ns.leftOut > 0
                        ? t.plural('novie.notes.leftOut', ns.leftOut, { shown: String(ns.notes.length) })
                        : ns.notes.length > 0
                          ? t.plural('novie.notes.count', ns.notes.length)
                          : ''}
                    </p>
                    {ns.error && (
                      <p role="alert" className="nn-inline-error">
                        {t(WHY[ns.error])}{' '}
                        <button type="button" className="nn-inline-retry" onClick={() => void tab.loadNotes()}>{t('common.tryAgain')}</button>
                      </p>
                    )}
                    {!ns.notes.length ? (
                      <p className="nn-empty" data-novie-notes-state="empty">{t('novie.notes.empty')}</p>
                    ) : !groups.length ? (
                      <p className="nn-empty" data-novie-notes-state="no-matches">{t('novie.notes.noMatches')}</p>
                    ) : (
                      groups.map(({ kind, items }) => (
                        <section key={kind} className="nn-group" aria-labelledby={`nn-g-${kind}`} data-note-group={kind}>
                          <h2 id={`nn-g-${kind}`} className="nn-group-head">
                            <KindMark kind={kind} />
                            <span>{t(KIND_GROUP_KEY[kind])}</span>
                            <span className="nn-group-num">{items.length}</span>
                          </h2>
                          <ul className="nn-rows">
                            {items.map((n) => {
                              const date = changedLabel(n.changed);
                              const links = linksLabel(n.links.length, t);
                              return (
                                <li key={n.id}>
                                  <button
                                    type="button"
                                    className={`nn-row${n.replaced_by ? ' nn-row-replaced' : ''}`}
                                    data-note-row={n.id}
                                    data-replaced={n.replaced_by ? '' : undefined}
                                    aria-current={routeNoteId === n.id ? 'true' : undefined}
                                    onClick={() => selectNote(n.id)}
                                  >
                                    <span dir="auto" className="nn-row-title">{n.title}</span>
                                    {n.line && <span dir="auto" className="nn-row-line">{n.line}</span>}
                                    <span className="nn-row-meta">
                                      {date && <span>{date}</span>}
                                      <span>{links}</span>
                                      {n.replaced_by && <span className="nn-tag-replaced">{t('novie.notes.replaced')}</span>}
                                    </span>
                                  </button>
                                </li>
                              );
                            })}
                          </ul>
                        </section>
                      ))
                    )}
                  </div>
                )}
              </div>

              {!isMobile && (
                <aside className="nn-detail-pane" aria-label={selectedSummary?.title ?? title}>
                  {notePaneContent}
                </aside>
              )}

              {isMobile && (
                <Sheet open={!!routeNoteId} onOpenChange={(open) => { if (!open) closeDetail(); }}>
                  <SheetContent side="right" close={false} className="nn-sheet">
                    <SheetTitle className="sr-only">{ns.openNote?.title ?? selectedSummary?.title ?? title}</SheetTitle>
                    <SheetDescription>{t('novie.notes.title')}</SheetDescription>
                    <div className="nn-sheet-bar z-sticky">
                      <SheetClose asChild>
                        <Button type="button" variant="ghost" size="sm" className="nn-sheet-back pointer-coarse:min-h-touch" aria-label={t('novie.notes.back')}>
                          <ArrowLeft aria-hidden className="size-4" /> {t('novie.notes.back')}
                        </Button>
                      </SheetClose>
                    </div>
                    {notePaneContent}
                  </SheetContent>
                </Sheet>
              )}
            </div>
          )}
      </section>
    </SurfaceLayout>
  );
}

function NoteBody({
  summary,
  detail,
  loading,
  error,
  outgoing,
  incoming,
  byId,
  resolveWikiLink,
  onOpen,
  onRetry,
  onClose,
  showBack,
}: {
  summary: NoteSummary | null;
  detail: NoteDetail | null;
  loading: boolean;
  error: Code | null;
  outgoing: NoteSummary[];
  incoming: NoteSummary[];
  byId: Map<string, NoteSummary>;
  resolveWikiLink: (link: { target: string; heading: string | null; alias: string | null }) => (() => void) | undefined;
  onOpen: (id: string) => void;
  onRetry: () => void;
  onClose: () => void;
  showBack: boolean;
}) {
  const t = useT();
  const kind: GroupKey = summary?.kind ?? 'none';
  const replacer = summary?.replaced_by ? byId.get(summary.replaced_by) ?? null : null;
  const heading = detail?.title ?? summary?.title ?? '';
  const date = summary ? changedLabel(summary.changed) : '';
  const linkText = summary ? linksLabel(summary.links.length, t) : '';

  return (
    <article className="nn-note" data-note-detail={detail?.note ?? summary?.id ?? ''}>
      {showBack && (
        <div className="nn-note-top">
          <Button type="button" variant="ghost" size="sm" className="nn-note-close" onClick={onClose}>
            <ArrowLeft aria-hidden className="size-4" /> {t('novie.notes.back')}
          </Button>
        </div>
      )}
      {heading && (
        <header className="nn-note-head">
          <p className="nn-note-kind">
            <KindMark kind={kind} />
            <span>{t(KIND_ONE_KEY[kind])}</span>
          </p>
          <h2 dir="auto">{heading}</h2>
          {(date || linkText) && (
            <p className="nn-note-meta">
              {date && <span>{t('novie.notes.changed', { date })}</span>}
              {linkText && <span>{linkText}</span>}
            </p>
          )}
        </header>
      )}

      {summary?.replaced_by && (
        <p className="nn-replaced-banner" data-note-replaced-by={summary.replaced_by}>
          {replacer ? (
            <button type="button" className="nn-link-inline" onClick={() => onOpen(replacer.id)}>
              {t('novie.notes.replacedBy', { title: replacer.title })}
            </button>
          ) : (
            t('novie.notes.replacedByOther')
          )}
        </p>
      )}

      {loading && !detail ? (
        <p role="status" className="nn-note-status">{t('novie.notes.loadingOne')}</p>
      ) : error ? (
        <div className="nn-note-status" role="alert" data-note-error={error}>
          <p>{t(WHY[error])}</p>
          {error !== 'not_found' && (
            <Button type="button" variant="secondary" className="pointer-coarse:min-h-touch" onClick={onRetry}>{t('common.tryAgain')}</Button>
          )}
        </div>
      ) : detail ? (
        <div className="nn-note-body" dir="auto" data-note-text="">
          <NoteText text={detail.text} names={detail.names} resolveWikiLink={resolveWikiLink} />
          {detail.cut && <p className="nn-note-cut" data-note-cut="">{t('novie.notes.cut')}</p>}
        </div>
      ) : null}

      {summary && !error && (
        <div className="nn-links">
          <section className="nn-link-group" aria-label={t('novie.notes.linksTo')}>
            <h3>{t('novie.notes.linksTo')}</h3>
            {outgoing.length > 0 ? (
              <div className="nn-link-chips">
                {outgoing.map((n) => (
                  <button key={n.id} type="button" className="nn-chip" data-note-link-out={n.id} onClick={() => onOpen(n.id)}>
                    <KindMark kind={n.kind ?? 'none'} />
                    <span dir="auto">{n.title}</span>
                  </button>
                ))}
                {summary.links.length >= 100 && <span className="nn-note-meta">{t('novie.notes.links.many')}</span>}
              </div>
            ) : (
              <p className="nn-link-none">{t('novie.notes.noLinksOut')}</p>
            )}
          </section>

          <section className="nn-link-group" aria-label={t('novie.notes.linkedFrom')}>
            <h3>{t('novie.notes.linkedFrom')}</h3>
            {incoming.length > 0 ? (
              <div className="nn-link-chips">
                {incoming.map((n) => (
                  <button key={n.id} type="button" className="nn-chip" data-note-link-in={n.id} onClick={() => onOpen(n.id)}>
                    <KindMark kind={n.kind ?? 'none'} />
                    <span dir="auto">{n.title}</span>
                  </button>
                ))}
              </div>
            ) : (
              <p className="nn-link-none">{t('novie.notes.noLinksIn')}</p>
            )}
          </section>
        </div>
      )}
    </article>
  );
}

function NoteText({
  text,
  names,
  resolveWikiLink,
}: {
  text: string;
  names: Record<string, string>;
  resolveWikiLink: (link: { target: string; heading: string | null; alias: string | null }) => (() => void) | undefined;
}) {
  const t = useT();
  const blocks = useMemo(() => parseNoteBlocks(text), [text]);
  const renderValue = (raw: string): ReactNode => {
    const trimmed = raw.trim();
    const wiki = /^\[\[([^\]|#]+)\]\]$/.exec(trimmed);
    if (wiki) {
      const target = wiki[1]!.trim();
      if (!Object.hasOwn(names, target)) {
        const parsed = parseNoteDate(target, t.locale);
        if (parsed) return <time dateTime={parsed.iso}>{parsed.label}</time>;
      }
    } else {
      const parsed = parseNoteDate(trimmed, t.locale);
      if (parsed) return <time dateTime={parsed.iso}>{parsed.label}</time>;
    }
    return (
      <MarkdownPreview
        text={raw}
        inlineImages={false}
        autolink={false}
        strikethrough
        wikiLinkPlain
        wikiLink={resolveWikiLink}
      />
    );
  };

  return (
    <>
      {blocks.map((block, bi) => {
        if (block.kind === 'text') {
          if (!block.text.trim()) return null;
          return (
            <MarkdownPreview
              key={bi}
              text={block.text}
              inlineImages={false}
              autolink={false}
              strikethrough
              wikiLinkPlain
              wikiLink={resolveWikiLink}
            />
          );
        }
        const Tag = block.ordered ? 'ol' : 'ul';
        return (
          <Tag key={bi} className="nn-note-list">
            {block.items.map((item, ii) => (
              <li key={ii} className="nn-note-item">
                <MarkdownPreview
                  text={item.lines.join('\n')}
                  inlineImages={false}
                  autolink={false}
                  strikethrough
                  wikiLinkPlain
                  wikiLink={resolveWikiLink}
                />
                {item.props.length > 0 && (
                  <div className="nn-note-props">
                    {item.props.map((prop, pi) => {
                      const pk = asPropKey(prop.key);
                      if (pk) {
                        return (
                          <p key={pi} className="nn-note-prop" data-note-prop={pk}>
                            {renderTemplate(t(PROP_LABEL_KEY[pk]), renderValue(prop.value))}
                          </p>
                        );
                      }
                      return (
                        <p key={pi} className="nn-note-prop nn-note-prop-raw" data-note-prop-raw={prop.key}>
                          {`${prop.key}:: `}
                          <MarkdownPreview
                            text={prop.value}
                            inlineImages={false}
                            autolink={false}
                            strikethrough
                            wikiLinkPlain
                            wikiLink={resolveWikiLink}
                          />
                        </p>
                      );
                    })}
                  </div>
                )}
              </li>
            ))}
          </Tag>
        );
      })}
    </>
  );
}
