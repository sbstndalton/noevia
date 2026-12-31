// Shared sky-and-dots wrapper for /next pages outside NextMenuPage (Projects, Spaces, Assistants).
import type { ReactNode } from 'react';
import { useBehindHer } from '../lib/dots/shown';
import { Sky } from './Sky';
import { SkyRoom } from './sky-room';
import './menu/menu.css';

export function NextGround({ own, children }: { own?: 'code' | 'boat'; children: ReactNode }) {
  const her = useBehindHer();
  return <div className="nxm-ground"><Sky picture={own ?? her.picture} works={!own && her.works} calm={!own && !!her.between} /><SkyRoom.Provider value>{children}</SkyRoom.Provider></div>;
}
