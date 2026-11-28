import { AppearanceSettings, CapabilitiesSettings, ProfileSettings } from './GeneralSettings';
import { enter as enterMotion, exit as exitMotion } from '../motion';
import { SettingsPanelBoundary } from './SettingsPanelBoundary';
import { useCallback, useEffect, useMemo, useRef, useState, useId } from 'react';
import { SettingsView } from './SettingsView';
import type { SettingsViewProps } from './SettingsView';
import { fetchProfile } from '../api';
import { UsageView } from './UsageView';
import { ShellIcon } from './ShellIcon';
import { CloseButton } from './CloseButton';
import { DataSettings } from './data/DataSettings';
import { PersonalizationSettings } from './personalization/PersonalizationSettings';
import { FeatureSettings } from './features/FeatureSettings';
import { OffsiteBackupSettings } from './offsite-backup/OffsiteBackupSettings';
import { WebAddressSettings } from './web-address/WebAddressSettings';
import { InferenceMachinesSettings } from './machines/InferenceMachinesSettings';
import { ConnectorsSettings } from './connectors/ConnectorsSettings';
import { NotificationSettings } from './notifications/NotificationSettings';
import { MemorySettings } from './personalization/MemorySettings';
import { LanguageSettings } from './personalization/LanguageSettings';
import { KeyboardSettings } from './shortcuts/KeyboardSettings';
import { useT } from '../i18n';
import { SETTINGS_SECTION_ALIASES } from '../routes';
import { closeFocusTarget } from '../settings-focus';
import { afterLayoutSettles, pickFocusable } from '../focus-utils';
import { isCoarsePointerDevice } from '../composer-focus';
import '../i18n/settings';
import type { MessageKey, Translate } from '../i18n';

type Item = [id: string, label: string, keywords?: string];
type Group = { name: string; items: Item[]; admin?: boolean };

const GROUP_KEYS: Record<string, MessageKey> = { 'Personal': 'settings.group.personal', 'Account and connections': 'settings.group.account', 'Server administration': 'settings.group.admin' };

/** The groups in the interface language (#231). Search keeps the English name and keywords too,
 *  so a task word typed in either language still finds its page. */
function localiseGroups(groups: Group[], t: Translate): Group[] {
  return groups.map((g) => ({ ...g, name: GROUP_KEYS[g.name] ? t(GROUP_KEYS[g.name]) : g.name, items: g.items.map(([id, label, keywords = '']): Item => {
    const own = t(`settings.section.${id}` as MessageKey);
    const ownKeywords = t(`settings.keywords.${id}` as MessageKey);
    return [id, own.startsWith('settings.') ? label : own, [keywords, ownKeywords.startsWith('settings.') ? '' : ownKeywords, own === label ? '' : label.toLowerCase()].filter(Boolean).join(' ')];
  }) }));
}

// Settings is two areas (#226): Personal (what you do for yourself) and Server administration
// (admin-only, visually separate). Section IDs are preserved for saved places and links; new
// pages got new IDs, and SECTION_ALIASES maps the old ones that moved. Keywords make search find a
// page by the task ("export", "backups", "connected apps") rather than only by its title.
const PERSONAL: Group[] = [
  { name: 'Personal', items: [
    ['appearance', 'Appearance and language', 'theme dark light accent font density motion layout locale date number format language'],
    ['keyboard', 'Keyboard and input', 'shortcuts keys enter send newline hotkeys'],
    ['personalization', 'Assistant and style', 'personalization response style tone length emoji headings custom instructions language'],
    ['memory', 'Memory', 'remember facts forget clear project memory diary'],
    ['notifications', 'Notifications', 'alerts browser approval reply finished'],
    ['data', 'Your data and privacy', 'data controls export import delete retention archived chats'],
    ['usage', 'Usage', 'activity tokens replies statistics'],
  ] },
  { name: 'Account and connections', items: [
    ['profile', 'Account', 'profile name email'],
    ['security', 'Security and login', 'passkeys sessions sign out app passwords'],
    ['diary', 'Diary and storage', 'diary journal storage nextcloud webdav'],
    ['connectors', 'Connected apps', 'connectors google drive customise plugins skills permissions'],
    ['providers', 'AI providers', 'openai endpoint api key provider'],
  ] },
];

