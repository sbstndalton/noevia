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
import { findTasks, type TaskRow } from '../../../data/novie-tasks';
import { useWorkspace } from '../../../data/workspace';
import { SETTINGS_PAGES } from '../../../lib/entry-routes';
import { destinationHits, fileHits, type Place } from '../../../lib/rail-search';
import { SETTINGS_ADMIN_ONLY, SETTINGS_PAGE_LIST } from '../../../lib/settings-search';
import { surfaceVisible } from '../../../lib/unfinished-model';
import { useNavFacts } from '../../../shell/nav-facts';
import { useNovieHome } from '../../../shell/novie-home';
import { go, goPath } from '../../../shell/routes';
import { ShellContext } from '../../../shell/shell-context';
import { SurfaceLayout } from '../../../shell/SurfaceLayout';
import { settingsPageLabel, surfaceLabel } from '../../../i18n/labels';
import { useT } from '../../../i18n';
import '../../../i18n/common';
import '../../../i18n/shell';
import '../../../i18n/nextMenu';

const QUICK_PLACES: Place[] = ['agents', 'chat', 'diary', 'projects', 'assistants', 'engine', 'spaces'];
const MAX_CHATS = 12;
const MAX_PROJECTS = 6;
const MAX_ARCHIVED = 6;
const MAX_TASKS = 8;

interface Hit {
  key: string;
  label: string;
  kindLabel: string;
  hint?: string;
  excerpt?: string;
  href?: string;
  run: () => void;
}

