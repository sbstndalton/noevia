'use strict';
// What this process still reads of Code tasks now that the Rust front runs every one of them (noevia-rs
// bins/noevia-server/src/code_routes.rs; the Node service, harness, pipeline and routes are gone): the
// registered repositories (CODE_REPOS) and a project's tasks for Chat's shared context (chat.cjs `codeTasksFor`).
// Read-only: the journals are the front's. No store here recovers, writes or answers an approval, so a task the
// front is running is never read as interrupted by this process.
const fs = require('node:fs'), path = require('node:path');
const { createJobs } = require('./jobs.cjs');
const { pipelineView } = require('./auditor-report.cjs');

/** `CODE_REPOS=name|/path,other|/path2` — the only repositories a task can ever be given. */
function parseRepos(raw) {
  const out = [];
  for (const entry of String(raw || '').split(',').map((s) => s.trim()).filter(Boolean)) {
    const [name, location] = entry.split('|').map((s) => (s || '').trim());
    if (!name || !location || !path.isAbsolute(location)) continue;
    let resolved; try { resolved = fs.realpathSync(location); } catch { continue; }
    if (!fs.existsSync(path.join(resolved, '.git'))) continue;
    if (!out.some((r) => r.id === name)) out.push({ id: name, path: resolved });
  }
  return out;
}

/** Public view of a task (code-service.cjs `view`, which the front's task reads keep). No approval: cards are the front's. */
function view(job) {
  if (!job) return null;
  return {
    id: job.id, status: job.status, stage: job.stage, error: job.error,
    task: job.checkpoint?.task || null, branch: job.checkpoint?.branch || null,
    baseSha: job.checkpoint?.baseSha || null, headSha: job.checkpoint?.headSha || null,
    meta: job.checkpoint?.meta || null, identityHash: job.checkpoint?.identityHash || null,
    createdAt: job.createdAt, updatedAt: job.updatedAt,
    capabilities: job.capabilities,
    steps: job.steps, plan: job.plan, assistantOutput: job.assistantOutput,
    approval: null,
    result: job.result || null,
    ...(job.artifacts?.some((a) => a.kind === 'native-network-report') ? { network: job.artifacts.filter((a) => a.kind === 'native-network-report').slice(-32).map((a) => a.network) } : {}),
    ...(job.review ? { review: job.review } : {}),
    ...(job.stages ? { lifecycle: job.lifecycle, revision: job.revision, stages: job.stages } : {}),
    ...(job.stages && pipelineView(job) ? { pipeline: pipelineView(job) } : {}),
  };
}

/**
 * @param {{ repos?: string, now?: () => number }} deps
 * @returns {{ repositories(): Array<{id: string}>, list(workspace, project): object[] }}
 */
function createCodeTasks({ repos = process.env.CODE_REPOS, now = Date.now } = {}) {
  const repositories = parseRepos(repos);
  // Keyed on the directory, as the old service's stores were (#2261). The same limits the front's store keeps.
  const stores = new Map();
  const storeFor = (workspace) => {
    let jobs = stores.get(workspace.dir);
    if (!jobs) { jobs = createJobs({ dir: workspace.dir, kinds: ['code'], maxJobs: 50, retainMs: 14 * 86400000, now }); stores.set(workspace.dir, jobs); }
    return jobs;
  };
  return {
    repositories: () => repositories.map((r) => ({ id: r.id })),
    list: (workspace, project) => storeFor(workspace).list({ projectId: project.id, kind: 'code' }).map((j) => view(j)),
  };
}

module.exports = { createCodeTasks, parseRepos, view };
