import type { Space } from '../../shared/spaces-api';
import type { Specialist } from '../../shared/specialists-api';
import { COWORKER_BRIEF_MAX, COWORKER_GLYPH_MAX, COWORKER_NAME_MAX, type FormProblem } from '../../shared/coworker-form';
import { t, tPlural } from '../i18n';
import '../i18n/spaces';

// Coworkers in v2: fixed wording and small pure rules, no React and no network. As in lib/spaces-model.ts, a server refusal is read only for its stable code.

export const coworkerSaveFailed = (): string => t('spaces.cw.saveFailed');
export const coworkerDeleteFailed = (): string => t('spaces.cw.deleteFailed');
export const coworkerLoadFailed = (): string => t('spaces.cw.loadFailedTitle');

export function formProblemText(p: FormProblem): string {
  switch (p) {
    case 'name-empty': return t('spaces.cw.nameEmpty');
    case 'name-long': return t('spaces.cw.nameLong', { max: COWORKER_NAME_MAX });
    case 'brief-long': return t('spaces.cw.briefLong', { max: COWORKER_BRIEF_MAX });
    case 'glyph-long': return t('spaces.cw.glyphLong', { max: COWORKER_GLYPH_MAX });
  }
}

export function saveFailureText(code: string | undefined): string {
  return code === 'specialist_limit' ? t('spaces.cw.limit') : coworkerSaveFailed();
}

/** The colours a person can pick. A coworker saved earlier with another tint still shows, in the nearest of these. */
export const TINT_CHOICES = [
  { id: 'primary', key: 'spaces.cw.tint.primary' },
  { id: 'secondary', key: 'spaces.cw.tint.secondary' },
  { id: 'success', key: 'spaces.cw.tint.success' },
  { id: 'warning', key: 'spaces.cw.tint.warning' },
] as const;

/** Colour classes for a coworker's mark (design tokens only). */
export function tintClasses(tint: string): string {
  switch (tint) {
    case 'primary': case 'info': return 'bg-selected text-brand';
    case 'success': return 'bg-selected text-success';
    case 'warning': case 'tertiary': return 'bg-selected text-warning';
    default: return 'bg-selected text-fg-muted';
  }
}

/** What a coworker may do, in one line: the Spaces it can write to and the default one. */
export function statusLine(c: Pick<Specialist, 'spaces' | 'defaultSpace'>, spaces: readonly Pick<Space, 'id' | 'name'>[] | null): string {
  if (c.spaces.length === 0) return t('spaces.cw.noWrite');
  const base = tPlural('spaces.cw.canWrite', c.spaces.length);
  const name = c.defaultSpace ? spaces?.find((s) => s.id === c.defaultSpace)?.name : undefined;
  return name ? t('spaces.cw.withDefault', { base, name }) : base;
}
