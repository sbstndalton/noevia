// C27 / D9: the pieces of a planned, audited coding task in plain words: the stage strip, the evidence for a revision, the auditor's checks, the
// reviewer's findings and what accepting a change will do. Pure (no React), loaded directly by tests/client/v2-code-pipeline.test.cjs.
// The server's own text (a gap, a note, the reason a merge is withheld) is shown only where plainError says it reads like a sentence.
import type { CodeApproval, CodeTask, PipelineCheckStatus, PipelineLifecycle, PipelineTests } from '../../shared/code/api';
import { plainError } from './errors';
import '../i18n/projects';
import { t, type V2Key } from '../i18n';

export const MAIN_STAGES: PipelineLifecycle[] = ['planned', 'implementing', 'verifying', 'reviewing', 'changes_requested', 'merged'];
export const stageName = (s: PipelineLifecycle): string => t(`projects.stage.${s}` as const);
export const stageState = (s: 'done' | 'current' | 'pending'): string => t(`projects.stage.state.${s}` as const);

export const shortSha = (sha: string | null | undefined): string => (sha ? sha.slice(0, 7) : '—');
export const shortHash = (hash: string | null | undefined): string => (hash ? hash.slice(0, 12) : '—');

/** A span in words: at most two units ("3 min 4 s", "2 h 5 min"). */
export function formatSpan(ms: number): string {
  const s = Math.round(ms / 1000);
  if (s < 1) return t('projects.span.under');
  if (s < 60) return t('projects.span.s', { s });
  if (s < 3600) return s % 60 ? t('projects.span.minS', { min: Math.floor(s / 60), s: s % 60 }) : t('projects.span.min', { min: Math.floor(s / 60) });
  if (s < 86400) return Math.floor((s % 3600) / 60) ? t('projects.span.hMin', { h: Math.floor(s / 3600), min: Math.floor((s % 3600) / 60) }) : t('projects.span.h', { h: Math.floor(s / 3600) });
  return Math.floor((s % 86400) / 3600) ? t('projects.span.dH', { d: Math.floor(s / 86400), h: Math.floor((s % 86400) / 3600) }) : t('projects.span.d', { d: Math.floor(s / 86400) });
}

/** Time spent in each stage, from the authoritative moves: a stage lasts until the next move; the last one until `updatedAt`. */
export function stageDurations(task: Pick<CodeTask, 'stages' | 'createdAt' | 'updatedAt'>): { spent: Partial<Record<PipelineLifecycle, number>>; visited: Set<PipelineLifecycle> } {
  const moves = task.stages || [];
  const spent: Partial<Record<PipelineLifecycle, number>> = {};
  const visited = new Set<PipelineLifecycle>();
  const add = (stage: PipelineLifecycle, ms: number) => { spent[stage] = (spent[stage] || 0) + Math.max(0, ms); };
  moves.forEach((move, index) => {
    if (index === 0 && move.from) { visited.add(move.from); add(move.from, move.at - task.createdAt); }
    visited.add(move.to);
    add(move.to, (moves[index + 1]?.at ?? task.updatedAt) - move.at);
  });
  return { spent, visited };
}

export interface StripStage { stage: PipelineLifecycle; name: string; state: 'done' | 'current' | 'pending'; time: string }
/** The stage strip of a pipeline task, or null for any other task. `blocked` is added only when the task is or was blocked. */
export function stageStrip(task: CodeTask): StripStage[] | null {
  if (!task.pipeline) return null;
  const moves = task.stages || [];
  const current = task.lifecycle ?? moves[moves.length - 1]?.to ?? 'planned';
  const { spent, visited } = stageDurations(task);
  const stages: PipelineLifecycle[] = current === 'blocked' || visited.has('blocked') ? [...MAIN_STAGES, 'blocked'] : MAIN_STAGES;
  return stages.map((stage) => {
    const state = stage === current ? 'current' : visited.has(stage) ? 'done' : 'pending';
    const ms = spent[stage];
    return { stage, name: stageName(stage), state, time: state !== 'pending' && stage !== 'blocked' && ms !== undefined ? formatSpan(ms) : '' };
  });
}