// Deployment-wide. The navigation hides these from members, but that is
// presentation only — the server independently returns 403 on the routes
// behind them (users, model mutations, shared providers), so hiding the entry
// is a courtesy, never the access control.
const ADMIN: Group = { name: 'Server administration', admin: true, items: [
  ['users', 'Users', 'members invite accounts'],
  ['models', 'Models and routing', 'model tuning auto routing download gguf decision service sensitivity'],
  ['machines', 'Inference machines', 'machines machine pi raspberry rock lan tailscale remote host embedding reranker decision'],
  ['address', 'Web address', 'deployment domain url https'],
  ['features', 'Features', 'deployment feature flags operator'],
  ['experimental', 'Experimental', 'deployment preview'],
  ['backups', 'Backups', 'offsite backup restore google drive s3'],
  ['status', 'Service status', 'health mcp inference status'],
  ['capabilities', 'Capabilities (status)', 'tools retrieval report'],
] };

/** Old section IDs that moved: saved places and links resolve to the new home. */
export const SECTION_ALIASES: Record<string, string> = SETTINGS_SECTION_ALIASES;
export function resolveSection(id: string | null | undefined): string | null {
  if (typeof id !== 'string' || !id) return null;
  return SECTION_ALIASES[id] ?? id;
}

/** Search matches the page name or its task keywords, case-insensitively. */
export function filterGroups<G extends { items: Item[] }>(groups: G[], query: string): G[] {
  const q = query.trim().toLowerCase();
  return groups.map((g) => ({ ...g, items: q ? g.items.filter(([, label, keywords = '']) => label.toLowerCase().includes(q) || keywords.includes(q)) : g.items }));
}

/** #2468: the keyword that put a section in the list when its name does not hold the query (the whole word, or the query itself when it
 *  spans several words); null when the name matches or nothing is searched. */
export function matchedKeyword(label: string, keywords: string | undefined, query: string): string | null {
  const q = query.trim().toLowerCase();
  if (!q || label.toLowerCase().includes(q) || !keywords?.includes(q)) return null;
  return keywords.split(/\s+/).find((word) => word.includes(q)) ?? q;
}

// Each section has its own symbol; names resolve through ShellIcon's Lucide map.
const ICONS: Record<string, string> = { ...Object.fromEntries(['profile','security','appearance','personalization','capabilities','diary','providers','usage','data','planned','users','models','machines','status','features','backups','address','connectors'].map(id => [id, id])), keyboard: 'keyboard', memory: 'memory', notifications: 'bell' };

// Kept in step with the single-pane breakpoint in shell-v2.css.
const PHONE = '(max-width: 820px)';
// layout-mode.js narrows a forced "mobile" preview by capping #root's width (noevia.css), not
// the CSS viewport a desktop browser reports — so matchMedia alone misses it and the two-pane
// desktop grid renders inside that column with the detail pane squeezed off screen. Honour the
// forced layout the same way the stylesheet does.
const phone = () => typeof window !== 'undefined' && (window.matchMedia(PHONE).matches || document.documentElement.dataset.layout === 'mobile');

export type SettingsSection = 'general' | 'usage' | 'models' | 'connectors' | 'keyboard' | 'data' | 'notifications' | 'memory' | 'status' | 'diary';

