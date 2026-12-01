import type { AutoRoles } from '../../shared/api';
import type { InstalledModel } from '../../shared/types';
import { isChatGenerationModel, isListableChatRow } from '../../shared/model-kind';

// The rules behind Settings > Models & routing > Automatic roles. Pure, so the whole-body save (the part that is easy to get
// wrong) is tested without a screen. The server (noevia-rs auto_roles_routes.rs, `prepared`) rejects the WHOLE save when any role
// names a model its own engine does not list (400 "unknown model(s)": a model another machine serves is not in that list), and
// Fast and Smart cannot be empty (400): one save therefore has to replace or clear every unusable role at once. The engine lists a
// model whose last load failed (only a missing file drops it, `missing` in the same file), so a failed-load model is usable. Every role
// also needs a CHAT model (400 "The <role> role needs a chat model"): a system, embedding or reranking model is listed but refused.

export const ROLE_ORDER = ['fast', 'smart', 'code', 'creative', 'vision'] as const;
export type RoleId = (typeof ROLE_ORDER)[number];
/** Fast and Smart must always hold a model; the other three can be left to Automatic. */
export const REQUIRED_ROLES: readonly RoleId[] = ['fast', 'smart'];
export const isRequiredRole = (role: RoleId): boolean => REQUIRED_ROLES.includes(role);

/** The five roles as the editor holds them: a model name, or '' for "not set". */
export type RolesDraft = Record<RoleId, string>;

/** What GET /api/auto-roles said, kept to the fields this editor reads. Unknown or missing fields are ignored. */
export interface RolesReply {
  configured: boolean;
  roles: RolesDraft;
  /** Roles the server itself reported as naming a model it does not serve. */
  missing: Partial<Record<RoleId, string>>;
  /** Roles another inference machine serves: the model is not in this machine's list, so the server refuses it; the person replaces it. */
  machine: Partial<Record<RoleId, { model: string; machine: string }>>;
}

const isRole = (v: unknown): v is RoleId => typeof v === 'string' && (ROLE_ORDER as readonly string[]).includes(v);
const isRecord = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v);

export function emptyDraft(): RolesDraft {
  return { fast: '', smart: '', code: '', creative: '', vision: '' };
}

/** Reads the reply defensively: a field that is absent or the wrong shape is skipped, never an error (older and newer servers differ). */
export function parseRolesReply(raw: unknown): RolesReply {
  const src = isRecord(raw) ? raw : {};
  const roles = emptyDraft();
  if (isRecord(src.roles)) for (const r of ROLE_ORDER) { const v = src.roles[r]; if (typeof v === 'string') roles[r] = v; }
  const missing: RolesReply['missing'] = {};
  if (Array.isArray(src.missing)) for (const m of src.missing) if (isRecord(m) && isRole(m.role) && typeof m.model === 'string') missing[m.role] = m.model;
  const machine: RolesReply['machine'] = {};
  if (Array.isArray(src.machineModels)) {
    for (const mm of src.machineModels) {
      if (!isRecord(mm) || typeof mm.model !== 'string' || !Array.isArray(mm.roles)) continue;
      const name = isRecord(mm.machine) && typeof mm.machine.name === 'string' ? mm.machine.name : '';
      for (const r of mm.roles) if (isRole(r) && roles[r] === mm.model) machine[r] = { model: mm.model, machine: name };
    }
  }
  return { configured: src.configured === true, roles, missing, machine };
}

/** A model whose last load failed but whose file is there: the server still lists and accepts it, so it is usable (and marked, not hidden). */
export const isFailedLoad = (m: InstalledModel): boolean => m.failed === true && !m.missingFile;

const seesImages = (m: InstalledModel): boolean => m.labels.some((l) => /^vision$/i.test(l));

/** The server's chat-model rule for a role, exactly (noevia-rs `bins/noevia-server/src/model_kind.rs` `is_chat_generation_model`, called by
 *  `bins/noevia-server/src/auto_roles_routes.rs` `prepared`: 400 "The <role> role needs a chat model"). A model is NOT a chat model only when it is
 *  the system (routing) model of the presets (the list's `system` flag), has an embed/rerank name pattern, or carries an embedding or reranking
 *  label. The name pattern and the label words live as data in shared/model-kind.ts, next to the same citation. Nothing else makes a model "not a
 *  chat model": `sidecarProtected` only stops it being unloaded or deleted, `servedElsewhere` and `missingFile` are about where or whether its file
 *  runs (the machine and gone paths), not about what kind of model it is.
 *  The list's `system` flag also covers a model flagged only by a path segment, which the role check itself does not look at; the client cannot tell
 *  the two apart, and the app calls both a system model, so a flagged model stays "not a chat model" here. */
