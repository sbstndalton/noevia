import { useEffect, useMemo, useState } from 'react';
import { Cpu, MoreHorizontal, Settings } from 'lucide-react';
import { cn } from '../lib/utils';
import { useIsMobile, useIsTablet } from '../lib/use-mobile';
import { useKeyboardOpen } from '../lib/use-keyboard-open';
import { usePref } from '../lib/persist';
import { TooltipProvider } from '../components/ui/tooltip';
import { Sheet, SheetContent, SheetDescription, SheetTitle } from '../components/ui/sheet';
import { Drawer, DrawerContent, DrawerDescription, DrawerTitle } from '../components/ui/drawer';
import { ScrollArea } from '../components/ui/scroll-area';
import { AccountRow, RAIL_SEARCH_EVENT, Rail, RailSections, SURFACE_META } from './Rail';
import { go, hashIsUnknownSurface, useSurface, type Surface } from './routes';
import { resolveSurface, surfaceVisible } from '../lib/unfinished-model';
import { useNavFacts } from './nav-facts';
import { useAgentsProbeSettled } from '../data/agents-availability';
import { ShellContext, type ShellState } from './shell-context';
import { SettingsDialog } from './SettingsDialog';
import { DEFAULT_APPEARANCE, useTheme } from './theme';
import { DEFAULT_LAYOUT, clearUiPrefs, useLayout } from './layout';
import { ChatSurface } from '../surfaces/Chat';
import { AgentsSurface } from '../surfaces/Agents';
import { ProjectsSurface } from '../surfaces/Projects';
import { DiarySurface } from '../surfaces/Diary';
import { EngineSurface } from '../surfaces/Engine';
import { useRadioGroupKeys } from '../lib/radio-keys';

const TABS: Surface[] = ['chat', 'agents', 'projects', 'diary'];

function SurfaceView({ surface }: { surface: Surface }) {
  switch (surface) {
    case 'agents': return <AgentsSurface />;
    case 'projects': return <ProjectsSurface />;
    case 'diary': return <DiarySurface />;
    case 'engine': return <EngineSurface />;
    default: return <ChatSurface />;
  }
}

