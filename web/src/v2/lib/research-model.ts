// D8: deep research for one project. Pure wording and rules (no React), so tests/client/v2-project-research.test.cjs loads it directly.
// Every failure is a fixed sentence; the server's own words are shown only when plainError says they read like a sentence for a person.
import type { ResearchJob } from '../../shared/research-api';
import { plainError } from './errors';
import '../i18n/projects';
import { t, tPlural } from '../i18n';

export const ACTIVE_JOB = new Set<ResearchJob['status']>(['queued', 'running']);
export const isActiveJob = (job: Pick<ResearchJob, 'status'>): boolean => ACTIVE_JOB.has(job.status);

export function jobStatus(job: ResearchJob): string {
  return job.status === 'completed' && job.result?.partial ? t('projects.research.partialSaved') : t(`projects.research.status.${job.status}` as const);
}

export const jobTitle = (job: ResearchJob): string => job.result?.question || job.plan?.question || t('projects.research.title');

/** How far along a running job is, in questions. */
export function jobProgress(job: ResearchJob): { done: number; total: number } {
  const total = Math.max(1, job.plan?.subQuestions.length || job.result?.questions || 1);
  const done = Math.min(total, job.checkpoint?.step || job.result?.sections || 0);
  return { done, total };
}
export const progressText = (job: ResearchJob): string => {
  const { done, total } = jobProgress(job);
  return job.status === 'queued' ? t('projects.research.waitingTurn') : t('projects.research.questionOf', { index: Math.min(total, done + 1), total });
};

/** What a finished report is made of, in words. */
export function resultLine(job: ResearchJob): string {
  const r = job.result;
  if (!r) return '';
  const bits = [
    t('projects.research.answered', { done: r.sections, total: r.questions }),
    tPlural('projects.research.searches', r.webCalls),
    tPlural('projects.research.cited', r.citations, { pct: Math.round(r.citationValidity * 100) }),
  ];
  if (r.claims && (r.claims.dropped > 0 || r.claims.flagged > 0)) bits.push(tPlural('projects.research.claims', r.claims.dropped, { flagged: r.claims.flagged }));
  return `${bits.join(' · ')}.`;
}

export const budgetFacts = (b: { maxWebCalls: number; maxMs: number; resultsPerQuery: number }): string[] => [
  t('projects.research.budgetSearches', { count: b.maxWebCalls }), t('projects.research.budgetMinutes', { count: Math.max(1, Math.round(b.maxMs / 60000)) }), t('projects.research.budgetSources', { count: b.resultsPerQuery }),
];

export const MAX_PLAN_QUESTIONS = 7;

export const readFailed = (): string => t('projects.research.readFailed');
export const cancelFailed = (): string => t('projects.research.cancelFailed');
export const saveFailed = (): string => t('projects.research.saveFailed');
export const planFailed = (): string => t('projects.research.planFailed');
export const deleteFailed = (): string => t('projects.research.deleteFailed');
export const unavailable = (): string => t('projects.research.unavailable');

/** Why research did not start, as a fixed sentence (the server's own text is only used when it already reads as plain words). */
export function startFailure(err: unknown): string {
  const status = (err as { status?: number } | null)?.status;
  if (status === 403) return t('projects.research.adminOnly');
  if (status === 409) return t('projects.research.alreadyRunning');
  if (status === 401) return t('projects.research.signedOut');
  return plainError(err, t('projects.research.startFailed'));
}

/** A job's own error line, only when it reads as words for a person. */
export const jobProblem = (job: ResearchJob): string => (job.error ? plainError(new Error(job.error), job.status === 'interrupted' ? t('projects.code.restarted') : t('projects.research.stoppedEarly')) : '');