export const isChatModel = (m: InstalledModel): boolean => m.system !== true && isChatGenerationModel(m.name, m.labels ?? []);

/** Whether an installed model can hold a role by the server's rule (see isChatModel). A failed-load model stays in. */
export const canHoldRole = (m: InstalledModel): boolean => isChatModel(m);

/** Whether a model is worth offering for a role: it can hold one, its file is there and it runs on this engine (a model served elsewhere is
 *  handled by the machine path and is not offered; it is never called "not a chat model" for that). */
export const offeredForRole = (m: InstalledModel): boolean => canHoldRole(m) && !m.missingFile && !m.servedElsewhere && isListableChatRow(m);

/** The installed models a role can hold (see offeredForRole). Vision lists vision models first. */
export function roleChoices(rows: readonly InstalledModel[], role?: RoleId): InstalledModel[] {
  const served = rows.filter(offeredForRole);
  if (role !== 'vision') return served;
  return [...served.filter(seesImages), ...served.filter((m) => !seesImages(m))];
}

/** `notChat`: the model is installed but is a system, embedding or reranking model, which the server refuses for any role (400 "needs a chat model"). */
export type RoleState = 'ok' | 'unset' | 'gone' | 'machine' | 'notChat';

/** Whether a role's value is usable. `rows` null means the model list could not be read: nothing is called gone then. A model is
 *  gone only when the server says its file is missing (`reply.missing`) or the installed list no longer has it, or has it with a
 *  missing file; a failed load is not "gone". A system, embedding or reranking model (the server's rule) is `notChat`. */
export function roleState(role: RoleId, value: string, reply: RolesReply, rows: readonly InstalledModel[] | null): RoleState {
  if (!value) return 'unset';
  if (reply.machine[role]?.model === value) return 'machine';
  if (!rows) return 'ok';
  if (reply.missing[role] === value) return 'gone';
  const found = rows.find((m) => m.name === value);
  if (!found || found.missingFile) return 'gone';
  return canHoldRole(found) ? 'ok' : 'notChat';
}

/** A role that cannot be saved as it stands: its model is gone, another machine serves it (this machine's list does not have it), or it is not a chat model. */
export const needsReplacing = (state: RoleState): boolean => state === 'gone' || state === 'machine' || state === 'notChat';

/** Which other role's model a gone role borrows first, nearest first (same order as the server's own fallback). */
const NEAREST: Record<RoleId, readonly RoleId[]> = {
  fast: ['smart', 'code', 'creative', 'vision'],
  smart: ['code', 'creative', 'fast', 'vision'],
  code: ['smart', 'creative', 'fast', 'vision'],
  creative: ['smart', 'fast', 'code', 'vision'],
  vision: ['smart', 'fast', 'code', 'creative'],
};

/** A sensible installed model for a role that needs replacing: Vision only ever gets a model labelled vision (none, when none is);
 *  the others borrow the nearest role that still works, else the first loaded chat model. A model that failed to load is only a last resort. Null when none fits. */
export function suggestFor(role: RoleId, draft: RolesDraft, reply: RolesReply, rows: readonly InstalledModel[]): string | null {
  const choices = roleChoices(rows, role);
  const healthy = choices.filter((m) => !isFailedLoad(m));
  const pool = healthy.length ? healthy : choices;
  if (!pool.length) return null;
  if (role === 'vision') { const seers = choices.filter(seesImages); return (seers.find((m) => !isFailedLoad(m)) ?? seers[0])?.name ?? null; }
  for (const other of NEAREST[role]) {
    const v = draft[other];
    if (v && roleState(other, v, reply, rows) === 'ok' && pool.some((m) => m.name === v)) return v;
  }
  return (pool.find((m) => m.loaded) ?? pool[0]).name;
}

export interface RolesPlan {
  /** The whole PUT body: all five keys, '' for an unset optional role. */
  body: AutoRoles & { code: string; creative: string; vision: string };
  /** Required roles that are empty or gone: the save is blocked until the person picks a model. */
  unresolved: RoleId[];
  /** Optional roles that were gone, served by another machine, or not a chat model, and are sent as '' (Automatic), so the server does not reject the whole save. */
  cleared: RoleId[];
  /** Why each unresolved or cleared role cannot be sent as it is, so a message can say it plainly and tell the cases apart (gone, served by another machine, not a chat model). */
  reasons: Partial<Record<RoleId, RoleState>>;
}

/** One save that replaces or clears every unusable role at once. The server needs Fast and Smart to hold a model it lists and takes an
 *  empty name for the other three (an omitted Creative would keep the old name, so it is sent empty too): a role another machine
 *  serves cannot be sent as it is, so it is sent empty when optional and blocks the save when required. */
