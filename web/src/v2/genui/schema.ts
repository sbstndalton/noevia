// Generative UI ("render_ui"): the versioned spec the model emits and the strict validator that guards the
// renderer. Hand-written, dependency-free. A spec is DATA only: no HTML, no images, no links (URLs stay plain
// text), hard size caps, unknown keys rejected. An invalid spec yields { ok:false, reason } and the chat
// shows the message's plain text instead (docs/design/connectors-and-generative-ui.md §3).

export const SPEC_VERSION = 1;
export const LIMITS = {
  nodes: 60, string: 2000, tableRows: 50, tableCols: 8, chartPoints: 100, diagramNodes: 20, diagramEdges: 40,
  options: 12, fields: 12, items: 30, steps: 20, rows: 20, blocks: 8, idLen: 64,
} as const;

export interface Option { id: string; label: string; description?: string }
export interface ChoicesNode { type: 'choices'; id: string; prompt?: string; mode: 'single' | 'multi'; options: Option[]; submitLabel?: string }
export type FieldKind = 'text' | 'number' | 'select' | 'checkbox';
export interface Field { id: string; kind: FieldKind; label: string; required?: boolean; options?: Option[]; min?: number; max?: number }
export interface FormNode { type: 'form'; id: string; title?: string; fields: Field[]; submitLabel?: string }
export interface ChecklistNode { type: 'checklist'; id: string; title?: string; items: { id: string; label: string; checked?: boolean }[] }
export interface TableNode { type: 'table'; title?: string; columns: { id: string; label: string }[]; rows: string[][] }
export interface ChartNode { type: 'chart'; title?: string; kind: 'bar' | 'line'; xLabel: string; yLabel: string; points: { label: string; value: number }[]; summary?: string }
export interface DiagramNode { type: 'diagram'; title?: string; nodes: { id: string; label: string }[]; edges: { from: string; to: string; label?: string }[]; summary?: string }
export interface CodeNode { type: 'code'; title?: string; language?: string; text: string }
export interface DiffNode { type: 'diff'; title?: string; text: string }
export interface ApprovalNode { type: 'approval'; id: string; title: string; rows: { key: string; value: string }[]; approveLabel?: string; rejectLabel?: string }
export interface ProgressNode { type: 'progress'; title?: string; steps: { label: string; state: 'pending' | 'active' | 'done' | 'failed' }[] }
export interface ExplainerNode { type: 'explainer'; heading: string; blocks: string[]; tryIt?: ChoicesNode }
export type UiNode = ChoicesNode | FormNode | ChecklistNode | TableNode | ChartNode | DiagramNode | CodeNode | DiffNode | ApprovalNode | ProgressNode | ExplainerNode;
export interface UiSpec { v: 1; nodes: UiNode[] }
export type ValidateResult = { ok: true; spec: UiSpec } | { ok: false; reason: string };

class Bad extends Error {}
const bad = (path: string, why: string): never => { throw new Bad(`${path}: ${why}`); };
const HTML = /<\s*\/?\s*[a-zA-Z!?]|&#?\w+;|javascript\s*:/i;
const ID = /^[A-Za-z0-9_.:-]{1,64}$/;

