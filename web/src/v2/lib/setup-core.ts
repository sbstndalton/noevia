// The few pure parts of the setup rules that the first paint needs (the session gate and the setup-status read). They hold no words, so they
// import no translation area: the wizard's own words (lib/setup-model.ts, which re-exports these) load with the wizard.
import type { SetupStep } from '../../shared/setup-progress';

/** Fresh = a brand-new server (the first administrator). Resume = an administrator who left setup unfinished. Invited = a member who has not finished their own start. */
export type WizardMode = 'fresh' | 'resume' | 'invited';
export type WizardStep = 'welcome' | 'account' | SetupStep | 'done';

/** What /api/setup/status said. Only an explicit `configured: false` means setup is needed; a missing or unreadable answer never opens the wizard. */
export type SetupNeed = 'needed' | 'done' | 'unknown';

export function setupNeed(status: unknown): SetupNeed {
  if (!status || typeof status !== 'object') return 'unknown';
  const configured = (status as { configured?: unknown }).configured;
  return configured === false ? 'needed' : configured === true ? 'done' : 'unknown';
}

/** The mode for an account that is signed in but has not finished its start. Members never see deployment-wide steps. */
export function modeForUser(role: 'admin' | 'member'): WizardMode {
  return role === 'member' ? 'invited' : 'resume';
}
