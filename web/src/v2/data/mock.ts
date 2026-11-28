// Phase 1 is a static, clickable shell (NEON-ARCHITECTURE-PLAN §5): nothing here calls the API.
// Phase 2 replaces each export with the matching noevia-core / noevia-rs endpoint.

export type Effort = 'Low' | 'Medium' | 'High' | 'Max';

export interface ModelOption {
  id: string;
  name: string;
  description: string;
  where: 'local' | 'subscription';
}

export const MODELS: ModelOption[] = [
  { id: 'qwen3.8-27b', name: 'Qwen3.8 27B', description: 'Local flagship on MS02, both B50s', where: 'local' },
  { id: 'flash-next', name: 'Flash-Next', description: 'Fast local model for everyday chat', where: 'local' },
  { id: 'flint', name: 'Flint', description: 'Small local model, quickest replies', where: 'local' },
];

export const EFFORTS: { id: Effort; hint: string }[] = [
  { id: 'Low', hint: 'Quick answers' },
  { id: 'Medium', hint: 'Balanced' },
  { id: 'High', hint: 'Thinks longer' },
  { id: 'Max', hint: 'Slowest; holds a GPU the longest' },
];

export const ENGINE_DEFAULT_MODEL = 'flash-next';

/** `active` marks a chat with something new or still running (Gemini-style dot in All). */
export interface ChatSummary { id: string; title: string; when: string; project?: string; active?: boolean }

export const RECENT_CHATS: ChatSummary[] = [
  { id: 'c1', title: 'Tune KV offload for the 27B', when: '12 min', project: 'HomeLab', active: true },
  { id: 'c2', title: 'Weekly grocery plan', when: '2 h' },
  { id: 'c3', title: 'Unraid share permissions', when: 'Yesterday', project: 'HomeLab', active: true },
  { id: 'c4', title: 'Draft reply to the landlord', when: 'Tue' },
  { id: 'c5', title: 'Rust trait objects vs generics', when: 'Mon' },
  { id: 'c6', title: 'B50 fan curve under sustained load', when: 'Sun' },
  { id: 'c7', title: 'Fix home Wi-Fi dropouts', when: 'Nov 20' },
];

/** Empty-home suggestion rows (Gemini M3, as icon-prefixed rows). `icon` keys map to lucide icons in Chat. */
export const SUGGESTIONS: { id: string; icon: 'lab' | 'plan' | 'fix'; text: string }[] = [
  { id: 'g1', icon: 'lab', text: 'Summarise what changed in my HomeLab this week' },
  { id: 'g2', icon: 'plan', text: 'Plan meals for the week around what I have' },
  { id: 'g3', icon: 'fix', text: 'Fix home Wi-Fi dropouts on the upstairs mesh' },
];

/** Rail "Projects / Notebooks" rows. `icon` keys map to lucide icons in the rail. */
export const PINNED_PROJECTS: { id: string; name: string; icon: 'server' | 'sparkles' | 'utensils' }[] = [
  { id: 'homelab', name: 'HomeLab', icon: 'server' },
  { id: 'noevia', name: 'Noevia', icon: 'sparkles' },
  { id: 'kitchen', name: 'Kitchen', icon: 'utensils' },
];

export type AgentStatus = 'idle' | 'running' | 'waiting';

export interface Agent { id: string; name: string; role: string; status: AgentStatus; last: string }

export const AGENTS: Agent[] = [
  { id: 'a1', name: 'Overseer', role: 'Watches the queue and hands out work', status: 'running', last: 'running now' },
  { id: 'a2', name: 'Researcher', role: 'Reads sources and writes vault notes', status: 'waiting', last: 'waiting for you' },
  { id: 'a3', name: 'Gardener', role: 'Tidies project vault links nightly', status: 'idle', last: 'last ran 4 h ago' },
];

export interface RunNode { id: string; label: string; status: AgentStatus | 'done'; tools: number; elapsed: string; children?: RunNode[] }

