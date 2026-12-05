// D11: a project's instruction skills (Markdown files the person reviews and switches on). Pure wording and rules, loaded directly by
// tests/client/v2-project-skills.test.cjs. The server decides what a skill is; this only turns its record into plain words.
import type { SkillManifest } from '../../shared/api-contract';
import { plainError } from './errors';
import '../i18n/projects';
import { t } from '../i18n';

export type SkillStatus = 'review' | 'updated' | 'enabled' | 'disabled' | 'invalid';
export interface ProjectSkill {
  file: string; hash: string; content: string; name: string; description: string; version: string; valid: boolean; error: string; status: SkillStatus; missingTools: string[];
  origin?: SkillManifest['origin']; scripts?: string[];
}

/** The server's per-file limit for an instruction skill (server/instruction-skills.cjs MAX_BODY, 32768 bytes). */
export const SKILL_LIMIT = '32 KB';
export const SKILL_EXAMPLE = '---\nname: Weekly review\ndescription: Review decisions and next actions\nversion: 1\n---\nRead selected notes and draft a review with source names.';

export function skillStatus(skill: ProjectSkill): string {
  if (skill.status === 'enabled' && skill.scripts?.length) return t('projects.skill.scripts');
  return t(`projects.skill.status.${skill.status}` as const);
}
export const needsReview = (skills: readonly ProjectSkill[]): boolean => skills.some((s) => s.status === 'review' || s.status === 'updated');
export const isOn = (skill: ProjectSkill): boolean => skill.status === 'enabled';

/** A skill with scripts cannot be turned on (chat never runs a skill's scripts); an invalid one cannot either. */
export const canToggle = (skill: ProjectSkill, recoveryNeeded: boolean): boolean => skill.valid && !recoveryNeeded && !(skill.status !== 'enabled' && !!skill.scripts?.length);

export function originText(origin: ProjectSkill['origin']): string {
  if (!origin) return '';
  if (origin.kind === 'attached-folder') return t('projects.skill.fromFolder');
  if (origin.kind !== 'published') return t('projects.skill.uploaded');
  const who = origin.publisher || t('projects.skill.outside');
  const path = origin.sourcePath ? ` (${origin.sourcePath})` : '';
  return origin.retrievedAt && !Number.isNaN(Date.parse(origin.retrievedAt))
    ? t('projects.skill.publishedOn', { who, path, date: origin.retrievedAt.slice(0, 10) })
    : t('projects.skill.published', { who, path });
}

export const toolsNote = (tools: readonly string[]): string => t('projects.skill.toolsNote', { tools: tools.join(', ') });
export const problemText = (skill: ProjectSkill): string => (skill.error ? plainError(new Error(skill.error), t('projects.skill.notUsable')) : '');

export const loadFailed = (): string => t('projects.skill.loadFailed');
export const updateFailed = (): string => t('projects.skill.updateFailed');
export const changed = (): string => t('projects.skill.changed');
export const changedReloadFailed = (): string => t('projects.skill.changedReloadFailed');
