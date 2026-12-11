// #3505: when an Automatic role's saved model is gone, the server answers with a served model instead and says so in the stream's meta event
// (noevia-rs `fallbacks_note`, crates/chat-prepare/src/roles.rs): `fallbacks: [{role, was, now, why: "model_gone"}]`, beside
// `routingDecision.fallbacks` (the same list inside the decision, chat_prepare_native.rs `set_fallbacks`). When every role is gone and no served chat model
// exists the chat answers 409 `{error, code: "auto_roles_stale", missing: [{role, model}]}` (`stale_roles_body`). This file reads both shapes, defensively:
// anything that does not look exactly right is "nothing to say", never an error, so an older server, a saved chat from another build or a hand-edited record
// cannot break the chat. Pure, no React.
import type { RouteFallback } from './types';

/** The roles a person can give a model to, as the server names them, plus `chat` (#223): the model one chat holds, which the server replaces with Auto when it is gone. */
export const FALLBACK_ROLES = ['fast', 'smart', 'code', 'creative', 'vision', 'chat'] as const;
export type FallbackRole = (typeof FALLBACK_ROLES)[number];
export const isFallbackRole = (id: unknown): id is FallbackRole => typeof id === 'string' && (FALLBACK_ROLES as readonly string[]).includes(id);

/** A model name stays a short single line: it is shown to the person, never used in any logic. */
const NAME_MAX = 200;
const LIST_MAX = FALLBACK_ROLES.length;
const name = (v: unknown): string | null => {
  if (typeof v !== 'string') return null;
  const s = v.replace(/\s+/g, ' ').trim().slice(0, NAME_MAX);
  return s || null;
};

/** The list of replaced roles, or [] when the value is absent, not a list, or has no well-formed item. One item per role (the last wins). */
export function parseFallbacks(value: unknown): RouteFallback[] {
  if (!Array.isArray(value)) return [];
  const byRole = new Map<FallbackRole, RouteFallback>();
  for (const item of value.slice(0, 20)) {
    if (!item || typeof item !== 'object') continue;
    const r = item as Record<string, unknown>;
    const was = name(r.was);
    const now = name(r.now);
    if (!isFallbackRole(r.role) || !was || !now) continue;
    const why = typeof r.why === 'string' && /^[a-z][a-z0-9_-]{0,39}$/i.test(r.why) ? r.why : '';
    byRole.set(r.role, { role: r.role, was, now, why });
  }
  return [...byRole.values()].slice(0, LIST_MAX);
}

/** What a reply fell back on: the meta event's own `fallbacks` first (it also arrives when the turn has no routing decision), else the decision's. */
export function fallbacksFromMeta(meta: { fallbacks?: unknown; routingDecision?: unknown }): RouteFallback[] {
  const own = parseFallbacks(meta.fallbacks);
  if (own.length) return own;
  const d = meta.routingDecision;
  return d && typeof d === 'object' ? parseFallbacks((d as { fallbacks?: unknown }).fallbacks) : [];
}

/** A saved reply's list: the saved `routeFallbacks`, else the ones inside its saved decision. */
export function fallbacksOfReply(m: { routeFallbacks?: unknown; routingDecision?: unknown }): RouteFallback[] {
  const own = parseFallbacks(m.routeFallbacks);
  if (own.length) return own;
  const d = m.routingDecision;
  return d && typeof d === 'object' ? parseFallbacks((d as { fallbacks?: unknown }).fallbacks) : [];
}

export interface StaleRole { role: FallbackRole; model: string | null }

/** The 409's body read from the error the chat stream threw: only when it carries the server's `auto_roles_stale` code and the 409 status.
 *  `missing` is read defensively (an item that does not look right is left out, and an absent list is []); null when this is not that refusal. */
export function staleRolesOf(err: unknown): { missing: StaleRole[] } | null {
  const e = err as { code?: unknown; status?: unknown; missing?: unknown } | null;
  if (!e || typeof e !== 'object' || e.code !== 'auto_roles_stale' || e.status !== 409) return null;
  const seen = new Set<string>();
  const missing: StaleRole[] = [];
  for (const item of Array.isArray(e.missing) ? e.missing.slice(0, 20) : []) {
    if (!item || typeof item !== 'object') continue;
    const r = item as Record<string, unknown>;
    if (!isFallbackRole(r.role) || seen.has(r.role)) continue;
    seen.add(r.role);
    missing.push({ role: r.role, model: name(r.model) });
  }
  return { missing };
}
