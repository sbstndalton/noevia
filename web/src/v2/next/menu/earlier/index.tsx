// Earlier page for the next front end: today's model chats (with tags, search, archive and row actions) and an honest notice about Novie's older talks.
import { useEffect, useRef, useState } from 'react';
import {
  Archive,
  ArchiveRestore,
  ArrowLeft,
  ChevronRight,
  Code2,
  Download,
  FolderInput,
  Hash,
  MoreHorizontal,
  Pencil,
  Pin,
  PinOff,
  Trash2,
} from 'lucide-react';
import { searchChatText } from '../../../../shared/api';
import { archivePatch, restorePatch } from '../../../../shared/chat-archive';
import { downloadChatExport } from '../../../../shared/chat-export';
import { chatMoveTargets } from '../../../../shared/chat-move';
import { hasTag, tagTree, type TagNode } from '../../../../shared/chat-organise';
import { WIRE_CODE_TASK_MODE } from '../../../../shared/legacy-wire-names';
import { parseSidebarQuery } from '../../../../shared/sidebar-search';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '../../../components/ui/alert-dialog';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '../../../components/ui/dropdown-menu';
import { FILTER_TAG_EVENT } from '../../../components/ChatLinks';
import { clearGeneratedTitle } from '../../../data/chat-streams';
import { useFeature } from '../../../data/features';
import { shortAge, useWorkspace, type ChatRow } from '../../../data/workspace';
import type { Project } from '../../../../shared/types';
import { ARCHIVED_EVENT, takeArchivedRequest, takeTagRequest } from '../../../lib/entry-routes';
import { plainError } from '../../../lib/errors';
import { currentRoute, go } from '../../../shell/routes';
import { SurfaceLayout } from '../../../shell/SurfaceLayout';
import { useT } from '../../../i18n';
import '../../../i18n/common';
import '../../../i18n/shell';
import '../../../i18n/nextMenu';
import '../menu.css';
import '../../alive/drop-menu.css';
import { EmptyHonest } from '../EmptyHonest';

