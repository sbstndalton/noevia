// Search page for the next front end: reuses today's chat/file/place/settings search without Diary content.
import { useContext, useEffect, useMemo, useRef, useState } from 'react';
import { projectFileTextSearchOffered, searchChatText, searchProjectFileText } from '../../../../shared/api';
import { hasTag } from '../../../../shared/chat-organise';
import {
  FILE_RESULTS_MAX,
  highlightSegments,
  mergeProjectFileHits,
  parseSidebarQuery,
  SEARCH_MAX_QUERY,
  searchQuery,
  searchText,
  type ProjectFileTextSearch,
} from '../../../../shared/sidebar-search';
import { useFeature } from '../../../data/features';
import type { Made } from '../../../data/novie-made';
import { findTasks, type TaskRow } from '../../../data/novie-tasks';
import { useWorkspace } from '../../../data/workspace';
import { SETTINGS_PAGES } from '../../../lib/entry-routes';
import { destinationHits, fileHits, type Place } from '../../../lib/rail-search';
import { SETTINGS_ADMIN_ONLY, SETTINGS_PAGE_LIST } from '../../../lib/settings-search';
import { surfaceVisible } from '../../../lib/unfinished-model';
import { useNavFacts } from '../../../shell/nav-facts';
import { TASKS_SUB } from '../../../shell/nav-list';
import { useNovieHome } from '../../../shell/novie-home';
import { go, goPath } from '../../../shell/routes';
import { ShellContext } from '../../../shell/shell-context';
import { SurfaceLayout } from '../../../shell/SurfaceLayout';
import { settingsPageLabel, surfaceLabel } from '../../../i18n/labels';
import { useT } from '../../../i18n';
import '../../../i18n/common';
import '../../../i18n/next';
import '../../../i18n/shell';
import '../../../i18n/nextMenu';
import { CodeThreadsSearchGroup, useCodeSearchStatus } from '../../code/lights-ui';
import { consumeSearchFocus, hasSearchFocusRequest } from './focus';
import '../menu.css';
import './search.css';

const DEFAULT_PLACES: Place[] = ['agents', 'chat', 'diary', 'projects', 'assistants', 'engine'];
const QUICK_PLACES: Place[] = ['agents', 'chat', 'diary', 'projects', 'assistants', 'engine', 'spaces'];
const MAX_RECENT = 8;
const MAX_CHATS = 12;
const MAX_PROJECTS = 6;
const MAX_ARCHIVED = 6;
const MAX_TASKS = 8;
const MAX_MADE = 8;
const MORE_STEP = 50;
type Listed = 'tasks' | 'made' | 'chats' | 'projects' | 'archived';

/** A file Novie already gave him, read only from lists the page holds in memory. `task`: task id if it came from an opened task. */
export interface SearchMadeFile {
  made: Made;
  task?: string | null;
}

interface Hit {
  key: string;
  label: string;
  kindLabel: string;
  hint?: string;
  excerpt?: string;
  href?: string;
  more?: true;
  run: () => void;
}