/** `tasks`: Novie tasks already held by the page. When omitted or null, the group is left out and the notice adds "her tasks". */
export function NextSearchPage({ tasks }: { tasks?: readonly TaskRow[] | null }) {
  const t = useT();
  const shell = useContext(ShellContext);
  const facts = useNavFacts();
  const novie = useNovieHome().on;
  const mailOn = useFeature('mail').on;
  const framing = useFeature('chatFraming').on;
  const { chats, projects, error: workspaceError, again: retryWorkspace } = useWorkspace();
  const [query, setQuery] = useState('');
  const [active, setActive] = useState(0);
  const [attempt, setAttempt] = useState(0);
  const [chatText, setChatText] = useState<{ query: string; ids: Set<string>; truncated: boolean; failed: boolean } | null>(null);
  const [fileText, setFileText] = useState<(ProjectFileTextSearch & { query: string }) | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  // Ctrl/Cmd+K focuses the search field directly while on this page.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.isComposing || e.altKey || e.shiftKey || !(e.metaKey || e.ctrlKey) || e.key.toLowerCase() !== 'k') return;
      e.preventDefault();
      inputRef.current?.focus();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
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

  const pending = (askChatText && !chatAnswer) || (askFileText && !fileAnswer);
  const hasTasks = Array.isArray(tasks);

  const openSettings = (slug: string) => {
    if (shell) shell.openSettings(SETTINGS_PAGES[slug]);
    else window.location.hash = `/settings/${slug}`;
  };

  const [groups, truncated] = useMemo((): [{ id: string; label: string; items: Hit[] }[], boolean] => {
    const places = QUICK_PLACES.filter((id) => surfaceVisible(id, facts));
    const settingsPages = [
      ...SETTINGS_PAGE_LIST.filter((n) => facts.isAdmin || !(SETTINGS_ADMIN_ONLY as readonly string[]).includes(n)),
      ...(mailOn ? ['Mail'] : []),
    ];
    const names = {
      place: (id: Place) => (novie && id === 'agents' ? t('shell.mode.novie') : surfaceLabel(t, id)),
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

    if (!q) {
      out.push({
        id: 'places',
        label: t('nextMenu.search.groupPlaces'),
        items: places.map((id): Hit => ({
          key: `place:${id}`,
          label: names.place(id),
          kindLabel: t('nextMenu.search.kindPlace'),
          href: `#/${id}`,
          run: () => go(id),
        })),
      });
      if (liveChats.length > 0) {
        const recent = [...liveChats].sort((a, b) => (b.updatedAt || 0) - (a.updatedAt || 0)).slice(0, MAX_CHATS).map(chatHit);
        out.push({ id: 'chats', label: t('nextMenu.search.groupChats'), items: recent });
      }
      return [out, false];
    }

    const has = (s: string | undefined) => searchText(s || '').includes(textQuery);
    const chatMatches = (c: (typeof chats)[number]) =>
      (!tagQuery || parsed.tags.every((tag) => hasTag(c, tag)))
      && (!textQuery || has(c.title) || (!!c.projectId && has(projectNames.get(c.projectId))) || (!tagQuery && !!chatAnswer?.ids.has(c.id)));

    if (hasTasks && !tagQuery && textQuery) {
      const taskHits = findTasks(tasks, textQuery, t.locale).slice(0, MAX_TASKS).map((task): Hit => ({
        key: `task:${task.task}`,
        label: task.title,
        kindLabel: t('nextMenu.search.kindTask'),
        href: `#/agents/tasks/${encodeURIComponent(task.task)}`,
        run: () => goPath('agents', 'tasks', task.task),
      }));
      if (taskHits.length > 0) out.push({ id: 'tasks', label: t('nextMenu.search.groupTasks'), items: taskHits });
    }

    const matchedChats = liveChats.filter(chatMatches).slice(0, MAX_CHATS).map(chatHit);
    if (matchedChats.length > 0) out.push({ id: 'chats', label: t('nextMenu.search.groupChats'), items: matchedChats });

    if (!tagQuery && textQuery) {
      const matchedProjects = projects
        .filter((p) => !p.archived && has(p.name))
        .slice(0, MAX_PROJECTS)
        .map((p): Hit => ({
          key: `project:${p.id}`,
          label: p.name,
          kindLabel: t('nextMenu.search.kindProject'),
          href: `#/projects/${encodeURIComponent(p.id)}`,
          run: () => go('projects', p.id),
        }));
      if (matchedProjects.length > 0) out.push({ id: 'projects', label: t('nextMenu.search.groupProjects'), items: matchedProjects });

      // Places may include "Diary" as a destination, never any Diary content.
      const dest = destinationHits(textQuery, places, settingsPages, names).map((d): Hit =>
        d.kind === 'place'
          ? { key: `place:${d.id}`, label: d.label, kindLabel: t('nextMenu.search.kindPlace'), href: `#/${d.id}`, run: () => go(d.id) }
          : { key: `settings:${d.id}`, label: d.label, kindLabel: t('nextMenu.search.kindSettings'), hint: d.via ?? undefined, href: `#/settings/${encodeURIComponent(d.slug)}`, run: () => openSettings(d.slug) },
      );
      if (dest.length > 0) out.push({ id: 'places', label: t('nextMenu.search.groupPlaces'), items: dest });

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
        ...projects.filter((p) => p.archived && has(p.name)).map((p): Hit => ({
          key: `arch-proj:${p.id}`,
          label: p.name,
          kindLabel: t('nextMenu.search.kindProject'),
          href: `#/projects/${encodeURIComponent(p.id)}`,
          run: () => go('projects', p.id),
        })),
        ...chats.filter((c) => c.archived && chatMatches(c)).map(chatHit),
      ].slice(0, MAX_ARCHIVED);
      if (archived.length > 0) out.push({ id: 'archived', label: t('nextMenu.search.groupArchived'), items: archived });

      const isTruncated = !!chatAnswer?.truncated || !!fileAnswer?.truncated || foundFiles.length > FILE_RESULTS_MAX;
      return [out, isTruncated];
    }

    const archivedTagChats = chats.filter((c) => c.archived && chatMatches(c)).slice(0, MAX_ARCHIVED).map(chatHit);
    if (archivedTagChats.length > 0) out.push({ id: 'archived', label: t('nextMenu.search.groupArchived'), items: archivedTagChats });
    return [out, false];
  }, [q, textQuery, tagQuery, parsed.tags, chats, projects, tasks, hasTasks, facts, mailOn, novie, chatAnswer, fileAnswer, t, shell]);

  const flat = groups.flatMap((g) => g.items);
  const safeActive = Math.min(active, Math.max(0, flat.length - 1));
  const failures = [
    workspaceError ? t('nextMenu.search.failedWorkspace') : null,
    chatAnswer?.failed ? t('nextMenu.search.failedChats') : null,
    fileAnswer?.failed ? t('nextMenu.search.failedFiles') : null,
  ].filter((x): x is string => x !== null);

  const retryFailed = () => {
    if (workspaceError && retryWorkspace) retryWorkspace();
    setAttempt((n) => n + 1);
  };

  let cursor = -1;
  return (
    <SurfaceLayout title={t('nextMenu.search.title')} ownHeading>
      <div className="nx-page" data-next-page="search">
        <h1 className="nx-title">{t('nextMenu.search.title')}</h1>

        <div className="nx-box">
          <div className="nx-box-row">
            <input
              ref={inputRef}
              type="search"
              className="nx-box-input"
              data-next-search-input=""
              role="combobox"
              aria-expanded={flat.length > 0}
              aria-controls="next-search-results"
              aria-activedescendant={flat.length ? `next-search-opt-${safeActive}` : undefined}
              aria-label={t('nextMenu.search.label')}
              placeholder={t('nextMenu.search.placeholder')}
              value={query}
              onChange={(e) => { setQuery(e.target.value); setActive(0); }}
              onKeyDown={(e) => {
                if (e.key === 'ArrowDown') { e.preventDefault(); setActive((safeActive + 1) % Math.max(1, flat.length)); }
                else if (e.key === 'ArrowUp') { e.preventDefault(); setActive((safeActive - 1 + flat.length) % Math.max(1, flat.length)); }
                else if (e.key === 'Enter' && flat[safeActive]) { e.preventDefault(); flat[safeActive].run(); }
              }}
            />
          </div>
        </div>

        <p className="nx-not-yet" data-next-search-not-yet="">
          {t(hasTasks ? 'nextMenu.search.notYet' : 'nextMenu.search.notYetWithTasks')}
        </p>

        {failures.length > 0 && (
          <div className="nx-unknown" role="alert" data-next-search-error="">
            <p>{t('nextMenu.search.unknown')}</p>
            {failures.map((msg) => <p key={msg} className="nx-row-meta">{msg}</p>)}
            <div className="nx-actions">
              <button type="button" className="nx-btn" data-next-search-retry="" onClick={retryFailed}>
                {t('nextMenu.search.retry')}
              </button>
            </div>
          </div>
        )}

        {pending && <p className="nx-empty" role="status">{t('nextMenu.search.searching')}</p>}

        {!pending && q && flat.length === 0 && failures.length === 0 && (
          <p className="nx-empty" role="status" data-next-search-empty="">
            {t('nextMenu.search.empty')}
          </p>
        )}

        <div id="next-search-results" role="listbox" aria-label={t('nextMenu.search.title')}>
          {groups.map((g) => (
            <section key={g.id} aria-label={g.label}>
              <h2 className="nx-heading">{g.label}</h2>
              <div className="nx-group">
                {g.items.map((item) => {
                  cursor += 1;
                  const mine = cursor;
                  const meta = [item.kindLabel, item.hint].filter(Boolean).join(' · ');
                  const inner = (
                    <>
                      <span className="nx-mark" data-state={mine === safeActive ? 'working' : undefined} aria-hidden />
                      <span className="nx-row-title">{item.label}</span>
                      <span className="nx-row-meta">
                        {meta}
                        {item.excerpt ? ' · ' : ''}
                        {item.excerpt && highlightSegments(item.excerpt.normalize('NFC'), textQuery).map((s) => (s.match ? <mark key={s.key}>{s.text}</mark> : s.text))}
                      </span>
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
                        item.run();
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
                      onClick={item.run}
                    >
                      {inner}
                    </button>
                  );
                })}
              </div>
            </section>
          ))}
        </div>

        {(truncated || cut) && (
          <p className="nx-empty" role="status">
            {cut ? t('rail.searchCut', { count: SEARCH_MAX_QUERY }) : t('nextMenu.search.truncated')}
          </p>
        )}
      </div>
    </SurfaceLayout>
  );
}
