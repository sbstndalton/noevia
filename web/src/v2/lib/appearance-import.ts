import { apiFetch } from '../../shared/api';
import { safeLocal } from '../../shared/safe-storage';
import type { ThemeChoice } from '../shell/theme';

// B4: classic saves each account's light / dark / system choice on the server (GET /api/profile/appearance). A person who has used classic and opens v2
// for the first time keeps that choice, once: v2 reads it on its first load for the account, applies it, and never looks again. A choice made in v2
// (it is saved on this device) is never overwritten. Only the light / dark / system mode carries over: classic's five colour palettes have no v2 counterpart.

const LOCAL_CHOICE_KEY = 'noevia.v2.theme';
const importedKey = (userId: string) => `noevia.v2.appearance-imported:${userId}`;
const isChoice = (v: unknown): v is ThemeChoice => v === 'light' || v === 'dark' || v === 'system';

export type ImportOutcome = 'imported' | 'already' | 'kept-local' | 'nothing-saved' | 'failed';

// One read per account at a time: the shell can mount twice while the first answer is still on its way, and each mount asks from the same effect.
const reading = new Map<string, Promise<ImportOutcome>>();

export function importAccountAppearance(userId: string, apply: (choice: ThemeChoice) => void): Promise<ImportOutcome> {
  if (!userId) return Promise.resolve('failed');
  const running = reading.get(userId);
  if (running) return running;
  const run = importOnce(userId, apply).finally(() => reading.delete(userId));
  reading.set(userId, run);
  return run;
}

async function importOnce(userId: string, apply: (choice: ThemeChoice) => void): Promise<ImportOutcome> {
  if (safeLocal.get(importedKey(userId)) !== null) return 'already';
  const done = (outcome: ImportOutcome): ImportOutcome => { safeLocal.set(importedKey(userId), '1'); return outcome; };
  if (safeLocal.get(LOCAL_CHOICE_KEY) !== null) return done('kept-local');
  let saved: unknown;
  try {
    const response = await apiFetch('/api/profile/appearance');
    if (!response.ok) return 'failed'; // asked again on the next load
    saved = await response.json();
  } catch { return 'failed'; }
  // A choice made in v2 while the answer was on its way wins.
  if (safeLocal.get(LOCAL_CHOICE_KEY) !== null) return done('kept-local');
  if (saved === null) return done('nothing-saved');
  const theme = (saved as { theme?: unknown } | null)?.theme;
  if (!isChoice(theme)) return 'failed';
  apply(theme);
  return done('imported');
}
