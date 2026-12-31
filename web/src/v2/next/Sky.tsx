// The dots behind every page of the next front end.
// Switched off, nothing of the engine or canvas is loaded: only the switch is read here.
import { Component, lazy, Suspense, type ReactNode } from 'react';
import { useMovingBackground } from '../lib/moving-background';
import type { TaskRow } from '../data/novie-tasks';
import type { TaskItem } from '../lib/dots/engine';
import type { SceneName } from '../lib/dots/pictures';

/** `moon`: the Diary's alone. `last`: whatever stood on the page before. */
export type SkyPicture = SceneName | 'moon' | 'last';
export interface SkyProps {
  picture: SkyPicture;
  works?: boolean;
  /** It hardly moves: she writes. */
  calm?: boolean;
  /** Open task row: resolved inside SkyBehind so pages do not import dots/steps when dots are off. */
  task?: Pick<TaskRow, 'state' | 'why' | 'step'> | null;
  tasks?: readonly TaskItem[];
  done?: readonly string[];
  known?: boolean;
  asks?: boolean;
}

const SkyBehind = lazy(() => import('./SkyBehind'));

class OnlyForTheEye extends Component<{ children: ReactNode }, { broken: boolean }> {
  state = { broken: false };
  static getDerivedStateFromError(): { broken: boolean } { return { broken: true }; }
  render() { return this.state.broken ? null : this.props.children; }
}

export function Sky(props: SkyProps) {
  const on = useMovingBackground();
  if (!on) return null;
  return (
    <OnlyForTheEye>
      <Suspense fallback={null}>
        <SkyBehind {...props} />
      </Suspense>
    </OnlyForTheEye>
  );
}
