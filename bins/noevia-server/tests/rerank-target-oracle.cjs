'use strict';
// Recorded Node oracle for the in-process reranker read (port 09). Run on the N5 builder against a
// noevia-core checkout: node rerank-target-oracle.cjs <core checkout> <core commit>. It prints the
// fixture fixtures/rerank-target.json. Synthetic values only; no secrets, no real endpoints.
const path = require('node:path');

const core = path.resolve(process.argv[2]);
const commit = process.argv[3];
const { createRerankSettings, KEY } = require(path.join(core, 'server/fixtures/rerank-settings-reference.cjs'));
const { rerankTarget } = require(path.join(core, 'server/rerank-target.cjs'));

const LLAMA = { RERANK_BACKEND: 'llamacpp', RERANK_BASE_URL: 'http://synthetic-rerank-llama:8081', RERANK_MODEL: 'synthetic-reranker' };
const TEI = { RERANK_BACKEND: 'tei', RERANK_BASE_URL: 'http://synthetic-rerank:8080', RERANK_MODEL: 'synthetic-tei' };

// The deployment environment, then the admin's saved choice (null = nothing saved): the environment
// the native owner hands the process as its effective environment, through rerank-settings.cjs.
const CHAIN = [
  ['deployment-tei', { ...TEI, NOEVIA_FEATURE_RAG_RERANK: 'true' }, null],
  ['deployment-tei-off', { ...TEI, NOEVIA_FEATURE_RAG_RERANK: 'false' }, null],
  ['deployment-llamacpp', { ...LLAMA, NOEVIA_FEATURE_RAG_RERANK: 'true' }, null],
  ['saved-llamacpp', { ...LLAMA, NOEVIA_FEATURE_RAG_RERANK: 'false' }, { enabled: true, choice: 'llamacpp:synthetic-reranker' }],
  ['saved-tei-unavailable', { ...LLAMA, NOEVIA_FEATURE_RAG_RERANK: 'false' }, { enabled: true, choice: 'tei' }],
  ['saved-off-keeps-choice', { ...LLAMA, NOEVIA_FEATURE_RAG_RERANK: 'true' }, { enabled: false, choice: 'llamacpp:synthetic-reranker' }],
  ['saved-tei-on-tei', { RERANK_BACKEND: 'tei', RERANK_BASE_URL: 'http://synthetic-rerank:8080', NOEVIA_FEATURE_RAG_RERANK: 'false' }, { enabled: true, choice: 'tei' }],
  ['saved-null-choice', { RERANK_BACKEND: 'llamacpp', NOEVIA_FEATURE_RAG_RERANK: 'true' }, { enabled: true, choice: null }],
  ['saved-shared-looking', { RERANK_BACKEND: 'llamacpp', RERANK_BASE_URL: 'http://synthetic-engine:9000', RERANK_MODEL: 'synthetic-reranker', NOEVIA_FEATURE_RAG_RERANK: 'false' }, { enabled: true, choice: 'llamacpp:synthetic-reranker' }],
];

// Direct rerankTarget() cases over an effective environment (the reader's own map).
const DIRECT = [
  ['tei-default-address-off', { RERANK_BACKEND: 'tei' }],
  ['flag-yes-is-off', { NOEVIA_FEATURE_RAG_RERANK: 'yes', RERANK_BACKEND: 'tei', RERANK_BASE_URL: 'http://synthetic-rerank:8080' }],
  ['flag-padded-tei-default', { NOEVIA_FEATURE_RAG_RERANK: ' TRUE ', RERANK_BACKEND: 'tei' }],
  ['backend-unknown-reason', { NOEVIA_FEATURE_RAG_RERANK: 'on', RERANK_BASE_URL: 'http://synthetic-rerank:8080', RERANK_BACKEND: 'vllm' }],
  ['backend-unknown-flag-off-no-reason', { RERANK_BACKEND: 'vllm', RERANK_BASE_URL: 'http://synthetic-rerank:8080' }],
  ['backend-alias-padded', { NOEVIA_FEATURE_RAG_RERANK: '1', RERANK_BACKEND: ' Llama.CPP ', RERANK_BASE_URL: ' http://synthetic-rerank-llama:8081/v1/rerank ', RERANK_MODEL: '  synthetic-reranker  ' }],
  ['backend-empty-is-llamacpp', { NOEVIA_FEATURE_RAG_RERANK: 'true', RERANK_BASE_URL: 'http://synthetic-rerank-llama:8081' }],
  ['no-address-off', { NOEVIA_FEATURE_RAG_RERANK: 'true', RERANK_BACKEND: 'llamacpp' }],
  ['model-blank-is-null', { NOEVIA_FEATURE_RAG_RERANK: 'true', RERANK_BACKEND: 'tei', RERANK_MODEL: '   ' }],
  ['shared-engine-blocked', { NOEVIA_FEATURE_RAG_RERANK: 'true', RERANK_BACKEND: 'llamacpp', RERANK_BASE_URL: 'HTTP://SYNTHETIC-ENGINE:9000/v1/rerank', INFERENCE_BASE_URL: 'http://synthetic-engine:9000/v1' }],
  ['shared-engine-allowed', { NOEVIA_FEATURE_RAG_RERANK: 'true', RERANK_BACKEND: 'llamacpp', RERANK_BASE_URL: 'HTTP://SYNTHETIC-ENGINE:9000/v1/rerank', INFERENCE_BASE_URL: 'http://synthetic-engine:9000/v1', RERANK_SHARED_ENGINE: ' Allow ' }],
  ['shared-engine-other-port-not-shared', { NOEVIA_FEATURE_RAG_RERANK: 'true', RERANK_BACKEND: 'llamacpp', RERANK_BASE_URL: 'http://synthetic-engine:9001', INFERENCE_BASE_URL: 'http://synthetic-engine:9000' }],
  ['shared-lemonade-origin-blocked', { NOEVIA_FEATURE_RAG_RERANK: 'true', RERANK_BACKEND: 'llamacpp', RERANK_BASE_URL: 'http://synthetic-lemonade:8000/x', LEMONADE_BASE_URL: 'http://synthetic-lemonade:8000' }],
  ['shared-scheme-only-origin', { NOEVIA_FEATURE_RAG_RERANK: 'true', RERANK_BACKEND: 'tei', RERANK_BASE_URL: 'synthetic:rerank', INFERENCE_BASE_URL: 'synthetic:engine' }],
  ['unparseable-address-not-shared', { NOEVIA_FEATURE_RAG_RERANK: 'true', RERANK_BACKEND: 'tei', RERANK_BASE_URL: 'not a url', INFERENCE_BASE_URL: 'not a url' }],
];

const cases = [];
for (const [name, env, saved] of CHAIN) {
  const store = new Map();
  if (saved) store.set(KEY, JSON.stringify(saved));
  const settings = createRerankSettings({ store, env, audit: () => {}, onChange: () => {} });
  const effective = settings.effectiveEnv();
  cases.push({ kind: 'settings', name, env, saved: saved ?? null, view: settings.get(null), effective, target: rerankTarget(effective) });
}
for (const [name, env] of DIRECT) cases.push({ kind: 'target', name, env, target: rerankTarget(env) });

process.stdout.write(`${JSON.stringify({ core: commit, cases }, null, 2)}\n`);
