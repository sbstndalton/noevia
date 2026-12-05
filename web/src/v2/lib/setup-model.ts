// Rules for the v2 first-run and guided-start screens: pure, no React and no network, so they are unit-tested.
// Classic's SetupWizard.tsx and AuthGate.tsx decide the same things; the step ids are classic's own because the server
// keeps "which steps this account has passed" under those names (setup-progress.ts), so either UI resumes the other.
import { classifyOrigin } from '../../shared/browser-support';
import type { SetupStep } from '../../shared/setup-progress';
import { plainError } from './errors';
import { newPasswordProblem } from './get-in-model';
import '../i18n/setup';
import { t } from '../i18n';

export { setupNeed, modeForUser } from './setup-core';
export type { SetupNeed, WizardMode, WizardStep } from './setup-core';
import type { WizardMode, WizardStep } from './setup-core';

/** Which optional steps this server and browser offer. */
export interface Offers { backup: boolean; passkey: boolean }

/** The steps a person walks through, in order. Welcome and account only exist for the first administrator. Members skip the AI service step (an administrator manages those). */
export function stepsFor(mode: WizardMode, offers: Offers): WizardStep[] {
  const optional: WizardStep[] = ['provider', 'diary', ...(offers.backup && mode !== 'invited' ? ['backup' as const] : []), 'prefs', ...(offers.passkey ? ['passkey' as const] : [])];
  const steps = mode === 'invited' ? optional.filter((s) => s !== 'provider') : optional;
  return mode === 'fresh' ? ['welcome', 'account', ...steps] : steps;
}

/** The step a resumed wizard opens at when the record of passed steps cannot be read: the first one the server does not already show as done. */
export function guessResumeStep(mode: 'resume' | 'invited', diaryEnabled: boolean): SetupStep {
  if (mode === 'resume') return 'provider';
  return diaryEnabled ? 'prefs' : 'diary';
}

export const stepTitle = (step: WizardStep): string => t(`setup.title.${step}` as const);

/** What the web address box says about what the person typed, in plain words. `bad` blocks the form. */
export function originAdvice(origin: string): { tone: 'good' | 'note' | 'bad'; text: string } {
  switch (classifyOrigin(origin.trim())) {
    case 'public-https': return { tone: 'good', text: t('setup.origin.good') };
    case 'loopback': return { tone: 'note', text: t('setup.origin.loopback') };
    case 'private-lan-http': return { tone: 'note', text: t('setup.origin.lan') };
    default: return { tone: 'bad', text: t('setup.origin.bad') };
  }
}

export interface AccountFields { setupCode: string; origin: string; username: string; password: string }

/** The first thing wrong with the account form, in words for a person; null when it can be sent. */
export function accountProblem(f: AccountFields): string | null {
  if (!f.setupCode.trim()) return t('setup.problem.code');
  if (classifyOrigin(f.origin.trim()) === 'invalid') return originAdvice(f.origin).text;
  if (!f.username.trim()) return t('setup.problem.username');
  return newPasswordProblem(f.password);
}

/** Why creating the first account failed: a short server sentence for a person, else a fixed line. Never route names or status codes. */
export function setupErrorMessage(e: unknown): string { return plainError(e, t('setup.failed')); }

/** A named AI service the wizard offers to fill in (same presets classic's provider form has). */
export const providerPresets = (): readonly { id: string; label: string; url: string }[] => [
  { id: 'custom', label: t('setup.presetCustom'), url: '' },
  { id: 'openai', label: 'OpenAI', url: 'https://api.openai.com/v1' },
  { id: 'openrouter', label: 'OpenRouter', url: 'https://openrouter.ai/api/v1' },
  { id: 'ollama', label: 'Ollama', url: 'http://host.docker.internal:11434/v1' },
  { id: 'lmstudio', label: 'LM Studio', url: 'http://host.docker.internal:1234/v1' },
  { id: 'lemonade', label: 'Lemonade', url: 'http://host.docker.internal:13305/v1' },
  { id: 'nvidia', label: t('setup.presetNvidia'), url: 'https://integrate.api.nvidia.com/v1' },
];