export function buildRolesBody(draft: RolesDraft, reply: RolesReply, rows: readonly InstalledModel[] | null): RolesPlan {
  const out = emptyDraft();
  const unresolved: RoleId[] = [];
  const cleared: RoleId[] = [];
  const reasons: RolesPlan['reasons'] = {};
  for (const role of ROLE_ORDER) {
    const value = draft[role];
    const state = roleState(role, value, reply, rows);
    if (state === 'ok') out[role] = value;
    else if (isRequiredRole(role)) { unresolved.push(role); reasons[role] = state; }
    else if (needsReplacing(state)) { cleared.push(role); reasons[role] = state; }
  }
  return { body: out, unresolved, cleared, reasons };
}

/** After a refused save, the editor re-reads the lists. The person's own unsaved picks stay where they are still usable; every other
 *  role takes what the server holds now. */
export function mergeAfterRefresh(oldSaved: RolesDraft, draft: RolesDraft, reply: RolesReply, rows: readonly InstalledModel[] | null): RolesDraft {
  const out = emptyDraft();
  for (const role of ROLE_ORDER) {
    const edited = draft[role] !== oldSaved[role];
    const usable = !needsReplacing(roleState(role, draft[role], reply, rows));
    out[role] = edited && usable ? draft[role] : reply.roles[role];
  }
  return out;
}

export const sameDraft = (a: RolesDraft, b: RolesDraft): boolean => ROLE_ORDER.every((r) => a[r] === b[r]);

/** After a refused save: which of the roles that were SENT (the non-empty ones of the PUT body, never the unsaved draft) the fresh lists now
 *  call unusable. Judging the draft would blame a role the person only edited (Code) when the real cause was one that was sent (Fast). */
export interface RefusalCauses { machine: RoleId[]; gone: RoleId[]; notChat: RoleId[]; sent: RoleId[] }
export function refusalCauses(sent: RolesDraft, reply: RolesReply, rows: readonly InstalledModel[] | null): RefusalCauses {
  const roles = ROLE_ORDER.filter((r) => sent[r] !== '');
  const by = (state: RoleState) => roles.filter((r) => roleState(r, sent[r], reply, rows) === state);
  return { machine: by('machine'), gone: by('gone'), notChat: by('notChat'), sent: [...roles] };
}

/** Which of the SENT roles the server's own refusal text names, when the text tells them apart; null when it does not (the caller then keeps the
 *  wording that names every sent role). The two bodies that name something (noevia-rs `auto_roles_routes.rs` `prepared`):
 *  - 400 "The <role> role needs a chat model; ..." names the role itself (the first one it finds, so one role);
 *  - 400 "unknown model(s): a, b" names the MODELS, so the roles are the sent ones holding those names.
 *  Anything else ("both fast and smart model names are required", a body this app does not know) is null: never a guess. */
export function rejectedRoles(e: unknown, sent: RolesDraft): RoleId[] | null {
  const text = e && typeof e === 'object' && typeof (e as { message?: unknown }).message === 'string' ? (e as { message: string }).message : '';
  const chat = /^The (fast|smart|code|creative|vision) role needs a chat model\b/.exec(text);
  if (chat && isRole(chat[1]) && sent[chat[1]] !== '') return [chat[1]];
  const unknown = /^unknown model\(s\): (.+)$/s.exec(text);
  if (!unknown) return null;
  // A model name may itself hold ", ": a role is rejected when its whole name is in the list, as the server joined it.
  const list = unknown[1];
  const hit = ROLE_ORDER.filter((r) => sent[r] !== '' && (`, ${list}, `).includes(`, ${sent[r]}, `));
  return hit.length ? hit : null;
}

/** The translated key for a failed save: fixed plain sentences, keyed on the server's stable code (or the status), never its own text. */
export function saveFailureKey(e: unknown): 'settings.engine.roles.errForbidden' | 'settings.engine.roles.errStale' | 'settings.engine.roles.errRejected' | 'settings.engine.roles.errGeneric' {
  const err = (e && typeof e === 'object' ? e : {}) as { code?: unknown; status?: unknown };
  if (err.code === 'auto_roles_stale') return 'settings.engine.roles.errStale';
  if (err.status === 403) return 'settings.engine.roles.errForbidden';
  if (err.status === 400 || err.status === 409 || err.status === 422) return 'settings.engine.roles.errRejected';
  return 'settings.engine.roles.errGeneric';
}

/** A save the server refused for what was in it (not a missing right or a broken connection): the lists are re-read after it. */
export function isRefusal(e: unknown): boolean {
  const status = (e && typeof e === 'object' ? (e as { status?: unknown }).status : undefined);
  return status === 400 || status === 409 || status === 422;
}