export const RUN_TREE: RunNode = {
  id: 'r1', label: 'Overseer · Summarise this week in HomeLab', status: 'running', tools: 14, elapsed: '3m 12s',
  children: [
    { id: 'r1a', label: 'Researcher · read 6 changed notes', status: 'done', tools: 6, elapsed: '48s' },
    {
      id: 'r1b', label: 'Researcher · draft summary page', status: 'running', tools: 5, elapsed: '1m 40s',
      children: [{ id: 'r1b1', label: 'Web search · "llama.cpp --fit"', status: 'done', tools: 2, elapsed: '9s' }],
    },
    { id: 'r1c', label: 'Gardener · relink backlinks', status: 'idle', tools: 0, elapsed: 'queued' },
  ],
};

export const ROUTINES = [
  { id: 'rt1', name: 'Morning brief', schedule: 'Weekdays 07:00', target: 'Chat', on: true },
  { id: 'rt2', name: 'Vault tidy', schedule: 'Every night 02:00', target: 'HomeLab vault', on: true },
  { id: 'rt3', name: 'Weekly review', schedule: 'Sundays 18:00', target: 'Noevia project', on: false },
];

export type ProviderState = 'connected' | 'disconnected' | 'busy';

export const PROVIDERS: { id: string; name: string; state: ProviderState; note: string }[] = [
  { id: 'claude-code', name: 'Claude Code', state: 'connected', note: 'uses your plan' },
  { id: 'gemini', name: 'Gemini CLI', state: 'disconnected', note: 'sign in to connect' },
  { id: 'openai', name: 'OpenAI Codex', state: 'connected', note: 'uses your plan' },
  { id: 'freebuff', name: 'Freebuff', state: 'disconnected', note: 'sign in to connect' },
  { id: 'local-b50', name: 'Local B50', state: 'busy', note: 'MS02 · 2× Arc Pro B50' },
];

export const HARNESSES = [
  { id: 'noevia', name: 'Noevia agent', group: 'local' as const, hint: 'Default tools and approvals' },
  { id: 'qwen', name: 'Qwen tool harness', group: 'local' as const, hint: 'Qwen tool-call format' },
  { id: 'deepseek', name: 'DeepSeek reasoner', group: 'local' as const, hint: 'Long reasoning, fewer tools' },
  { id: 'opencode', name: 'OpenCode', group: 'local' as const, hint: 'Coding agent on a local model' },
  { id: 'hermes', name: 'Hermes', group: 'local' as const, hint: 'Autonomous, skills and memory' },
  { id: 'claude-code', name: 'Claude Code', group: 'subscription' as const, hint: 'Your Claude plan' },
];

export const NEEDS_YOU = [
  { id: 'n1', agent: 'Researcher', what: 'Proposes 3 changes to HomeLab/pages/kv-offload.md' },
  { id: 'n2', agent: 'Overseer', what: 'Wants to run `cargo test` in noevia-rs' },
];

export const PROJECTS = [
  { id: 'homelab', name: 'HomeLab', description: 'Unraid, MS02 and the network', last: 'Edited 12 min ago' },
  { id: 'noevia', name: 'Noevia', description: 'The app itself: plans, notes, research', last: 'Edited yesterday' },
  { id: 'kitchen', name: 'Kitchen', description: 'Recipes and weekly plans', last: 'Edited last week' },
];

export interface VaultFile { path: string; title: string; body: string; links: string[] }

export const VAULT: VaultFile[] = [
  {
    path: 'pages/kv-offload.md', title: 'KV offload',
    body: 'title:: KV offload\nproject:: [[HomeLab]]\ntags:: inference, b50\n\n- Keep KV in f16; offload to RAM before quantising.\n- See [[MS02]] for the PCIe layout.\n- Related: [[llama.cpp router]]',
    links: ['MS02', 'llama.cpp router'],
  },
  {
    path: 'pages/MS02.md', title: 'MS02',
    body: 'title:: MS02\n\n- 96 GB = 64 GB RAM + 2× 16 GB B50.\n- Models SSD on CPU lanes.\n- Used by [[KV offload]].',
    links: ['KV offload'],
  },
  {
    path: 'pages/llama.cpp router.md', title: 'llama.cpp router',
    body: 'title:: llama.cpp router\n\n- Router mode plus --fit picks placement.\n- Linked from [[KV offload]].',
    links: ['KV offload'],
  },
  { path: 'journals/2026_11_28.md', title: '2026-11-28', body: '- Started the UI overhaul shell.\n- [[KV offload]] notes updated by Researcher.', links: ['KV offload'] },
];

