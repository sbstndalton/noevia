import { apiFetch, postApiJson, readApiJson } from './api';

export interface ResearchBudget { maxWebCalls: number; maxMs: number; resultsPerQuery: number }
export interface ResearchJob {
  id: string; status: 'queued' | 'running' | 'completed' | 'failed' | 'cancelled' | 'interrupted'; stage: string | null;
  plan: { status: 'proposed' | 'edited' | 'skipped'; question: string | null; subQuestions: string[] } | null; error: string | null;
  createdAt: number; updatedAt: number; checkpoint: { step: number; question: string } | null; artifacts: string[];
  result: { question: string; partial: boolean; sections: number; questions: number; citationValidity: number; citations: number;
    claims?: { total: number; supported: number; flagged: number; dropped: number; uncited: number } | null; webCalls: number; markdown: string; sources: number } | null;
  canSavePartial: boolean;
}
export interface ResearchState { budget: ResearchBudget; available: boolean; reason: string | null; jobs: ResearchJob[] }

const base = (projectId: string) => `/api/projects/${encodeURIComponent(projectId)}/research`;

export const fetchResearch = (projectId: string) => apiFetch(base(projectId)).then(r => readApiJson<ResearchState>(r));
export const proposePlan = (projectId: string, question: string) => postApiJson(`${base(projectId)}/plan`, { question }).then(r => readApiJson<{ subQuestions: string[] }>(r)).then(b => b.subQuestions);
export const startResearch = (projectId: string, body: { question: string; plan: 'skipped' | 'proposed' | 'edited'; subQuestions?: string[] }) => postApiJson(base(projectId), body).then(r => readApiJson<ResearchJob>(r));
export const cancelResearch = (projectId: string, id: string) => postApiJson(`${base(projectId)}/${id}/cancel`).then(r => readApiJson<ResearchJob>(r));
export const savePartialResearch = (projectId: string, id: string) => postApiJson(`${base(projectId)}/${id}/save`).then(r => readApiJson<ResearchJob>(r));
