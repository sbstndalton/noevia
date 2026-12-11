import { useEffect, useRef, useState } from 'react';
import { apiFetch } from '../../shared/api';

// The Brain tab's data: which pages of the person's Logseq graph a chat read or wrote (GET /api/brain/status and GET /api/brain/activity, read-only, the
// signed-in account's own). Page NAMES only, never page text. The tab is hidden until the server answers for it with the switch on, and with no events the
// graph is empty: there is no sample graph.

export type BrainRelation = 'current' | 'link' | 'backlink' | 'journal' | 'project';
export interface BrainEvent { seq: number; kind: 'read' | 'write'; relation: BrainRelation; page: string; from: string | null; atMs: number }
export interface BrainNode { name: string; kind: 'read' | 'write'; /** performance.now() when an event for it last arrived; 0 = only seen in the history the first answer carried. */ litAt: number }
export interface BrainGraph { nodes: BrainNode[]; edges: { from: string; to: string }[] }
export const EMPTY_GRAPH: BrainGraph = { nodes: [], edges: [] };
/** The picture holds this many pages; the oldest-seen beyond it are dropped. */
export const MAX_NODES = 24;

const RELATIONS: readonly string[] = ['current', 'link', 'backlink', 'journal', 'project'];

/** What an activity answer says, checked: unknown shapes are dropped, a page name is text of a bounded length. */
export function parseActivity(raw: unknown): { enabled: boolean; events: BrainEvent[]; next: number } | null {
  if (!raw || typeof raw !== 'object') return null;
  const o = raw as Record<string, unknown>;
  if (typeof o.enabled !== 'boolean' || !Array.isArray(o.events)) return null;
  const events: BrainEvent[] = [];
  for (const e of o.events) {
    if (!e || typeof e !== 'object') continue;
    const x = e as Record<string, unknown>;
    if (typeof x.seq !== 'number' || (x.kind !== 'read' && x.kind !== 'write') || typeof x.page !== 'string' || !x.page || !RELATIONS.includes(String(x.relation))) continue;
    events.push({ seq: x.seq, kind: x.kind, relation: x.relation as BrainRelation, page: x.page.slice(0, 120), from: typeof x.from === 'string' && x.from ? x.from.slice(0, 120) : null, atMs: typeof x.atMs === 'number' ? x.atMs : 0 });
  }
  return { enabled: o.enabled, events, next: typeof o.next === 'number' ? o.next : 0 };
}

/** Folds events into the graph. The chat's own page (relation `current`) is drawn first, in the middle. `fresh` false is history: the pages appear but do not light. */
export function applyEvents(graph: BrainGraph, events: readonly BrainEvent[], fresh: boolean, now: number): BrainGraph {
  if (events.length === 0) return graph;
  const nodes = graph.nodes.map((n) => ({ ...n }));
  const edges = [...graph.edges];
  const touch = (name: string, kind: 'read' | 'write', current: boolean) => {
    const at = nodes.findIndex((n) => n.name === name);
    const litAt = fresh ? now : 0;
    if (at >= 0) { nodes[at] = { ...nodes[at], kind: kind === 'write' ? 'write' : nodes[at].kind, litAt: fresh ? litAt : nodes[at].litAt }; if (current && at > 0) nodes.unshift(nodes.splice(at, 1)[0]); return; }
    const node: BrainNode = { name, kind, litAt };
    if (current) nodes.unshift(node); else nodes.push(node);
  };
  for (const e of events) {
    touch(e.page, e.kind, e.relation === 'current');
    if (e.from && e.from !== e.page) {
      touch(e.from, 'read', true);
      if (!edges.some((x) => x.from === e.from && x.to === e.page)) edges.push({ from: e.from, to: e.page });
    }
  }
  while (nodes.length > MAX_NODES) nodes.pop();
  const kept = new Set(nodes.map((n) => n.name));
  return { nodes, edges: edges.filter((x) => kept.has(x.from) && kept.has(x.to)) };
}

const POLL_MS = 1500;

/** `shown`: the server has the Brain and it is switched on (otherwise the tab does not exist). `active`: the tab is open, so it is polled; closed, it asks nothing. */
export function useBrain(enabled: boolean, active: boolean): { shown: boolean; graph: BrainGraph } {
  const [shown, setShown] = useState(false);
  const [graph, setGraph] = useState<BrainGraph>(EMPTY_GRAPH);
  const since = useRef(0);
  const first = useRef(true);
  useEffect(() => {
    if (!enabled) return;
    let alive = true;
    const probe = async () => {
      try {
        const r = await apiFetch('/api/brain/status');
        if (!alive) return;
        const body = r.ok ? await r.json().catch(() => null) : null;
        setShown(!!body && typeof body === 'object' && (body as { enabled?: unknown }).enabled === true);
      } catch { if (alive) setShown(false); }
    };
    // Asked when the panel opens and whenever the tab comes back: no timer of its own, so a panel that is only sitting there costs nothing.
    void probe();
    const onVisible = () => { if (document.visibilityState === 'visible') void probe(); };
    document.addEventListener('visibilitychange', onVisible);
    return () => { alive = false; document.removeEventListener('visibilitychange', onVisible); };
  }, [enabled]);
  useEffect(() => {
    if (!enabled || !shown || !active) return;
    let alive = true;
    let timer: number | undefined;
    const poll = async () => {
      if (document.visibilityState === 'visible') {
        try {
          const r = await apiFetch(`/api/brain/activity?since=${since.current}`);
          const a = r.ok ? parseActivity(await r.json().catch(() => null)) : null;
          if (!alive) return;
          if (a) {
            if (!a.enabled) setShown(false);
            since.current = a.next;
            const wasFirst = first.current;
            first.current = false;
            setGraph((g) => applyEvents(g, a.events, !wasFirst, performance.now()));
          }
        } catch { /* try again at the next beat */ }
      }
      if (alive) timer = window.setTimeout(poll, POLL_MS);
    };
    void poll();
    return () => { alive = false; window.clearTimeout(timer); };
  }, [enabled, shown, active]);
  return { shown, graph };
}