type R = Record<string, unknown>;
function rec(v: unknown, path: string, required: string[], optional: string[] = []): R {
  if (!v || typeof v !== 'object' || Array.isArray(v)) bad(path, 'must be an object');
  const o = v as R;
  for (const k of Object.keys(o)) if (!required.includes(k) && !optional.includes(k)) bad(path, `unknown key "${k.slice(0, 40)}"`);
  for (const k of required) if (o[k] === undefined) bad(path, `missing "${k}"`);
  return o;
}
/** Free text: a string within the cap, no HTML. `raw` (code/diff bodies) may contain angle brackets: it is only ever rendered as text. */
function str(v: unknown, path: string, opts: { raw?: boolean; empty?: boolean } = {}): string {
  if (typeof v !== 'string') return bad(path, 'must be a string');
  if (v.length > LIMITS.string) bad(path, `longer than ${LIMITS.string} characters`);
  if (!opts.empty && !v.trim()) bad(path, 'must not be empty');
  if (!opts.raw && HTML.test(v)) bad(path, 'HTML is not allowed');
  return v;
}
function id(v: unknown, path: string): string {
  if (typeof v !== 'string' || !ID.test(v)) return bad(path, 'must be an id of letters, digits, _ . : -');
  return v;
}
function arr(v: unknown, path: string, max: number, min = 1): unknown[] {
  if (!Array.isArray(v)) return bad(path, 'must be a list');
  if (v.length > max) bad(path, `more than ${max} entries`);
  if (v.length < min) bad(path, 'must not be empty');
  return v;
}
function num(v: unknown, path: string): number {
  if (typeof v !== 'number' || !Number.isFinite(v)) return bad(path, 'must be a finite number');
  return v;
}
function oneOf<T extends string>(v: unknown, path: string, allowed: readonly T[]): T {
  if (typeof v !== 'string' || !allowed.includes(v as T)) return bad(path, `must be one of ${allowed.join(', ')}`);
  return v as T;
}
function unique(ids: string[], path: string) {
  if (new Set(ids).size !== ids.length) bad(path, 'ids must be unique');
}
function options(v: unknown, path: string): Option[] {
  const list = arr(v, path, LIMITS.options).map((x, i) => {
    const o = rec(x, `${path}[${i}]`, ['id', 'label'], ['description']);
    return { id: id(o.id, `${path}[${i}].id`), label: str(o.label, `${path}[${i}].label`), ...(o.description !== undefined ? { description: str(o.description, `${path}[${i}].description`) } : {}) };
  });
  unique(list.map((x) => x.id), path);
  return list;
}

function choices(v: unknown, path: string): ChoicesNode {
  const o = rec(v, path, ['type', 'id', 'mode', 'options'], ['prompt', 'submitLabel']);
  oneOf(o.type, `${path}.type`, ['choices']);
  return { type: 'choices', id: id(o.id, `${path}.id`), mode: oneOf(o.mode, `${path}.mode`, ['single', 'multi']), options: options(o.options, `${path}.options`), ...(o.prompt !== undefined ? { prompt: str(o.prompt, `${path}.prompt`) } : {}), ...(o.submitLabel !== undefined ? { submitLabel: str(o.submitLabel, `${path}.submitLabel`) } : {}) };
}