/** `tasks` and `made`: Novie lists already held by the page. When omitted or null (e.g. while locked), those groups are left out. */
export function NextSearchPage({ tasks, made }: { tasks?: readonly TaskRow[] | null; made?: readonly SearchMadeFile[] | null }) {
  const t = useT();
  const shell = useContext(ShellContext);
  const facts = useNavFacts();
  const novie = useNovieHome().on;
  const mailOn = useFeature('mail').on;
  const framing = useFeature('chatFraming').on;
  const { chats, projects, loaded, error: workspaceError, again: retryWorkspace } = useWorkspace();
  const [query, setQuery] = useState('');
  const [active, setActive] = useState(0);
  const [moved, setMoved] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [more, setMore] = useState<{ query: string; steps: Partial<Record<Listed, number>> }>({ query: '', steps: {} });
  const [chatText, setChatText] = useState<{ query: string; ids: Set<string>; truncated: boolean; failed: boolean } | null>(null);
  const [fileText, setFileText] = useState<(ProjectFileTextSearch & { query: string }) | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);

  // Focus the field on Ctrl/Cmd+K while on this page, or when arriving from Cmd/Ctrl+K (even after lazy load or while still fetching).
  useEffect(() => {
    let timer: number | undefined;
    let observer: MutationObserver | undefined;
    const stopWatching = () => {
      if (observer) { observer.disconnect(); observer = undefined; }
      if (timer !== undefined) { window.clearTimeout(timer); timer = undefined; }
    };
    const focusIfReady = () => {
      if (!hasSearchFocusRequest()) { stopWatching(); return; }
      if (document.querySelector('[data-settings-modal]')) return;
      stopWatching();
      if (inputRef.current && consumeSearchFocus()) inputRef.current.focus();
    };
    const tryFocus = () => {
      if (!hasSearchFocusRequest()) { stopWatching(); return; }
      if (document.querySelector('[data-settings-modal]')) {
        if (!observer && typeof MutationObserver !== 'undefined' && document.body) {
          observer = new MutationObserver(() => {
            if (!document.querySelector('[data-settings-modal]')) {
              if (timer !== undefined) window.clearTimeout(timer);
              timer = window.setTimeout(focusIfReady, 0);
            }
          });
          observer.observe(document.body, { childList: true, subtree: true });
        }
        if (timer !== undefined) window.clearTimeout(timer);
        timer = window.setTimeout(focusIfReady, 0);
        return;
      }
      focusIfReady();
    };
    tryFocus();
    const onHash = () => tryFocus();
    const onKey = (e: KeyboardEvent) => {
      if (e.isComposing || e.altKey || e.shiftKey || !(e.metaKey || e.ctrlKey) || e.key.toLowerCase() !== 'k') return;
      if (document.querySelector('[data-settings-modal]')) return;
      e.preventDefault();
      inputRef.current?.focus();
    };
    window.addEventListener('hashchange', onHash);
    window.addEventListener('keydown', onKey);
    return () => {
      stopWatching();
      window.removeEventListener('hashchange', onHash);
      window.removeEventListener('keydown', onKey);
    };
  }, []);

  const { q, cut } = searchQuery(query);
  const parsed = framing ? parseSidebarQuery(query) : { tags: [] as string[], text: q };
  const tagQuery = parsed.tags.length > 0;
  const textQuery = (tagQuery ? parsed.text : q).trim().toLowerCase();

  const askChatText = !tagQuery && q.length >= 2;
  useEffect(() => {
    if (!askChatText) { setChatText(null); return undefined; }
    let live = true;
    const id = window.setTimeout(() => {
      searchChatText(q)
        .then((r) => { if (live) setChatText({ query: q, ids: new Set(r.chats), truncated: r.truncated, failed: false }); })
        .catch(() => { if (live) setChatText({ query: q, ids: new Set(), truncated: false, failed: true }); });
    }, 250);
    return () => { live = false; window.clearTimeout(id); };
  }, [askChatText, q, attempt]);
  const chatAnswer = chatText?.query === q ? chatText : null;

  const askFileText = !tagQuery && q.length >= 2 && projectFileTextSearchOffered();
  useEffect(() => {
    if (!askFileText) { setFileText(null); return undefined; }
    let live = true;
    const id = window.setTimeout(() => {
      searchProjectFileText(q)
        .then((r) => { if (live) setFileText({ ...r, query: q }); })
        .catch(() => { if (live) setFileText({ files: [], truncated: false, failed: true, query: q }); });
    }, 300);
    return () => { live = false; window.clearTimeout(id); };
  }, [askFileText, q, attempt]);
  const fileAnswer = fileText?.query === q ? fileText : null;

  const codeQuery = !tagQuery && textQuery ? textQuery : '';
  const codeStatus = useCodeSearchStatus(codeQuery);
  const pending = (!loaded && !workspaceError) || (askChatText && !chatAnswer) || (askFileText && !fileAnswer) || (!!codeQuery && codeStatus.loading);
  const hasTasks = Array.isArray(tasks);
  const hasMade = Array.isArray(made);

  const openSettings = (slug: string) => {
    if (shell) shell.openSettings(SETTINGS_PAGES[slug]);
    else window.location.hash = `/settings/${slug}`;
  };

  const [groups, filesCut] = useMemo((): [{ id: string; label: string; items: Hit[] }[], boolean] => {
    const places = QUICK_PLACES.filter((id) => surfaceVisible(id, facts));
    const settingsPages = [
      ...SETTINGS_PAGE_LIST.filter((n) => facts.isAdmin || !(SETTINGS_ADMIN_ONLY as readonly string[]).includes(n)),
      ...(mailOn ? ['Mail'] : []),
    ];
    const names = {
      place: (id: Place) => (id === 'chat' ? t('next.menu.model') : id === 'agents' && novie ? t('shell.mode.novie') : surfaceLabel(t, id)),
      settings: (page: string) => t('rail.settingsDestination', { page: settingsPageLabel(t, page) }),
      page: (page: string) => settingsPageLabel(t, page),
    };
    const projectNames = new Map(projects.map((p) => [p.id, p.name]));
    const liveChats = chats.filter((c) => !c.archived);
    const out: { id: string; label: string; items: Hit[] }[] = [];
    const chatHit = (c: (typeof chats)[number]): Hit => ({
      key: `chat:${c.id}`,
      label: c.title || t('rail.untitledChat'),
      kindLabel: t('nextMenu.search.kindChat'),
      hint: c.projectId ? projectNames.get(c.projectId) : undefined,
      href: `#/chat/${encodeURIComponent(c.id)}`,
      run: () => go('chat', c.id),
    });
    const projectHit = (p: (typeof projects)[number], excerpt?: string): Hit => ({
      key: `project:${p.id}`,
      label: p.name,
      kindLabel: t('nextMenu.search.kindProject'),
      excerpt,
      href: `#/projects/${encodeURIComponent(p.id)}`,
      run: () => go('projects', p.id),
    });
    const newChatHit: Hit = {
      key: 'new-chat',
      label: t('rail.newChat'),
      kindLabel: t('nextMenu.search.kindPlace'),
      href: '#/chat',
      run: () => go('chat'),
    };
    const newTaskHits: Hit[] = !novie && surfaceVisible('agents', facts)
      ? [{
        key: 'new-task',
        label: t('rail.agent.newTask'),
        kindLabel: t('nextMenu.search.kindPlace'),
        href: '#/agents',
        run: () => go('agents'),
      }]
      : [];
    const settingsRootHit: Hit = {
      key: 'settings',
      label: t('common.settings'),
      kindLabel: t('nextMenu.search.kindSettings'),
      href: '#/settings',
      run: () => { if (shell) shell.openSettings(); else window.location.hash = '/settings'; },
    };
    const add = (kind: Listed, label: string, items: Hit[], first: number, restLabel: (n: number) => string) => {
      if (!items.length) return;
      const shown = first + (more.query === q ? more.steps[kind] ?? 0 : 0);
      const left = items.length - shown;
      const moreRow: Hit[] = left > 0
        ? [{
          key: `more:${kind}`,
          label: restLabel(left),
          kindLabel: label,
          more: true,
          run: () => setMore((m) => {
            const steps = m.query === q ? m.steps : {};
            return { query: q, steps: { ...steps, [kind]: (steps[kind] ?? 0) + MORE_STEP } };
          }),
        }]
        : [];
      out.push({ id: kind, label, items: [...items.slice(0, shown), ...moreRow] });
    };

    if (!q) {
      const jump: Hit[] = [
        newChatHit,
        ...newTaskHits,
        // Places may include "Diary" as a destination, never any Diary content.
        ...DEFAULT_PLACES.filter((id) => surfaceVisible(id, facts)).map((id): Hit => ({
          key: `place:${id}`,
          label: names.place(id),
          kindLabel: t('nextMenu.search.kindPlace'),
          href: `#/${id}`,
          run: () => go(id),
        })),
        settingsRootHit,
      ];
      out.push({ id: 'goto', label: t('rail.goTo'), items: jump });
      const recent = [...liveChats]
        .sort((a, b) => (b.updatedAt || 0) - (a.updatedAt || 0))
        .slice(0, MAX_RECENT)
        .map(chatHit);
      if (recent.length) out.push({ id: 'recent', label: t('rail.recent'), items: recent });
      return [out, false];
    }

    const has = (s: string | undefined) => searchText(s || '').includes(textQuery);
    const chatMatches = (c: (typeof chats)[number]) =>
      (!tagQuery || parsed.tags.every((tag) => hasTag(c, tag)))
      && (!textQuery || has(c.title) || (!!c.projectId && has(projectNames.get(c.projectId))) || (!tagQuery && !!chatAnswer?.ids.has(c.id)));

    if (hasTasks && !tagQuery && textQuery) {
      const taskItems = findTasks(tasks, textQuery, t.locale).map((task): Hit => ({
        key: `task:${task.task}`,
        label: task.title,
        kindLabel: t('nextMenu.search.kindTask'),
        href: `#/agents/${TASKS_SUB}/${encodeURIComponent(task.task)}`,
        run: () => goPath('agents', TASKS_SUB, task.task),
      }));
      add('tasks', t('nextMenu.search.groupTasks'), taskItems, MAX_TASKS, (n) => t.plural('nextMenu.search.moreTasks', n));
    }

    if (hasMade && !tagQuery && textQuery) {
      const madeItems = made
        .filter((item) => has(item.made.name))
        .map((item): Hit => ({
          key: `made:${item.made.made}`,
          label: item.made.name,
          kindLabel: t('nextMenu.search.kindMade'),
          href: item.task ? `#/agents/${TASKS_SUB}/${encodeURIComponent(item.task)}` : '#/agents/more/made',
          run: () => (item.task ? goPath('agents', TASKS_SUB, item.task) : goPath('agents', 'more', 'made')),
        }));
      add('made', t('nextMenu.search.groupMade'), madeItems, MAX_MADE, (n) => t.plural('nextMenu.search.moreMade', n));
    }

    add('chats', t('nextMenu.search.groupChats'), liveChats.filter(chatMatches).map(chatHit), MAX_CHATS, (n) => t.plural('rail.moreChats', n));

    if (!tagQuery && textQuery) {
      add('projects', t('nextMenu.search.groupProjects'), projects.filter((p) => !p.archived && has(p.name)).map((p) => projectHit(p)), MAX_PROJECTS, (n) => t.plural('rail.moreProjects', n));

      // Places may include "Diary" as a destination, never any Diary content.
      const actions = textQuery.length >= 2 ? [newChatHit, ...newTaskHits, settingsRootHit].filter((i) => i.label.toLowerCase().includes(textQuery)) : [];
      const dest = destinationHits(textQuery, places, settingsPages, names).map((d): Hit =>
        d.kind === 'place'
          ? { key: `place:${d.id}`, label: d.label, kindLabel: t('nextMenu.search.kindPlace'), href: `#/${d.id}`, run: () => go(d.id) }
          : { key: `settings:${d.id}`, label: d.label, kindLabel: t('nextMenu.search.kindSettings'), hint: d.via ? t('rail.matchesWord', { word: d.via }) : undefined, href: `#/settings/${encodeURIComponent(d.slug)}`, run: () => openSettings(d.slug) },
      );
      if (actions.length || dest.length) out.push({ id: 'places', label: t('nextMenu.search.groupPlaces'), items: [...actions, ...dest] });

      const byName = fileHits(projects, textQuery, FILE_RESULTS_MAX + 1).map((f) => ({
        id: `${f.projectId}/${f.file}`,
        projectId: f.projectId,
        projectName: f.projectName,
        name: f.file,
      }));
      const foundFiles = mergeProjectFileHits(byName, fileAnswer?.files ?? [], projects, FILE_RESULTS_MAX + 1);
      const fileItems = foundFiles.slice(0, FILE_RESULTS_MAX).map((f): Hit => ({
        key: `file:${f.id}`,
        label: f.name,
        kindLabel: t('nextMenu.search.kindFile'),
        hint: f.projectName,
        excerpt: f.excerpt,
        href: `#/projects/${encodeURIComponent(f.projectId)}/file/${encodeURIComponent(f.name)}`,
        run: () => goPath('projects', f.projectId, 'file', f.name),
      }));
      if (fileItems.length > 0) out.push({ id: 'files', label: t('nextMenu.search.groupFiles'), items: fileItems });

      const archived = [
        ...projects.filter((p) => p.archived).flatMap((p): Hit[] => {
          const file = textQuery.length < 2 || has(p.name) ? undefined : (p.files ?? []).find((f) => typeof f?.name === 'string' && has(f.name));
          return file || has(p.name) ? [projectHit(p, file?.name.normalize('NFC'))] : [];
        }),
        ...chats.filter((c) => c.archived && chatMatches(c)).map(chatHit),
      ];
      add('archived', t('nextMenu.search.groupArchived'), archived, MAX_ARCHIVED, (n) => t.plural('rail.moreArchived', n));

      return [out, foundFiles.length > FILE_RESULTS_MAX];
    }

    add('archived', t('nextMenu.search.groupArchived'), chats.filter((c) => c.archived && chatMatches(c)).map(chatHit), MAX_ARCHIVED, (n) => t.plural('rail.moreArchived', n));
    return [out, false];
  }, [q, textQuery, tagQuery, parsed.tags, chats, projects, tasks, hasTasks, made, hasMade, facts, mailOn, novie, chatAnswer, fileAnswer, more, t, shell]);

  const flat = groups.flatMap((g) => g.items);
  const safeActive = Math.min(active, Math.max(0, flat.length - 1));
  useEffect(() => {
    if (!moved || !flat.length) return;
    listRef.current?.querySelector<HTMLElement>('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest' });
  }, [moved, safeActive, flat.length]);

  const failures = [
    workspaceError,
    chatAnswer?.failed ? t('nextMenu.search.failedChats') : null,
    fileAnswer?.failed ? t('nextMenu.search.failedFiles') : null,
  ].filter((x): x is string => x !== null);

  const truncated = !!chatAnswer?.truncated || !!fileAnswer?.truncated || filesCut;
  const shortQuery = cut ? `${q.slice(0, 40).replace(/[\uD800-\uDBFF]$/, '')}…` : query;
  const archivedFiles = !pending && askFileText && !fileAnswer?.failed && projects.some((p) => p.archived && !!p.files?.length);

  const choose = (item: Hit | undefined) => {
    if (!item) return;
    if (item.more) { item.run(); inputRef.current?.focus(); return; }
    item.run();
  };
  const retryFailed = () => {
    if (workspaceError && retryWorkspace) retryWorkspace();
    setAttempt((n) => n + 1);
  };

  let cursor = -1;
  return (
    <SurfaceLayout title={t('nextMenu.search.title')} ownHeading>
      <div className="nx-page" data-next-page="search">
        <h1 className="nx-title">{t('nextMenu.search.title')}</h1>
        <p className="nx-subtitle" data-next-search-never-diary="">
          {t(hasTasks && hasMade ? 'nextMenu.search.subtitleWithTasksAndMade' : hasTasks ? 'nextMenu.search.subtitleWithTasks' : hasMade ? 'nextMenu.search.subtitleWithMade' : 'nextMenu.search.subtitle')} {t('nextMenu.search.neverDiary')}
        </p>

        <div className="nxm-find">
          <input
            ref={inputRef}
            type="search"
            className="nx-box-input nxm-find-input"
            data-next-search-input=""
            role="combobox"
            aria-expanded={flat.length > 0}
            aria-controls="next-search-results"
            aria-activedescendant={flat.length ? `next-search-opt-${safeActive}` : undefined}
            aria-label={t('nextMenu.search.label')}
            placeholder={t('nextMenu.search.placeholder')}
            value={query}
            onChange={(e) => { setQuery(e.target.value); setActive(0); setMoved(false); }}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing || e.keyCode === 229) return;
              if (!flat.length) return;
              if (e.key === 'ArrowDown') { e.preventDefault(); setMoved(true); setActive((safeActive + 1) % flat.length); }
              else if (e.key === 'ArrowUp') { e.preventDefault(); setMoved(true); setActive((safeActive - 1 + flat.length) % flat.length); }
              else if (e.key === 'Enter') { e.preventDefault(); choose(flat[safeActive]); }
            }}
          />
        </div>

        {failures.length > 0 && (
          <div className="nx-unknown" role="alert" data-next-search-error="">
            <p className="nx-row-title m-0">{t('nextMenu.search.unknown')}</p>
            {failures.map((msg) => <p key={msg} className="nx-row-meta m-0">{msg}</p>)}
            <div className="nx-actions">
              <button type="button" className="nx-btn" data-next-search-retry="" onClick={retryFailed}>
                {t('nextMenu.search.retry')}
              </button>
            </div>
          </div>
        )}

        {pending && !!q && <p className="nx-empty" role="status" data-next-search-pending="">{t('nextMenu.search.searching')}</p>}

        {!pending && q && flat.length === 0 && codeStatus.count === 0 && failures.length === 0 && !codeStatus.error && (
          <p className="nx-reply" role="status" data-next-search-empty="">
            {truncated
              ? t('rail.noMatchPart', { query: shortQuery })
              : cut
                ? t('rail.noMatchCut', { count: SEARCH_MAX_QUERY })
                : t('nextMenu.search.empty')}
          </p>
        )}

        {flat.length === 0 && archivedFiles && (
          <p className="nx-empty" role="status" data-next-search-archived-skipped="">{t('rail.archivedFilesSkipped')}</p>
        )}

        {groups.length > 0 && (
          <div id="next-search-results" ref={listRef} role="listbox" aria-label={t('nextMenu.search.title')} data-moved={moved ? '' : undefined}>
          {groups.map((g) => (
            <div key={g.id} role="group" aria-label={g.label}>
              <div className="nx-heading">{g.label}</div>
              <div data-sky-glass="" className="nx-group">
                {g.items.map((item) => {
                  cursor += 1;
                  const mine = cursor;
                  const meta = [item.kindLabel, item.hint].filter(Boolean).join(' · ');
                  const inner = (
                    <>
                      <span className="nx-mark" aria-hidden />
                      <b className="nx-row-title">{item.label}</b>
                      <small className="nx-row-meta">
                        {meta}
                        {item.excerpt ? ' · ' : ''}
                        {item.excerpt && highlightSegments(item.excerpt.normalize('NFC'), textQuery).map((s) => (s.match ? <mark key={s.key}>{s.text}</mark> : s.text))}
                      </small>
                    </>
                  );
                  return item.href ? (
                    <a
                      key={item.key}
                      id={`next-search-opt-${mine}`}
                      href={item.href}
                      role="option"
                      aria-selected={mine === safeActive}
                      className="nx-row"
                      data-next-search-hit={item.key}
                      onMouseMove={() => setActive(mine)}
                      onClick={(e) => {
                        if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
                        e.preventDefault();
                        choose(item);
                      }}
                    >
                      {inner}
                    </a>
                  ) : (
                    <button
                      key={item.key}
                      type="button"
                      id={`next-search-opt-${mine}`}
                      role="option"
                      aria-selected={mine === safeActive}
                      className="nx-row"
                      data-next-search-hit={item.key}
                      onMouseMove={() => setActive(mine)}
                      onMouseDown={item.more ? (e) => e.preventDefault() : undefined}
                      onClick={() => choose(item)}
                    >
                      {inner}
                    </button>
                  );
                })}
              </div>
            </div>
          ))}
          </div>
        )}

        {pending && !q && <p className="nx-empty" role="status" data-next-search-pending="">{t('nextMenu.search.searching')}</p>}

        {!tagQuery && textQuery && <CodeThreadsSearchGroup query={textQuery} />}

        {flat.length > 0 && (truncated || cut) && (
          <p className="nx-empty" role="status">
            {cut ? t('rail.searchCut', { count: SEARCH_MAX_QUERY }) : t('nextMenu.search.truncated')}
          </p>
        )}
      </div>
    </SurfaceLayout>
  );
}