export const VAULT_DIFF = {
  file: 'pages/kv-offload.md',
  agent: 'Researcher',
  lines: [
    { kind: 'same' as const, text: '- Keep KV in f16; offload to RAM before quantising.' },
    { kind: 'del' as const, text: '- See [[MS02]] for the PCIe layout.' },
    { kind: 'add' as const, text: '- See [[MS02]] for the PCIe layout (models SSD on CPU lanes).' },
    { kind: 'add' as const, text: '- 128K is the floor for every candidate quant.' },
  ],
};

export const DIARY_MONTHS = ['November 2026', 'October 2026', 'September 2026'];

export const ENGINE_MODELS = [
  { id: 'qwen3.8-27b', name: 'Qwen3.8 27B', quant: 'Q8_0', size: '28.7 GB', ctx: '262K', roles: ['chat'], status: 'loaded' as const },
  { id: 'flash-next', name: 'Flash-Next', quant: 'Q8_0', size: '9.1 GB', ctx: '128K', roles: ['chat', 'decision'], status: 'ready' as const },
  { id: 'flint', name: 'Flint', quant: 'Q6_K', size: '4.2 GB', ctx: '128K', roles: ['chat'], status: 'ready' as const },
  { id: 'embed', name: 'Embedding small', quant: 'F16', size: '0.6 GB', ctx: '8K', roles: ['embedding'], status: 'ready' as const },
];

export const CARD_DEFAULTS = [
  { key: 'temperature', card: '0.7', override: '' },
  { key: 'top_p', card: '0.8', override: '' },
  { key: 'top_k', card: '20', override: '40' },
  { key: 'min_p', card: '0.0', override: '' },
  { key: 'ctx_size', card: '262144', override: '131072' },
  { key: 'chat template', card: 'from GGUF', override: '' },
];

export const DOWNLOADS = [
  { id: 'd1', name: 'unsloth/Qwen3.8-27B-GGUF · Q6_K', progress: 62, fit: 'Fits GPU0+GPU1' },
  { id: 'd2', name: 'Flint-2 · Q8_0', progress: 8, fit: 'Fits GPU0' },
];

export const SEARCH_RESULTS = [
  { id: 's1', name: 'unsloth/Flash-Next-GGUF · Q8_0', size: '9.1 GB', fit: 'Fits GPU0' },
  { id: 's2', name: 'unsloth/Qwen3.8-27B-GGUF · Q8_0', size: '28.7 GB', fit: 'Fits GPU0+GPU1' },
  { id: 's3', name: 'Ornith-122B-GGUF · Q4_K_M', size: '71 GB', fit: 'Spills to RAM' },
];

export const AUTOTUNE_STEPS = [
  { id: 't1', label: 'Read GGUF header and hardware baseline', state: 'done' as const },
  { id: 't2', label: 'Plan placements (1× vs 2× B50, KV on GPU then RAM)', state: 'done' as const },
  { id: 't3', label: 'Benchmark top 3 candidates at a 48K prompt', state: 'running' as const },
  { id: 't4', label: 'Quality gate (perplexity, smoke tests)', state: 'pending' as const },
  { id: 't5', label: 'Seal winner into router presets', state: 'pending' as const },
];

export const MACHINES = [
  {
    id: 'ms02', name: 'MS02', detail: '2× Intel Arc Pro B50 · 64 GB RAM',
    gpus: [
      { id: 'GPU0', used: 13.1, total: 16 },
      { id: 'GPU1', used: 11.4, total: 16 },
    ],
    parts: { chat: 'Qwen3.8 27B', embedding: 'Embedding small', reranker: 'none', decision: 'Flash-Next' },
  },
];

// 7 rows (days) × 20 weeks of request counts for the usage heatmap.
export const USAGE_GRID: number[][] = Array.from({ length: 7 }, (_, d) =>
  Array.from({ length: 20 }, (_, w) => ((d * 7 + w * 13) % 11) % 5),
);

export const USAGE_STATS = [
  { label: 'Messages', value: '4,812' },
  { label: 'Tokens out', value: '6.1 M' },
  { label: 'Active days', value: '93' },
  { label: 'Longest streak', value: '21 days' },
  { label: 'Agent runs', value: '318' },
  { label: 'Avg tok/s', value: '41.2' },
  { label: 'Top model', value: 'Qwen3.8 27B' },
  { label: 'Local share', value: '88%' },
];