export function SettingsShell(props: SettingsViewProps & {initialSection?:SettingsSection|string;onSection?:(id:string,opts?:{replace?:boolean})=>void;appearanceStatus?:string; appearanceError?:boolean; retryAppearance?:()=>void; onClose:()=>void; onClosing?:()=>void; onStartChat?:(prompt:string)=>void; onOpenArchived?:()=>void; onOpenDiary?:()=>void; theme:'light'|'dark'; onTheme:(theme:'light'|'dark')=>void; preference?:'light'|'dark'|'system'; onPreference?:(preference:'light'|'dark'|'system')=>void; opener?: { current: HTMLElement | null }}) {
  // 'general' is the historical name for the first page; it now opens Appearance. Anything that is
  // not a section name (a click event handed through by mistake) counts as no choice.
  const named = typeof props.initialSection === 'string' && props.initialSection !== 'general' ? resolveSection(props.initialSection) : null;
  const [section, setSection] = useState<string>(named || 'appearance');
  // Phones show the list and a page as two screens; a named section opens straight on its page.
  const [view, setView] = useState<'list' | 'detail'>(() => named || !phone() ? 'detail' : 'list');
  // Back/Forward between Settings sections (#359): App hands the section from the address bar back
  // in. The same value echoing back from our own report is a no-op.
  const requested = typeof props.initialSection === 'string' && props.initialSection ? resolveSection(props.initialSection === 'general' ? 'appearance' : props.initialSection) : null;
  const sectionNow = useRef(section);
  sectionNow.current = section;
  // #2505: whether the section the pane is on was reached by the search being typed (see `open` below).
  const searchStep = useRef(false);
  useEffect(() => {
    if (!requested || requested === sectionNow.current) return;
    searchStep.current = false;  // Back or Forward put the person somewhere: the next move of the search is a step of its own
    setSection(requested);
    setView('detail');
  }, [requested]);
  const [closing, setClosing] = useState(false);
  const [query, setQuery] = useState('');
  const [isAdmin, setIsAdmin] = useState(false);
  const [profileKnown, setProfileKnown] = useState(false);
  const [profileError, setProfileError] = useState(false);
  const [profileAttempt, setProfileAttempt] = useState(0);
  const t = useT();
  const stage = useRef<HTMLElement>(null);
  // #2401: whether the last input inside Settings was the keyboard. Focus the shell moves into the detail panel after a tap, a
  // click or a deep link is not the person's own, so it draws no frame; after a key press (Enter on a list row) it keeps one.
  const keyboardInput = useRef(false);
  const pendingInitialNavFocus = useRef<HTMLElement | null>(null);
  const onClose = useRef(props.onClose);
  onClose.current = props.onClose;

  // Settings takes the chat's place rather than floating over it: focus moves in, and goes back
  // to whatever opened it when it leaves.
  //
  // #401: reading `document.activeElement` here (on mount) is too late for a caller that unmounts
  // its own trigger in the same commit that opens Settings (the account menu closes its popover
  // — including the "Settings" button just clicked — via the same batched update that sets
  // Settings open, so by the time this effect runs the trigger is already gone and activeElement
  // has already reverted to <body>). The opener is captured by the caller instead, before that
  // happens, and handed down; `document.activeElement` remains the fallback for callers (the
  // `⌘,` shortcut) that never captured one. If neither is usable any more, land on the composer —
  // the one control guaranteed to exist in every view Settings can be opened from.
  const opener = props.opener;
  useEffect(() => {
    const previous = opener?.current ?? (document.activeElement as HTMLElement | null);
    // The current section first (#374): a combined selector list would match whichever comes
    // first in the document, so a direct link to /settings/keyboard focused Appearance instead.
    const root = stage.current;
    const current = root?.querySelector<HTMLElement>('.settings-navigation nav [aria-current="page"]');
    const first = root?.querySelector<HTMLElement>('.settings-navigation nav button');
    const target = current ?? first;
    target?.focus({ preventScroll: true });
    // An admin deep link can mount before the profile reveals its nav entry. Remember the
    // temporary first-row focus so it can follow the requested section when it appears.
    // The narrow layout moves focus into the detail pane in its own effect below. Once
    // focus leaves this row, even if it later returns, the user owns its position.
    let cancelPendingFocus: (() => void) | null = null;
    if (!current && target && !phone() && document.activeElement === target) {
      pendingInitialNavFocus.current = target;
      cancelPendingFocus = () => {
        if (pendingInitialNavFocus.current === target) pendingInitialNavFocus.current = null;
      };
      target.addEventListener('blur', cancelPendingFocus, { once: true });
    }
    return () => {
      if (target && cancelPendingFocus) target.removeEventListener('blur', cancelPendingFocus);
      if (pendingInitialNavFocus.current === target) pendingInitialNavFocus.current = null;
      // #401 reopened: at the narrow nav/detail width, opening Settings from the account menu
      // collapses the sidebar drawer (Sidebar.tsx's own `openSettings` calls `setExpanded(false)`
      // before handing off) and it stays collapsed — the drawer does not reopen on its own when
      // Settings closes — so `previous` (the account trigger) can be `.isConnected` and still
      // unfocusable (`display: none`, per `noevia.css`'s `.sidebar:not(.is-expanded)` rule at
      // <=519px) for the rest of the session. Re-querying the DOM at close time (instead of only
      // the two things captured at mount) lets the fallback notice a drawer that *did* become
      // visible again by the time Settings actually unmounts, and fall through when it did not.
      // `afterLayoutSettles` waits a frame (with a timer fallback for a hidden tab, where rAF
      // never fires) so this reads the drawer's class toggle after it has actually taken visual
      // effect, not mid-commit.
      //
      // `.nav-drawer-toggle` ("Open navigation") sits outside the drawer it opens — it stays
      // mounted and visible at the same <=519px width the drawer collapses at, in every view
      // Settings can be opened from, since Sidebar (and its toggle) never unmounts — so it is
      // the right narrow-width fallback: a real, always-native-focusable `<button>`, not a
      // heading (`.app-main h1`/`h2` report a real layout box but a `tabIndex` of `-1` — a
      // `<h1>` with no `tabindex` is never a valid focus target; `isFocusable` in `focus-utils.ts`
      // now rejects it, so it never quietly failed here again). At >519px `.nav-drawer-toggle`
      // itself is `display:none` (`noevia.css`), so `isFocusable` skips it there and this still
      // falls through past it correctly. The composer is the last resort, guaranteed to exist in
      // every view Settings opens from — but never on a coarse pointer (touch): programmatically
      // focusing a text field there pops the on-screen keyboard over whatever the person just
      // closed Settings to look at, a worse outcome than leaving focus on `<body>` (same tradeoff
      // `ChatView.tsx`'s `isCoarsePointerDevice` guard already makes for #435).
      afterLayoutSettles(() => {
        // #962: input is live again from close start, so a click during the exit (say, reopening
        // the account menu) already put focus somewhere; do not pull it back to the opener.
        const now = document.activeElement;
        if (now && now !== document.body && now.isConnected) return;
        const fallback = pickFocusable<HTMLElement>(
          document.querySelector<HTMLElement>('.account-trigger'),
          document.querySelector<HTMLElement>('.nav-drawer-toggle'),
          isCoarsePointerDevice() ? null : document.querySelector<HTMLElement>('.composer-input'),
        );
        closeFocusTarget(previous, fallback)?.focus({ preventScroll: true });
      });
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Leaving plays the exit spring, then hands control back (#951). A reopen mid-exit mounts a new
  // Settings (App bumps its key), so this one's late finish must not close its successor: `live`
  // is cleared on unmount. A second close while closing does nothing, and the exit is raced
  // against a timeout because a background tab never runs animation frames.
  const live = useRef(true);
  useEffect(() => { live.current = true; return () => { live.current = false; }; }, []);
  const closingRef = useRef(false);
  // The inert release (below): close() calls it early (#962), unmount too; a second call is a no-op.
  const releaseInert = useRef<() => void>(() => {});
  const onClosing = useRef(props.onClosing);
  onClosing.current = props.onClosing;
  const close = useCallback(() => {
    if (closingRef.current) return;
    closingRef.current = true;
    // Forget Settings as the place to return to at once, not after the exit animation: a reload
    // during the exit reopened it (found by qa/google-drive, 2026-09-19).
    onClosing.current?.();
    setClosing(true);
    const node = stage.current, scrim = node?.previousElementSibling ?? null;
    // #962: hand input back at close start, not after the exit spring: the exiting window and
    // scrim stop catching the pointer now (before React re-renders .is-closing) and the app
    // behind stops being inert, so a click straight after closing is not lost.
    for (const el of [node, scrim]) if (el instanceof HTMLElement) el.style.pointerEvents = 'none';
    releaseInert.current();
    const exited = Promise.all([exitMotion(node, 'dialog'), exitMotion(scrim, 'fade')]);
    const timeout = new Promise<void>((resolve) => window.setTimeout(resolve, 400));
    void Promise.race([exited, timeout]).then(() => { if (live.current) onClose.current(); });
  }, []);

  // #951: a real modal. While Settings is open everything behind it is inert, so focus and
  // pointer input stay in the window; the opener gets focus back on unmount (above).
  useEffect(() => {
    const behind = [...document.querySelectorAll<HTMLElement>('.app-main, .app .sidebar, .app .nav-drawer-toggle, .stats-bar, .noevia-inspector')].filter((el) => !el.contains(stage.current));
    for (const el of behind) el.setAttribute('inert', '');
    const release = () => { for (const el of behind.splice(0)) el.removeAttribute('inert'); };
    releaseInert.current = release;
    return release;
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented) return;
      const t = e.target as HTMLElement | null;
      if (t?.closest('dialog, [role="menu"], [role="listbox"]')) return;
      e.preventDefault();
      close();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [close]);

  useEffect(() => {
    let live = true;
    setProfileError(false);
    fetchProfile()
      .then((p) => { if (live) { setIsAdmin(p.user.role === 'admin'); setProfileKnown(true); } })
      .catch(() => { if (live) { setProfileError(true); setProfileKnown(true); } });
    return () => { live = false; };
  }, [profileAttempt]);

  const groups: Group[] = useMemo(() => localiseGroups([...PERSONAL, ...(isAdmin ? [ADMIN] : [])], t), [isAdmin, t]);

  useEffect(() => {
    if (!profileKnown || !pendingInitialNavFocus.current) return;
    const temporary = pendingInitialNavFocus.current;
    pendingInitialNavFocus.current = null;
    // Profile loading must not pull focus away from a control the user reached meanwhile.
    if (document.activeElement !== temporary || phone()) return;
    const current = stage.current?.querySelector<HTMLElement>('.settings-navigation nav [aria-current="page"]');
    if (current && current !== temporary) current.focus({ preventScroll: true });
  }, [profileKnown, groups]);

  // A member who was viewing an admin section (or a stale saved section) must
  // not be left staring at an empty pane.
  useEffect(() => {
    // Wait for the profile: admin sections appear only once the role is known.
    // Reported as a redirect (#359): the address bar replaces the unavailable section rather than
    // adding a history entry, or Back would land on it and bounce straight forward again.
    if (profileKnown && !groups.some((g) => g.items.some(([id]) => id === section))) { setSection('appearance'); props.onSection?.('appearance', { replace: true }); }
  }, [groups, section, profileKnown]);

  const titleId = useId();
  const title = groups.flatMap(g => g.items).find(([id]) => id === section)?.[1] || t('settings.title');
  const filtered = filterGroups(groups, query);
  // #2505: one search is one place in the history. The first section the query moves the pane to adds a step (Back returns to the
  // section the person was on); the sections the query passes through while it is typed replace that step. A click, or clearing the
  // search, starts a new place.
  const open = (id: string) => { searchStep.current = false; setSection(id); props.onSection?.(id); setView('detail'); };
  // #2458: while a search narrows the list, the detail pane follows it: one section left opens it, and when the open section
  // is filtered out the first remaining one opens. Clearing the search leaves the pane where it is. On a phone the list and the
  // detail are separate views, so nothing moves under the person.
  useEffect(() => {
    if (!query.trim()) { searchStep.current = false; return; }
    if (phone()) return;
    const ids = filtered.flatMap((g) => g.items.map(([id]) => id));
    if ((ids.length === 1 || (ids.length > 1 && !ids.includes(section))) && ids[0] !== section) {
      setSection(ids[0]);
      props.onSection?.(ids[0], searchStep.current ? { replace: true } : undefined);  // #2468: the address follows, as for a click; #2505: one step per search
      searchStep.current = true;
    }
  }, [query]);
  // On narrow screens the navigation disappears. Move focus into the new page
  // so keyboard and screen-reader users do not lose their place.
  useEffect(() => {
    if (view !== 'detail') return;
    stage.current?.querySelector('.settings-detail-scroll')?.scrollTo(0, 0);
    if (phone()) {
      const panel = stage.current?.querySelector<HTMLElement>('.settings-detail-scroll');
      if (panel && !keyboardInput.current) panel.dataset.quietFocus = '';
      panel?.focus({ preventScroll: true });
    }
  }, [section, view]);
  const showList = () => {
    setView('list');
    window.requestAnimationFrame(() => stage.current?.querySelector<HTMLElement>('[aria-current="page"]')?.focus({ preventScroll: true }));
  };
  const clearSearch = () => { setQuery(''); stage.current?.querySelector<HTMLInputElement>('.settings-search input')?.focus(); };
  // Report the opening page too, so a reload returns to the page you were reading and not
  // to the top of the list (user review of `ab2720a`, 2026-09-18).
  const report = props.onSection;
  useEffect(() => { report?.(section); }, [report, section]);

  // #951: Settings is a window over the dimmed app; the scrim closes it like Escape does.
  // #951: the window and its scrim spring in on mount (motion/); CSS holds their resting look.
  useEffect(() => {
    const node = stage.current;
    if (!node || !window.matchMedia?.('(min-width: 701px)').matches) return;
    void enterMotion(node.previousElementSibling, 'fade');
    void enterMotion(node, 'dialog');
  }, []);
  return <><div className={`settings-scrim${closing ? ' is-closing' : ''}`} aria-hidden="true" onClick={close}/>
  <section ref={stage} className={`settings-stage${closing ? ' is-closing' : ''}`} data-view={view} role="dialog" aria-modal="true" aria-labelledby={titleId}
    onKeyDownCapture={() => { keyboardInput.current = true; }} onPointerDownCapture={() => { keyboardInput.current = false; }}>
    <aside className="settings-navigation">
      <div className="settings-nav-head">
        {/* #305: the old "Back to app" button here duplicated the X (both closed Settings). It
            is gone — the mobile drill-in's own back is the "All settings" chevron in the detail
            header below (.settings-list-back), which already only appears when there is a
            section to step back to; X (here in list view, in the detail header otherwise) is
            the only close. */}
        <h1 className="settings-nav-title" id={titleId}>{t('settings.title')}</h1>
        {/* The section list (mobile only) hides the detail pane's Close button along with the
            rest of the detail pane, so it needs its own — still the same single close action. */}
        {view === 'list' && <CloseButton onClick={close} label={t('settings.close')}/>}
      </div>
      <div className="settings-search"><ShellIcon name="search" size={16} tone="decorative"/><input aria-label={t('settings.search')} placeholder={t('settings.search')} value={query} onChange={e => setQuery(e.target.value)}/>{query && <button className="settings-search-clear" onClick={clearSearch} aria-label={t('settings.clearSearchLabel')}><ShellIcon name="close" size={16}/></button>}</div>
      {profileError && <p className="route-note" role="alert">{t('settings.accessError')} <button className="popup-tab" onClick={() => setProfileAttempt(n => n + 1)}>{t('settings.retryAccess')}</button></p>}
      <nav aria-label={t('settings.categories')}>
        {filtered.map(g => g.items.length > 0 && <section key={g.name} className={g.admin ? 'settings-nav-admin' : undefined} aria-label={g.name}>
          {g.name && <h2>{g.name}{g.admin && <small className="settings-nav-badge">{t('settings.adminsOnly')}</small>}</h2>}
          {g.items.map(([id, label, keywords]) => { const hint = matchedKeyword(label, keywords, query); return <button key={id} aria-current={section === id ? 'page' : undefined} aria-describedby={hint ? `settings-match-${id}` : undefined} className={section === id ? 'is-active' : ''} onClick={() => open(id)}>
            {/* #2468: the hint is the button's description, not part of its name, so the name stays the section's. */}
            <ShellIcon name={ICONS[id] || 'settings'} size={17}/><span>{label}{hint && <small id={`settings-match-${id}`} className="settings-nav-match" aria-hidden="true">{hint}</small>}</span><ShellIcon name="chevron-right" size={16}/>
          </button>; })}
        </section>)}
        {filtered.every(g => !g.items.length) && <div className="settings-search-empty" role="status"><strong>{t('settings.noMatch')}</strong><p>{t('settings.noMatchHint')}</p><button className="btn btn-secondary" onClick={clearSearch}>{t('settings.clearSearch')}</button></div>}
      </nav>
    </aside>
    <section className="settings-detail" aria-label={title}>
      <header>
        <button className="shell-icon-button settings-list-back" onClick={showList} aria-label={t('settings.allSettings')}><ShellIcon name="chevron-left"/></button>
        <span>{title}</span>
        {/* Mounted only in detail view: the list view renders its own (#305), so exactly one
            "Close settings" button ever exists — no ambiguity for queries or assistive tech. */}
        {view === 'detail' && <CloseButton onClick={close} label={t('settings.close')}/>}
      </header>
      <div className="settings-detail-scroll" key={section} tabIndex={-1} aria-label={title}
        onKeyDown={(e) => { if (e.target === e.currentTarget) delete e.currentTarget.dataset.quietFocus; }} onBlur={(e) => { if (e.target === e.currentTarget) delete e.currentTarget.dataset.quietFocus; }}>
        <SettingsPanelBoundary>
        {['security', 'users', 'diary', 'providers', 'models', 'status'].includes(section) ? (
          <SettingsView {...props} section={section} onOpenSection={open} adminConfirmed={profileKnown && isAdmin}/>
        ) : section === 'profile' ? (
          <ProfileSettings />
        ) : section === 'appearance' ? (
          <><AppearanceSettings isAdmin={isAdmin} theme={props.theme} onTheme={props.onTheme} preference={props.preference} onPreference={props.onPreference} appearanceStatus={props.appearanceStatus}
            appearanceError={props.appearanceError} retryAppearance={props.retryAppearance} /><LanguageSettings onOpen={open}/></>
        ) : section === 'keyboard' ? (
          <KeyboardSettings />
        ) : section === 'memory' ? (
          <MemorySettings onOpenDiary={props.onOpenDiary} />
        ) : section === 'notifications' ? (
          <NotificationSettings />
        ) : (section === 'features' || section === 'experimental') && isAdmin ? (
          <FeatureSettings key={section} experimental={section === 'experimental'} isAdmin={isAdmin} />
        ) : section === 'machines' && isAdmin ? (
          <InferenceMachinesSettings/>
        ) : section === 'address' && isAdmin ? (
          <WebAddressSettings/>
        ) : section === 'backups' && isAdmin ? (
          <OffsiteBackupSettings />
        ) : section === 'connectors' ? (
          <ConnectorsSettings isAdmin={isAdmin} onStartChat={props.onStartChat}/>
        ) : section === 'capabilities' && isAdmin ? (
          <CapabilitiesSettings />
        ) : section === 'personalization' ? (
          <PersonalizationSettings onOpen={open} />
        ) : section === 'data' ? (
          <DataSettings onManageArchived={props.onOpenArchived} />
        ) : section === 'usage' ? (
          <UsageView/>
        ) : null}
        </SettingsPanelBoundary>
      </div>
    </section>
  </section></>;
}
