import type { SaveFault, SaveStatus } from '../../shared/page-autosave';
import { t, tPlural } from '../i18n';
import { formatSize } from '../i18n/format';
import '../i18n/spaces';
import { PAGE_BYTES_MAX, PAGE_TITLE_MAX, SPACE_NAME_MAX } from '../../shared/spaces-limits';

// Spaces in v2: the plain-English wording and the small pure rules the screens share. No React and no network, so the node tests load this file directly.
// Every sentence here is fixed. A refusal from the server is read only for its stable `code` (and status); its message text is never shown (that text can
// name a route or carry a status line), the same rule as lib/errors.ts.

/** The title a page without one shows (and is made with). A function: the words follow the language when they are asked for. */
export const untitled = (): string => t('spaces.untitled');
export const noSpaceAction = (): string => t('spaces.actionFailed');

/** A fixed sentence for a refused or failed Space or page action; `fallback` for anything else. */
export function spaceActionText(e: unknown, fallback?: string): string {
  const code = codeOf(e);
  if (code === 'stale_revision') return t('spaces.stale');
  if (code === 'space_limit') return t('spaces.spaceLimit');
  if (code === 'page_limit') return t('spaces.pageLimit');
  return fallback ?? noSpaceAction();
}

export const codeOf = (e: unknown): string | undefined => (e && typeof e === 'object' && typeof (e as { code?: unknown }).code === 'string' ? (e as { code: string }).code : undefined);
export const statusOf = (e: unknown): number | undefined => (e && typeof e === 'object' && typeof (e as { status?: unknown }).status === 'number' ? (e as { status: number }).status : undefined);

/** Why a Space name cannot be used, or ''. */
export function spaceNameProblem(name: string): string {
  const length = [...name.trim()].length;
  if (length === 0) return t('spaces.nameEmpty');
  if (length > SPACE_NAME_MAX) return t('spaces.nameLong', { max: SPACE_NAME_MAX });
  return '';
}

export const saveStatusText = (status: SaveStatus): string => t(({ saved: 'spaces.save.saved', saving: 'spaces.save.saving', dirty: 'spaces.save.dirty', error: 'spaces.save.error', conflict: 'spaces.save.conflict' } as const)[status]);

export const bytesText = (n: number): string => formatSize(n);

/** What a failed or refused save says. The promise that the text is safe is made only when this device really kept a copy. */
export function saveFaultText(fault: SaveFault | undefined, kept: boolean): string {
  if (!fault) return '';
  const tail = kept ? t('spaces.fault.kept') : t('spaces.fault.notKept');
  if (fault.kind === 'problem') {
    if (fault.problem === 'title-empty') return t('spaces.fault.titleEmpty');
    if (fault.problem === 'title-long') return t('spaces.fault.titleLong', { max: PAGE_TITLE_MAX });
    return t('spaces.fault.tooBig', { size: bytesText(PAGE_BYTES_MAX) });
  }
  if (fault.kind === 'timeout') return t('spaces.fault.timeout', { tail });
  if (fault.kind === 'load-failed') return t('spaces.fault.loadFailed');
  if (fault.code === 'page_too_large') return t('spaces.fault.tooBig', { size: bytesText(PAGE_BYTES_MAX) });
  if (fault.code === 'not_found') return t('spaces.fault.deleted', { tail });
  return t('spaces.fault.generic', { tail });
}

/** The word a Space page count reads as. */
export const pageCountText = (n: number): string => tPlural('spaces.pageCount', n);

/** Space ids and page ids are server-made: anything else cannot name one, so a pasted address with other text is treated as no page. */
export const SPACE_ID = /^[A-Za-z0-9_-]{1,120}$/;
export const validId = (v: string | undefined): v is string => !!v && SPACE_ID.test(v);