export function AppShell() {
  useRadioGroupKeys();
  const facts = useNavFacts();
  // A surface with nothing real behind it (deep link, old bookmark, switch turned off) falls back to Chat.
  const urlSurface = useSurface();
  const surface = resolveSurface(urlSurface, facts);
  const probed = useAgentsProbeSettled();
  // Keep the address honest too: `#/agents/tasks` would otherwise open Chat with a chat id of "tasks".
  useEffect(() => {
    if ((urlSurface !== surface && (urlSurface !== 'agents' || probed)) || hashIsUnknownSurface()) window.location.replace('#/chat');
  }, [urlSurface, surface, probed]);
  // Pasting an unknown address (#/vault) into an open tab changes the hash without changing the surface.
  useEffect(() => {
    const fix = () => { if (hashIsUnknownSurface()) window.location.replace('#/chat'); };
    window.addEventListener('hashchange', fix);
    return () => window.removeEventListener('hashchange', fix);
  }, []);
  const isMobile = useIsMobile();
  const isTablet = useIsTablet();
  const keyboardOpen = useKeyboardOpen();
  const themeState = useTheme();
  const [railCollapsed, setRailCollapsed] = usePref('railCollapsed', false);
  const [inspectorOpen, setInspectorOpen] = usePref('inspectorOpen', true);
  const [historyOpen, setHistoryOpen] = useState(false);
  const [moreOpen, setMoreOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsCategory, setSettingsCategory] = useState<string | undefined>(undefined);
  const layoutState = useLayout();
  const { layout } = layoutState;

  // Settings → Layout → Right inspector default: Pinned open / Collapsed override the remembered state.
  useEffect(() => {
    if (layout.inspector === 'pinned') setInspectorOpen(true);
    else if (layout.inspector === 'collapsed') setInspectorOpen(false);
  }, [layout.inspector, setInspectorOpen]);

  // Global shortcuts (legacy parity): ⌘K search chats, ⌘, settings, ⌘⇧O new chat.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.metaKey || e.ctrlKey) || e.altKey) return;
      const k = e.key.toLowerCase();
      if (k === 'k' && !e.shiftKey) {
        e.preventDefault();
        if (isMobile) setHistoryOpen(true);
        if (railCollapsed) setRailCollapsed(false);
        window.setTimeout(() => window.dispatchEvent(new Event(RAIL_SEARCH_EVENT)), 0);
      } else if (k === ',') {
        e.preventDefault();
        setSettingsOpen(true);
      } else if (k === 'o' && e.shiftKey) {
        e.preventDefault();
        go('chat');
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [isMobile, railCollapsed, setRailCollapsed]);

  /** "Reset UI to default": stock theme, appearance, layout, rail and inspector, live and in storage. */
  const resetUi = () => {
    themeState.setTheme('system');
    themeState.setAppearance(DEFAULT_APPEARANCE);
    layoutState.setLayout(DEFAULT_LAYOUT);
    setRailCollapsed(false);
    setInspectorOpen(true);
    clearUiPrefs(window.localStorage);
  };

  // Tablet keeps the rail collapsed; the inspector closes by default on small screens.
  // On a tablet the rail starts collapsed, and its own toggle can still expand it for that visit.
  const [tabletRailOpen, setTabletRailOpen] = useState(false);
  const collapsed = isTablet ? !tabletRailOpen : railCollapsed;
  // Small screens open the inspector as a sheet on demand, so it never starts open there.
  const [smallInspector, setSmallInspector] = useState(false);
  const small = isMobile || isTablet;

  const shell: ShellState = useMemo(() => ({
    isMobile,
    isTablet,
    inspectorOpen: small ? smallInspector : inspectorOpen,
    setInspectorOpen: (open) => (small ? setSmallInspector(open) : setInspectorOpen(open)),
    openHistory: () => setHistoryOpen(true),
    openSettings: (category) => { setSettingsCategory(category); setSettingsOpen(true); },
    layout,
    setLayout: layoutState.setLayout,
  }), [isMobile, isTablet, small, smallInspector, inspectorOpen, setInspectorOpen, layout, layoutState.setLayout]);

  return (
    <TooltipProvider delayDuration={300} disableHoverableContent>
      <ShellContext.Provider value={shell}>
        <div className="flex h-dvh-shell w-full flex-col bg-bg text-fg md:flex-row">
          {!isMobile && (
            <Rail
              surface={surface}
              collapsed={collapsed}
              rail={layout.rail}
              onToggle={() => (isTablet ? setTabletRailOpen(!tabletRailOpen) : setRailCollapsed(!railCollapsed))}
              onSettings={() => setSettingsOpen(true)}
            />
          )}
          <main className="flex min-h-0 min-w-0 flex-1 flex-col">
            {/* A hidden surface's deep link waits for the Agents probe instead of flashing Chat with that link's sub-route. */}
            {urlSurface === surface || probed ? <SurfaceView key={surface} surface={surface} /> : null}
          </main>
          {isMobile && !keyboardOpen && (
            <nav aria-label="Main" className="flex h-tabbar shrink-0 items-stretch border-t border-border bg-surface pb-safe box-content">
              {TABS.filter((s) => surfaceVisible(s, facts)).map((s) => {
                const Icon = SURFACE_META[s].icon;
                return (
                  <button
                    key={s}
                    type="button"
                    onClick={() => go(s)}
                    aria-current={surface === s ? 'page' : undefined}
                    className={cn('flex flex-1 flex-col items-center justify-center gap-0.5 text-xs text-fg-subtle', surface === s && 'text-fg')}
                  >
                    <Icon className="size-5" strokeWidth={1.75} />
                    {SURFACE_META[s].label}
                  </button>
                );
              })}
              <button
                type="button"
                onClick={() => setMoreOpen(true)}
                aria-current={surface === 'engine' ? 'page' : undefined}
                className={cn('flex flex-1 flex-col items-center justify-center gap-0.5 text-xs text-fg-subtle', surface === 'engine' && 'text-fg')}
              >
                <MoreHorizontal className="size-5" strokeWidth={1.75} />
                More
              </button>
            </nav>
          )}
        </div>

        {isMobile && (
          <>
            <Sheet open={historyOpen} onOpenChange={setHistoryOpen}>
              <SheetContent side="left">
                <SheetTitle>Noevia</SheetTitle>
                <SheetDescription>History and projects</SheetDescription>
                <ScrollArea className="flex-1 px-2">
                  <RailSections surface={surface} collapsed={false} rail={layout.rail} onNavigate={() => setHistoryOpen(false)} />
                </ScrollArea>
              </SheetContent>
            </Sheet>
            <Drawer open={moreOpen} onOpenChange={setMoreOpen}>
              <DrawerContent>
                <DrawerTitle>More</DrawerTitle>
                <DrawerDescription>Engine, settings and account</DrawerDescription>
                <div className="flex flex-col gap-1 p-2">
                  <button type="button" className="flex h-11 items-center gap-3 rounded-md px-3 text-base hover:bg-hover" onClick={() => { go('engine'); setMoreOpen(false); }}>
                    <Cpu className="size-5 text-fg-muted" strokeWidth={1.75} /> Engine
                  </button>
                  <button type="button" className="flex h-11 items-center gap-3 rounded-md px-3 text-base hover:bg-hover" onClick={() => { setMoreOpen(false); setSettingsOpen(true); }}>
                    <Settings className="size-5 text-fg-muted" strokeWidth={1.75} /> Settings
                  </button>
                  <div className="border-t border-border px-3 pt-3"><AccountRow collapsed={false} onSettings={() => { setMoreOpen(false); setSettingsOpen(true); }} /></div>
                </div>
              </DrawerContent>
            </Drawer>
          </>
        )}

        <SettingsDialog open={settingsOpen} category={settingsCategory} onOpenChange={(o) => { setSettingsOpen(o); if (!o) setSettingsCategory(undefined); }} themeState={themeState} layoutState={layoutState} onResetUi={resetUi} />
      </ShellContext.Provider>
    </TooltipProvider>
  );
}