function ChatActionsMenu({
  chat,
  projects,
  onPin,
  onRename,
  onMove,
  onExport,
  onArchive,
  onDelete,
}: {
  chat: ChatRow;
  projects: readonly Project[];
  onPin: () => void;
  onRename: () => void;
  onMove: (projectId: string | null) => void;
  onExport: () => void;
  onArchive: () => void;
  onDelete: () => void;
}) {
  const t = useT();
  const targets = chatMoveTargets(projects, chat);
  const renameRef = useRef(false);

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button
          type="button"
          className="nx-btn nx-btn-quiet"
          aria-label={t('rail.chatActions', { title: chat.title })}
          title={t('rail.moreActions')}
          data-row-menu=""
        >
          <MoreHorizontal className="size-4" strokeWidth={1.75} aria-hidden />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="end"
        onCloseAutoFocus={(e) => {
          if (!renameRef.current) return;
          renameRef.current = false;
          e.preventDefault();
          onRename();
        }}
      >
        <DropdownMenuItem onSelect={onPin}>
          {chat.pinned ? <PinOff /> : <Pin />} {chat.pinned ? t('rail.unpin') : t('rail.pin')}
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={() => { renameRef.current = true; }}>
          <Pencil /> {t('rail.rename')}
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={onExport}>
          <Download /> {t('rail.exportMarkdown')}
        </DropdownMenuItem>
        <DropdownMenuSeparator />
        <DropdownMenuLabel>{t('rail.moveToProject')}</DropdownMenuLabel>
        {targets.map((p) => (
          <DropdownMenuItem key={p.id} onSelect={() => onMove(p.id)}>
            <FolderInput /> {p.name}
          </DropdownMenuItem>
        ))}
        {chat.projectId && (
          <DropdownMenuItem onSelect={() => onMove(null)}>
            <ArrowLeft /> {t('rail.removeFromProject')}
          </DropdownMenuItem>
        )}
        {targets.length === 0 && !chat.projectId && (
          <DropdownMenuItem disabled>{t('rail.noProjects')}</DropdownMenuItem>
        )}
        <DropdownMenuSeparator />
        <DropdownMenuItem onSelect={onArchive}>
          {chat.archived ? <ArchiveRestore /> : <Archive />} {chat.archived ? t('rail.unarchive') : t('rail.archive')}
        </DropdownMenuItem>
        <DropdownMenuItem onSelect={onDelete} className="text-danger">
          <Trash2 /> {t('common.delete')}
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function EarlierTagTree({
  nodes,
  onPick,
  open,
  toggle,
}: {
  nodes: TagNode[];
  onPick: (path: string) => void;
  open: Record<string, boolean>;
  toggle: (path: string) => void;
}) {
  const t = useT();
  return (
    <ul className="flex flex-col gap-0.5 pl-0 list-none m-0">
      {nodes.map((tag) => (
        <li key={tag.path}>
          <div className="flex items-center gap-1">
            {tag.children.length > 0 ? (
              <button
                type="button"
                className="nx-chip nx-chip-quiet"
                aria-label={open[tag.path] ? t('rail.hideTagsUnder', { path: tag.path }) : t('rail.showTagsUnder', { path: tag.path })}
                aria-expanded={!!open[tag.path]}
                onClick={() => toggle(tag.path)}
              >
                <ChevronRight
                  className={open[tag.path] ? 'size-4 rotate-90 transition-transform' : 'size-4 transition-transform'}
                  strokeWidth={1.75}
                  aria-hidden
                />
              </button>
            ) : (
              <span aria-hidden className="inline-block w-6 shrink-0" />
            )}
            <button
              type="button"
              className="nx-chip nx-chip-quiet flex-1 justify-start"
              aria-label={t('rail.showChatsTagged', { path: tag.path })}
              data-earlier-tag={tag.path}
              onClick={() => onPick(tag.path)}
            >
              <Hash className="size-3.5 shrink-0" strokeWidth={1.75} aria-hidden />
              <span className="truncate">{tag.name}</span>
              <span aria-hidden className="ml-auto opacity-70">{tag.count}</span>
            </button>
          </div>
          {tag.children.length > 0 && open[tag.path] && (
            <div className="pl-5">
              <EarlierTagTree nodes={tag.children} onPick={onPick} open={open} toggle={toggle} />
            </div>
          )}
        </li>
      ))}
    </ul>
  );
}

const MORE_STEP = 50;
const EMPTY_HITS: ReadonlySet<string> = new Set();

export function NextEarlierPage() {
  const { chats: rows, projects, loaded, error, again, patchChat, deleteChat, moveChat } = useWorkspace();
  const t = useT();
  const framing = useFeature('chatFraming').on;

  const [activeOnly, setActiveOnly] = useState(false);
  const [showArchived, setShowArchived] = useState(() => takeArchivedRequest());
  // A tag pressed in a chat led here, before this page was there to hear it.
  const [query, setQuery] = useState(() => { const tag = takeTagRequest(); return tag ? `#${tag}` : ''; });
  const [textAnswer, setTextAnswer] = useState<{ query: string; hits: ReadonlySet<string>; truncated: boolean; failed: boolean } | null>(null);
  const [restLimit, setRestLimit] = useState(MORE_STEP);
  const [exportError, setExportError] = useState<string | null>(null);
  const [renaming, setRenaming] = useState<string | null>(null);
  const renamed = useRef<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState<ChatRow | null>(null);
  const [openTags, setOpenTags] = useState<Record<string, boolean>>({});
  const [tagsClosed, setTagsClosed] = useState(false);
  const [restored, setRestored] = useState<string | null>(null);
  const listRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const on = () => {
      if (takeArchivedRequest()) setShowArchived(true);
    };
    window.addEventListener(ARCHIVED_EVENT, on);
    return () => window.removeEventListener(ARCHIVED_EVENT, on);
  }, []);

  useEffect(() => {
    if (!framing) return undefined;
    const onTag = (e: Event) => {
      const tag = (e as CustomEvent<{ tag?: string }>).detail?.tag;
      if (typeof tag === 'string' && tag) setQuery(`#${tag}`);
    };
    window.addEventListener(FILTER_TAG_EVENT, onTag);
    return () => window.removeEventListener(FILTER_TAG_EVENT, onTag);
  }, [framing]);

  const q = query.trim().toLowerCase();
  const parsed = framing ? parseSidebarQuery(query) : { tags: [] as string[], text: q };
  const tagQuery = parsed.tags.length > 0;
  const textQuery = (tagQuery ? parsed.text : q).toLowerCase();
  const needsServerSearch = !tagQuery && q.length >= 2;
  const currentAnswer = needsServerSearch && textAnswer?.query === q ? textAnswer : null;
  const searching = needsServerSearch && currentAnswer === null;
  const searchFailed = Boolean(currentAnswer?.failed);
  const searchTruncated = Boolean(currentAnswer?.truncated);
  const textHits = currentAnswer ? currentAnswer.hits : EMPTY_HITS;

  useEffect(() => {
    if (!needsServerSearch) {
      setTextAnswer(null);
      return undefined;
    }
    let live = true;
    const id = window.setTimeout(() => {
      searchChatText(q)
        .then((r) => {
          if (live) setTextAnswer({ query: q, hits: new Set(r.chats), truncated: Boolean(r.truncated), failed: false });
        })
        .catch(() => {
          if (live) setTextAnswer({ query: q, hits: EMPTY_HITS, truncated: false, failed: true });
        });
    }, 250);
    return () => {
      live = false;
      window.clearTimeout(id);
    };
  }, [q, needsServerSearch]);

  useEffect(() => {
    setRestLimit(MORE_STEP);
  }, [showArchived, activeOnly, q]);

  const isActive = (c: ChatRow) => Date.now() - (c.updatedAt || 0) < 86400000;
  const projectName = (c: ChatRow) => projects.find((p) => p.id === c.projectId)?.name;
  const patch = (c: ChatRow, p: Partial<ChatRow>) => {
    void patchChat(c, p).catch(() => undefined);
  };
  // Enter, Escape and leaving the field can come one after the other: only the first of them counts.
  const endRename = () => { renamed.current = null; setRenaming(null); };
  const saveName = (c: ChatRow, value: string) => {
    if (renamed.current !== c.id) return;
    endRename();
    const title = value.trim();
    if (!title || title === c.title) return;
    clearGeneratedTitle(c.id);
    patch(c, { title });
  };
  const unarchive = (c: ChatRow) => {
    patch(c, restorePatch());
    setShowArchived(false);
    setQuery('');
    if (activeOnly && !isActive(c)) setActiveOnly(false);
    setRestored(c.id);
  };
  const removeChat = (c: ChatRow) =>
    deleteChat(c).then(
      () => {
        const now = currentRoute();
        if (now.surface === 'chat' && now.sub === c.id) go('chat');
      },
      () => undefined,
    );

  const visible = rows
    .filter((c) => !!c.archived === showArchived)
    .filter((c) => !activeOnly || isActive(c))
    .filter((c) => !tagQuery || parsed.tags.every((tag) => hasTag(c, tag)))
    .filter(
      (c) =>
        !textQuery ||
        c.title.toLowerCase().includes(textQuery) ||
        projectName(c)?.toLowerCase().includes(textQuery) ||
        (!tagQuery && textHits.has(c.id)),
    );

  const pinned = visible.filter((c) => c.pinned);
  const rest = visible.filter((c) => !c.pinned);
  const restoredIdx = restored && !showArchived ? rest.findIndex((c) => c.id === restored) : -1;
  const effectiveLimit = restoredIdx >= 0 ? Math.max(restLimit, restoredIdx + 1) : restLimit;
  const shownRest = rest.slice(0, effectiveLimit);
  const hiddenRestCount = rest.length - shownRest.length;
  const archivedCount = rows.filter((c) => c.archived).length;
  const hasUnfilteredRows = rows.some((c) => !!c.archived === showArchived);
  const hiddenByActiveOnly = activeOnly && !q && hasUnfilteredRows && visible.length === 0;
  const tags = framing ? tagTree(rows) : [];

  const restoredShown = !!restored && !showArchived && visible.some((c) => c.id === restored && !c.archived);
  useEffect(() => {
    if (!restoredShown || !restored) return undefined;
    const escaped = typeof CSS !== 'undefined' && typeof CSS.escape === 'function' ? CSS.escape(restored) : restored;
    listRef.current?.querySelector<HTMLElement>(`[data-chat-row="${escaped}"]`)?.scrollIntoView({ block: 'nearest' });
    const id = window.setTimeout(() => setRestored(null), 4000);
    return () => window.clearTimeout(id);
  }, [restoredShown, restored]);

  const renderRow = (c: ChatRow) => {
    const project = projectName(c);
    const metaParts = [t('nextMenu.earlier.whoModel')];
    if (c.pinned) metaParts.push(t('rail.pinned'));
    if (c.mode === WIRE_CODE_TASK_MODE) metaParts.push(t('rail.task'));
    if (project) metaParts.push(project);
    const age = shortAge(c.updatedAt);
    if (age) metaParts.push(age);

    return (
      <div
        key={c.id}
        data-chat-row={c.id}
        data-restored={restoredShown && restored === c.id ? '' : undefined}
        className="nxm-row-wrap"
      >
        {renaming === c.id ? (
          <div className="nx-row flex-1 min-w-0">
            <span className="nx-mark" aria-hidden />
            <input
              autoFocus
              defaultValue={c.title}
              aria-label={t('rail.chatName')}
              className="nx-box-input nxm-find-input w-full"
              onFocus={(e) => e.currentTarget.select()}
              onBlur={(e) => saveName(c, e.currentTarget.value)}
              onKeyDown={(e) => {
                if (e.nativeEvent.isComposing || e.keyCode === 229) return;
                if (e.key === 'Enter') saveName(c, e.currentTarget.value);
                if (e.key === 'Escape') endRename();
              }}
            />
          </div>
        ) : (
          <a
            href={`#/chat/${encodeURIComponent(c.id)}`}
            onClick={(e) => {
              if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
              e.preventDefault();
              go('chat', c.id);
            }}
            className="nx-row flex-1 min-w-0 no-underline"
          >
            <span className="nx-mark" aria-hidden />
            <b className="nx-row-title inline-flex items-center gap-1.5 min-w-0">
              {c.pinned && <Pin className="size-3.5 shrink-0 opacity-70" strokeWidth={1.75} aria-hidden />}
              {c.mode === WIRE_CODE_TASK_MODE && <Code2 className="size-3.5 shrink-0 opacity-70" strokeWidth={1.75} aria-hidden />}
              <span className="truncate">{c.title || t('rail.untitledChat')}</span>
            </b>
            <small className="nx-row-meta">{metaParts.join(' · ')}</small>
          </a>
        )}
        <ChatActionsMenu
          chat={c}
          projects={projects}
          onPin={() => patch(c, { pinned: !c.pinned })}
          onRename={() => { renamed.current = c.id; setRenaming(c.id); }}
          onMove={(projectId) => {
            void moveChat(c, projectId).catch(() => undefined);
          }}
          onExport={() => {
            setExportError(null);
            void downloadChatExport(c.id).catch((e) => setExportError(plainError(e, t('rail.exportFailed'))));
          }}
          onArchive={() => (c.archived ? unarchive(c) : patch(c, archivePatch()))}
          onDelete={() => setConfirmDelete(c)}
        />
      </div>
    );
  };

  return (
    <SurfaceLayout title={t('nextMenu.earlier.title')} ownHeading>
      <div ref={listRef} className="nx-page" data-next-page="earlier">
        <h1 className="nx-title">{t('nextMenu.earlier.title')}</h1>
        <p className="nx-subtitle">{t('nextMenu.earlier.subtitle')}</p>

        <div className="nxm-find" role="search">
          <input
            type="search"
            className="nx-box-input nxm-find-input"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing || e.keyCode === 229) return;
              if (e.key === 'Escape' && query) setQuery('');
            }}
            placeholder={framing ? t('nextMenu.earlier.searchPlaceholderTags') : t('nextMenu.earlier.searchPlaceholder')}
            aria-label={framing ? t('nextMenu.earlier.searchPlaceholderTags') : t('nextMenu.earlier.searchPlaceholder')}
            data-earlier-search=""
          />
        </div>

        <div className="nx-actions">
          <div className="nx-seg" role="group" aria-label={t('rail.allChats')}>
            <button
              type="button"
              className="nx-seg-item"
              aria-pressed={!activeOnly}
              aria-label={t('rail.showAllChats')}
              onClick={() => setActiveOnly(false)}
            >
              {t('rail.showAll')}
            </button>
            <button
              type="button"
              className="nx-seg-item"
              aria-pressed={activeOnly}
              aria-label={t('rail.showActiveChats')}
              onClick={() => setActiveOnly(true)}
            >
              {t('rail.onlyActive')}
            </button>
          </div>

          <button
            type="button"
            className="nx-chip"
            data-earlier-archive-toggle=""
            onClick={() => setShowArchived((v) => !v)}
          >
            {showArchived ? <ArrowLeft className="size-4" strokeWidth={1.75} aria-hidden /> : <Archive className="size-4" strokeWidth={1.75} aria-hidden />}
            <span>
              {showArchived
                ? t('rail.backToChats')
                : archivedCount
                  ? t('rail.archivedChatsCount', { count: archivedCount })
                  : t('rail.archivedChats')}
            </span>
          </button>
        </div>

        {framing && !q && tags.length > 0 && (
          <div role="group" aria-label={t('rail.tags')} className="nx-card" data-earlier-tags="">
            <button
              type="button"
              className="nx-chip nx-chip-quiet"
              aria-expanded={!tagsClosed}
              onClick={() => setTagsClosed((v) => !v)}
            >
              <ChevronRight
                className={tagsClosed ? 'size-4 transition-transform' : 'size-4 rotate-90 transition-transform'}
                strokeWidth={1.75}
                aria-hidden
              />
              <span>{t('rail.tags')}</span>
            </button>
            {!tagsClosed && (
              <EarlierTagTree
                nodes={tags}
                onPick={(path) => setQuery(`#${path}`)}
                open={openTags}
                toggle={(path) => setOpenTags((o) => ({ ...o, [path]: !o[path] }))}
              />
            )}
          </div>
        )}

        {exportError && (
          <div className="nx-unknown" role="alert" data-earlier-export-error="">
            <p className="nx-row-meta">{exportError}</p>
          </div>
        )}

        {searchFailed && (
          <div className="nx-unknown" role="alert" data-earlier-search-error="">
            <p className="nx-row-meta">{t('nextMenu.earlier.searchFailed')}</p>
          </div>
        )}

        {/* The lists count as loaded after a failed read, too (data/workspace.tsx): with no chat here nobody knows whether there is one. */}
        {error && rows.length === 0 && (
          <EmptyHonest
            kind="unreachable"
            surface="earlier"
            role="alert"
            rootProps={{ 'data-next-earlier': 'error', 'data-earlier-save-error': '' }}
            message={t('nextMenu.earlier.unknown')}
            action={again ? (
              <button type="button" className="nx-btn" data-earlier-retry="" onClick={again}>{t('nextMenu.earlier.retry')}</button>
            ) : undefined}
          />
        )}
        {error && rows.length > 0 && (
          <div className="nx-unknown" role="alert" data-earlier-save-error="">
            <p className="nx-row-meta m-0">{error}</p>
            {again && (
              <div className="nx-actions">
                <button type="button" className="nx-btn" data-earlier-retry="" onClick={again}>{t('nextMenu.earlier.retry')}</button>
              </div>
            )}
          </div>
        )}

        {!loaded && !error && (
          <p className="nx-empty" role="status" data-next-earlier="loading">
            {t('nextMenu.earlier.loading')}
          </p>
        )}

        {loaded && (
          <>
            {pinned.length > 0 && (
              <section aria-label={t('rail.pinned')} data-earlier-pinned="">
                <h2 className="nx-heading">{t('rail.pinned')}</h2>
                <div className="nx-group">{pinned.map(renderRow)}</div>
              </section>
            )}

            {shownRest.length > 0 && (
              <section aria-label={showArchived ? t('rail.headingArchived') : t('rail.recentChats')} data-earlier-list="">
                <h2 className="nx-heading">{showArchived ? t('rail.headingArchived') : t('rail.recentChats')}</h2>
                <div className="nx-group">
                  {shownRest.map(renderRow)}
                  {hiddenRestCount > 0 && (
                    <button
                      type="button"
                      className="nx-row"
                      data-earlier-more=""
                      onClick={() => setRestLimit((n) => n + MORE_STEP)}
                    >
                      <span className="nx-mark" aria-hidden />
                      <b className="nx-row-title">{t.plural('rail.moreChats', hiddenRestCount)}</b>
                    </button>
                  )}
                </div>
              </section>
            )}

            {searching && visible.length === 0 && !error && (
              <p className="nx-empty" role="status" data-earlier-searching="">
                {t('nextMenu.earlier.searching')}
              </p>
            )}

            {visible.length > 0 && searchTruncated && !searching && (
              <p className="nx-empty" role="status" data-earlier-truncated="">
                {t('nextMenu.earlier.truncated')}
              </p>
            )}

            {visible.length === 0 && !error && !searchFailed && !searching && (
              hiddenByActiveOnly ? (
                <EmptyHonest
                  kind="empty"
                  surface="earlier"
                  rootProps={{ 'data-next-earlier': 'empty-active' }}
                  message={t('nextMenu.earlier.emptyActive')}
                  action={(
                    <button type="button" className="nx-btn" data-earlier-show-all="" onClick={() => setActiveOnly(false)}>
                      {t('rail.showAll')}
                    </button>
                  )}
                />
              ) : (
                <EmptyHonest
                  kind="empty"
                  surface="earlier"
                  message={searchTruncated
                    ? t('rail.noMatchPart', { query: query.trim() })
                    : q
                      ? t('nextMenu.earlier.emptyMatch')
                      : showArchived
                        ? t('nextMenu.earlier.emptyArchived')
                        : t('nextMenu.earlier.empty')}
                  messageProps={{ className: 'nx-reply', 'data-next-earlier': 'empty' }}
                />
              )
            )}
          </>
        )}

        <AlertDialog open={confirmDelete !== null} onOpenChange={(o) => { if (!o) setConfirmDelete(null); }}>
          <AlertDialogContent>
            <AlertDialogHeader>
              <AlertDialogTitle>{t('rail.deleteTitle', { title: confirmDelete?.title ?? '' })}</AlertDialogTitle>
              <AlertDialogDescription>{t('rail.deleteBody')}</AlertDialogDescription>
            </AlertDialogHeader>
            <AlertDialogFooter>
              <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
              <AlertDialogAction
                onClick={() => {
                  const c = confirmDelete;
                  setConfirmDelete(null);
                  if (c) void removeChat(c);
                }}
              >
                {t('common.delete')}
              </AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
      </div>
    </SurfaceLayout>
  );
}
