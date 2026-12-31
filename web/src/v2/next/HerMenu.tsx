// Her menu in the next front end, now backed by the per-place side bar (next/side).
// On a phone it slides in from the left and covers the whole screen with living legible frost.
// On a wide screen it renders at 236 px beside the page.
import { useT } from '../i18n';
import '../i18n/common';
import '../i18n/next';
import '../i18n/shell';
import type { Surface } from '../shell/routes';
import type { Workspace, WorkspaceId } from '../data/workspaces';
import type { PhoneMenuState } from '../shell/use-phone-menu';
import { sidePlaceOf } from './side/model';
import { NextLogo } from './NextLogo';
import { NextSideBar, placeHeading } from './side/NextSideBar';
import './frame.css';

export interface HerLinesProps {
  /** Noevia is Novie's: the lines that are hers are there. */
  hers: boolean;
  /** She isn't unlocked here, or nobody knows: nothing of hers is named, only where it is. */
  locked: boolean;
  page: Surface | null;
  /** The address behind the page. */
  sub: readonly string[];
  app: WorkspaceId | null;
  /** What this account has. */
  places: { screen: boolean; place: boolean; projects: boolean; spaces: boolean; assistants: boolean; agents: boolean; code?: boolean };
  /** The other apps that answer. */
  apps: readonly Workspace[];
  /** Waiting counts for the desktop side-bar switcher (tasks gated on unlocked, code always visible). */
  tasksCount?: number | null;
  codeCount?: number | null;
  codeUnknown?: boolean;
  /** At the side of a wide screen: what stands in the groups above isn't said twice. */
  side?: boolean;
  /** The drawer closes when a line is taken. */
  onGo?: () => void;
}

export function HerLines(props: HerLinesProps) {
  return <NextSideBar {...props} />;
}

/** The phone's whole-screen frosted sheet. Finger, focus, Tab and Escape are the shell's (use-phone-menu.ts). */
export function HerMenu({ menu, lines }: { menu: PhoneMenuState; lines: HerLinesProps }) {
  const t = useT();
  const place = sidePlaceOf(lines.page, lines.sub, lines.app, lines.hers);
  const label = placeHeading(place, t, lines.hers);
  return (
    <div className="nx-menu" data-open={menu.open ? 'true' : undefined} data-next-menu="" data-side-place={place}>
      <div ref={menu.shade} className="nx-menu-veil" aria-hidden="true" onClick={() => menu.show(false)} />
      <div
        ref={menu.panel}
        className="nx-menu-panel"
        data-sky-glass={menu.open ? 'thick' : undefined}
        data-sky-sheet={menu.open ? '' : undefined}
        tabIndex={-1}
        inert={!menu.open}
        role={menu.open ? 'dialog' : undefined}
        aria-modal={menu.open || undefined}
        aria-label={label}
      >
        {menu.mounted ? <NextSideBar {...lines} phone onClose={() => menu.show(false)} /> : <div className="nx-brand nx-side-brand" aria-hidden="true"><NextLogo size={32} /></div>}
      </div>
    </div>
  );
}