function node(v: unknown, path: string, counter: { n: number }, ids: string[]): UiNode {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return bad(path, 'must be an object');
  if (++counter.n > LIMITS.nodes) bad(path, `more than ${LIMITS.nodes} components`);
  const type = (v as R).type;
  switch (type) {
    case 'choices': { const n = choices(v, path); ids.push(n.id); return n; }
    case 'form': {
      const o = rec(v, path, ['type', 'id', 'fields'], ['title', 'submitLabel']);
      const fields = arr(o.fields, `${path}.fields`, LIMITS.fields).map((x, i): Field => {
        const p = `${path}.fields[${i}]`;
        const f = rec(x, p, ['id', 'kind', 'label'], ['required', 'options', 'min', 'max']);
        const kind = oneOf(f.kind, `${p}.kind`, ['text', 'number', 'select', 'checkbox'] as const);
        if (kind === 'select' ? f.options === undefined : f.options !== undefined) bad(p, 'options belong to select fields only');
        if ((f.min !== undefined || f.max !== undefined) && kind !== 'number') bad(p, 'min/max belong to number fields only');
        if (f.required !== undefined && typeof f.required !== 'boolean') bad(`${p}.required`, 'must be true or false');
        return { id: id(f.id, `${p}.id`), kind, label: str(f.label, `${p}.label`),
          ...(f.required !== undefined ? { required: f.required as boolean } : {}),
          ...(f.options !== undefined ? { options: options(f.options, `${p}.options`) } : {}),
          ...(f.min !== undefined ? { min: num(f.min, `${p}.min`) } : {}), ...(f.max !== undefined ? { max: num(f.max, `${p}.max`) } : {}) };
      });
      unique(fields.map((f) => f.id), `${path}.fields`);
      const n: FormNode = { type: 'form', id: id(o.id, `${path}.id`), fields, ...(o.title !== undefined ? { title: str(o.title, `${path}.title`) } : {}), ...(o.submitLabel !== undefined ? { submitLabel: str(o.submitLabel, `${path}.submitLabel`) } : {}) };
      ids.push(n.id); return n;
    }
    case 'checklist': {
      const o = rec(v, path, ['type', 'id', 'items'], ['title']);
      const items = arr(o.items, `${path}.items`, LIMITS.items).map((x, i) => {
        const p = `${path}.items[${i}]`;
        const it = rec(x, p, ['id', 'label'], ['checked']);
        if (it.checked !== undefined && typeof it.checked !== 'boolean') bad(`${p}.checked`, 'must be true or false');
        return { id: id(it.id, `${p}.id`), label: str(it.label, `${p}.label`), ...(it.checked !== undefined ? { checked: it.checked as boolean } : {}) };
      });
      unique(items.map((x) => x.id), `${path}.items`);
      const n: ChecklistNode = { type: 'checklist', id: id(o.id, `${path}.id`), items, ...(o.title !== undefined ? { title: str(o.title, `${path}.title`) } : {}) };
      ids.push(n.id); return n;
    }
    case 'table': {
      const o = rec(v, path, ['type', 'columns', 'rows'], ['title']);
      const columns = arr(o.columns, `${path}.columns`, LIMITS.tableCols).map((x, i) => { const c = rec(x, `${path}.columns[${i}]`, ['id', 'label']); return { id: id(c.id, `${path}.columns[${i}].id`), label: str(c.label, `${path}.columns[${i}].label`) }; });
      unique(columns.map((c) => c.id), `${path}.columns`);
      const rows = arr(o.rows, `${path}.rows`, LIMITS.tableRows, 0).map((r, i) => {
        const cells = arr(r, `${path}.rows[${i}]`, columns.length, columns.length);
        return cells.map((c, j) => str(c, `${path}.rows[${i}][${j}]`, { empty: true }));
      });
      return { type: 'table', columns, rows, ...(o.title !== undefined ? { title: str(o.title, `${path}.title`) } : {}) };
    }
    case 'chart': {
      const o = rec(v, path, ['type', 'kind', 'xLabel', 'yLabel', 'points'], ['title', 'summary']);
      const points = arr(o.points, `${path}.points`, LIMITS.chartPoints).map((x, i) => { const p = rec(x, `${path}.points[${i}]`, ['label', 'value']); return { label: str(p.label, `${path}.points[${i}].label`), value: num(p.value, `${path}.points[${i}].value`) }; });
      return { type: 'chart', kind: oneOf(o.kind, `${path}.kind`, ['bar', 'line']), xLabel: str(o.xLabel, `${path}.xLabel`), yLabel: str(o.yLabel, `${path}.yLabel`), points, ...(o.title !== undefined ? { title: str(o.title, `${path}.title`) } : {}), ...(o.summary !== undefined ? { summary: str(o.summary, `${path}.summary`) } : {}) };
    }
    case 'diagram': {
      const o = rec(v, path, ['type', 'nodes', 'edges'], ['title', 'summary']);
      const nodes = arr(o.nodes, `${path}.nodes`, LIMITS.diagramNodes).map((x, i) => { const p = rec(x, `${path}.nodes[${i}]`, ['id', 'label']); return { id: id(p.id, `${path}.nodes[${i}].id`), label: str(p.label, `${path}.nodes[${i}].label`) }; });
      unique(nodes.map((x) => x.id), `${path}.nodes`);
      const known = new Set(nodes.map((x) => x.id));
      const edges = arr(o.edges, `${path}.edges`, LIMITS.diagramEdges, 0).map((x, i) => {
        const p = `${path}.edges[${i}]`;
        const e = rec(x, p, ['from', 'to'], ['label']);
        const from = id(e.from, `${p}.from`); const to = id(e.to, `${p}.to`);
        if (!known.has(from) || !known.has(to)) bad(p, 'edge points at an unknown node');
        return { from, to, ...(e.label !== undefined ? { label: str(e.label, `${p}.label`) } : {}) };
      });
      return { type: 'diagram', nodes, edges, ...(o.title !== undefined ? { title: str(o.title, `${path}.title`) } : {}), ...(o.summary !== undefined ? { summary: str(o.summary, `${path}.summary`) } : {}) };
    }
    case 'code': {
      const o = rec(v, path, ['type', 'text'], ['title', 'language']);
      const lang = o.language === undefined ? undefined : str(o.language, `${path}.language`);
      if (lang !== undefined && lang.length > 30) bad(`${path}.language`, 'too long');
      return { type: 'code', text: str(o.text, `${path}.text`, { raw: true }), ...(o.title !== undefined ? { title: str(o.title, `${path}.title`) } : {}), ...(lang !== undefined ? { language: lang } : {}) };
    }
    case 'diff': {
      const o = rec(v, path, ['type', 'text'], ['title']);
      return { type: 'diff', text: str(o.text, `${path}.text`, { raw: true }), ...(o.title !== undefined ? { title: str(o.title, `${path}.title`) } : {}) };
    }
    case 'approval': {
      const o = rec(v, path, ['type', 'id', 'title', 'rows'], ['approveLabel', 'rejectLabel']);
      const rows = arr(o.rows, `${path}.rows`, LIMITS.rows).map((x, i) => { const r = rec(x, `${path}.rows[${i}]`, ['key', 'value']); return { key: str(r.key, `${path}.rows[${i}].key`), value: str(r.value, `${path}.rows[${i}].value`, { empty: true }) }; });
      const n: ApprovalNode = { type: 'approval', id: id(o.id, `${path}.id`), title: str(o.title, `${path}.title`), rows, ...(o.approveLabel !== undefined ? { approveLabel: str(o.approveLabel, `${path}.approveLabel`) } : {}), ...(o.rejectLabel !== undefined ? { rejectLabel: str(o.rejectLabel, `${path}.rejectLabel`) } : {}) };
      ids.push(n.id); return n;
    }
    case 'progress': {
      const o = rec(v, path, ['type', 'steps'], ['title']);
      const steps = arr(o.steps, `${path}.steps`, LIMITS.steps).map((x, i) => { const s = rec(x, `${path}.steps[${i}]`, ['label', 'state']); return { label: str(s.label, `${path}.steps[${i}].label`), state: oneOf(s.state, `${path}.steps[${i}].state`, ['pending', 'active', 'done', 'failed'] as const) }; });
      return { type: 'progress', steps, ...(o.title !== undefined ? { title: str(o.title, `${path}.title`) } : {}) };
    }
    case 'explainer': {
      const o = rec(v, path, ['type', 'heading', 'blocks'], ['tryIt']);
      const blocks = arr(o.blocks, `${path}.blocks`, LIMITS.blocks).map((b, i) => str(b, `${path}.blocks[${i}]`));
      let tryIt: ChoicesNode | undefined;
      if (o.tryIt !== undefined) { if (++counter.n > LIMITS.nodes) bad(path, `more than ${LIMITS.nodes} components`); tryIt = choices(o.tryIt, `${path}.tryIt`); ids.push(tryIt.id); }
      return { type: 'explainer', heading: str(o.heading, `${path}.heading`), blocks, ...(tryIt ? { tryIt } : {}) };
    }
    default: return bad(`${path}.type`, `unknown component "${String(type).slice(0, 30)}"`);
  }
}

/** Validate an untrusted spec (a parsed JSON value). Never throws. */
export function validateSpec(input: unknown): ValidateResult {
  try {
    const o = rec(input, 'spec', ['v'], ['root', 'nodes']);
    if (o.v !== SPEC_VERSION) bad('spec.v', `unsupported version (expected ${SPEC_VERSION})`);
    if ((o.root === undefined) === (o.nodes === undefined)) bad('spec', 'give exactly one of "root" or "nodes"');
    const counter = { n: 0 }; const ids: string[] = [];
    const raw = o.root !== undefined ? [o.root] : arr(o.nodes, 'spec.nodes', LIMITS.nodes);
    const nodes = raw.map((n, i) => node(n, o.root !== undefined ? 'spec.root' : `spec.nodes[${i}]`, counter, ids));
    unique(ids, 'spec');
    return { ok: true, spec: { v: 1, nodes } };
  } catch (e) {
    return { ok: false, reason: e instanceof Bad ? e.message : 'invalid spec' };
  }
}

export interface UiEvent { uiId: string; event: 'choice' | 'submit' | 'approve' | 'reject' | 'toggle'; value: Record<string, unknown> }