const CHECK_KEYS: Record<string, V2Key> = {
  'revision-bound': 'projects.check.revisionBound', 'plan-recorded': 'projects.check.planRecorded', 'tests-measured': 'projects.check.testsMeasured', 'completeness-gate': 'projects.check.completenessGate',
  'review-bound': 'projects.check.reviewBound', 'head-unchanged': 'projects.check.headUnchanged', 'nothing-unresolved': 'projects.check.nothingUnresolved',
};
export const checkStatus = (s: PipelineCheckStatus): string => t(`projects.check.status.${s}` as const);
export const checkName = (name: string): string => (CHECK_KEYS[name] ? t(CHECK_KEYS[name]) : name.replace(/[-_]/g, ' '));

export function testsLine(tests: PipelineTests | null | undefined): { verdict: string; passed: boolean | null; detail: string } {
  if (!tests) return { verdict: t('projects.tests.notRun'), passed: null, detail: '' };
  const verdict = tests.passed ? t('projects.tests.passed') : tests.timedOut ? t('projects.tests.timedOut') : t('projects.tests.failed');
  const bits = [typeof tests.exitCode === 'number' ? t('projects.tests.exitCode', { code: tests.exitCode }) : '', typeof tests.durationMs === 'number' ? formatSpan(tests.durationMs) : ''].filter(Boolean);
  return { verdict, passed: tests.passed, detail: bits.join(' · ') };
}

export const severityWord = (s: string): string => (['blocker', 'major', 'minor', 'note'].includes(s) ? t(`projects.severity.${s}` as 'projects.severity.note') : s);

export const verdictLine = (verdict: 'approve' | 'request_changes' | undefined, summary?: string): string =>
  summary ? t(verdict === 'approve' ? 'projects.verdict.approveWith' : 'projects.verdict.changesWith', { summary }) : t(verdict === 'approve' ? 'projects.verdict.approve' : 'projects.verdict.changes');

export const isPipelineCard = (a: Pick<CodeApproval, 'audit' | 'evidence' | 'verdict'>): boolean => !!(a.audit || a.evidence || a.verdict);

/** The accept button's words: merging into the base branch, or accepting without a merge. */
export function acceptLabel(a: CodeApproval): string {
  if (!isPipelineCard(a)) return t('projects.accept.plain');
  return a.merge ? t('projects.accept.merge', { into: a.merge.into }) : t('projects.accept.noMerge');
}

/** Why an offered merge is not on this card, in a sentence the person can act on. */
export function withheldText(withheld: NonNullable<CodeApproval['mergeWithheld']>): string {
  if (withheld.code === 'audit_incomplete') return t('projects.withheld.audit');
  if (withheld.code === 'checked_out') return t('projects.withheld.checkedOut');
  if (withheld.code === 'base_moved') return t('projects.withheld.baseMoved');
  return plainError(new Error(withheld.reason), t('projects.withheld.fallback'));
}

/** What accepting will do, in one sentence. */
export function acceptSentence(a: CodeApproval): string {
  const args = (a.arguments && typeof a.arguments === 'object' ? a.arguments : {}) as { branch?: string; headSha?: string };
  const branch = args.branch || t('projects.accept.theBranch');
  return a.merge
    ? t('projects.accept.sentenceMerge', { into: a.merge.into, sha: shortSha(args.headSha), branch })
    : t('projects.accept.sentenceNoMerge', { sha: shortSha(args.headSha), branch });
}
export const changedFileCount = (a: CodeApproval): number => {
  const args = (a.arguments && typeof a.arguments === 'object' ? a.arguments : {}) as { files?: unknown[] };
  return Array.isArray(args.files) ? args.files.length : 0;
};

/** The plan a planner wrote, as sentences. Anything that is not the plan's shape is ignored. */
export interface PlanView { goal: string; steps: { text: string; doneWhen: string }[]; constraints: string[] }
export function planView(plan: unknown): PlanView | null {
  const p = plan && typeof plan === 'object' ? (plan as { goal?: unknown; steps?: unknown; constraints?: unknown; plan?: unknown }) : null;
  const inner = p && p.plan && typeof p.plan === 'object' ? (p.plan as typeof p) : p;
  if (!inner) return null;
  const steps = Array.isArray(inner.steps) ? (inner.steps as { do?: unknown; done_when?: unknown }[]).filter((s) => s && typeof s.do === 'string').map((s) => ({ text: String(s.do), doneWhen: typeof s.done_when === 'string' ? s.done_when : '' })) : [];
  const constraints = Array.isArray(inner.constraints) ? (inner.constraints as unknown[]).filter((c): c is string => typeof c === 'string') : [];
  const goal = typeof inner.goal === 'string' ? inner.goal : '';
  return goal || steps.length || constraints.length ? { goal, steps, constraints } : null;
}
