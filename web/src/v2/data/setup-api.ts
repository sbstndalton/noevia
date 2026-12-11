import { setupStatus } from '../../shared/api';
import { setupNeed, type SetupNeed } from '../lib/setup-core';

// B3: the one read that decides whether the first-run wizard may be shown. It is the same GET /api/setup/status classic
// reads on every page load. Anything other than an explicit `configured: false` (a failed read, an empty answer, a page
// that is not JSON) counts as "not needed": a wrong guess must never put a set-up server back into setup.

export interface SetupState { need: SetupNeed; publicOrigin: string }

export async function readSetupState(): Promise<SetupState> {
  try {
    const status = await setupStatus();
    const origin = status && typeof (status as { publicOrigin?: unknown }).publicOrigin === 'string' ? status.publicOrigin : '';
    return { need: setupNeed(status), publicOrigin: origin };
  } catch {
    return { need: 'unknown', publicOrigin: '' };
  }
}
