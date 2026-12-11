import { fallbacksOfReply, type StaleRole } from '../../shared/route-fallbacks';
import { modelDisplayName } from '../../shared/model-display-name';
import type { RouteFallback } from '../../shared/types';
import '../i18n/chat';
import '../i18n/settings';
import { t, type V2Key } from '../i18n';

// #3505: the sentences for a role that answered with another model (the route's "why") and for the chat's 409 when every role's model is gone. Fixed,
// translated words: the server's `why` code picks one of them (an unknown code gets the general one), and the only text that comes from the server is a
// model name, shown as a name and never read for meaning. The role names are the ones Settings uses (settings.engine.role.*). Pure, no React.

const roleName = (role: RouteFallback['role']): string => (role === 'chat' ? t('chat.model.sectionThisChat') : t(`settings.engine.role.${role}` as V2Key));

/** One replaced role as a sentence: "The Smart role used B because A is no longer installed." */
export function fallbackSentence(f: RouteFallback): string {
  // #223: the chat's own model is gone: it is not one of Settings' roles, so it has its own words.
  if (f.role === 'chat') { const p = { now: modelDisplayName(f.now), was: modelDisplayName(f.was) }; if (f.why === 'model_gone') return t('chat.route.fallback.chatModelGone', p); if (f.why === 'load_failed') return t('chat.route.fallback.chatLoadFailed', p); return t('chat.route.fallback.chatGeneral', p); }
  const params = { role: roleName(f.role), now: modelDisplayName(f.now), was: modelDisplayName(f.was) };
  return f.why === 'model_gone' ? t('chat.route.fallback.modelGone', params) : t('chat.route.fallback.general', params);
}

/** What a reply shows about its replaced roles: nothing for a reply without any, else one sentence per role. Never throws. */
export function fallbackNotes(reply: { routeFallbacks?: unknown; routingDecision?: unknown }): string[] {
  return fallbacksOfReply(reply).map(fallbackSentence);
}

/** The chat's 409 `auto_roles_stale` as one sentence naming the gone roles, with their models when the server sent them: "Auto can't answer: Fast (A), Smart (B) use models that ...". */
export function staleRolesSentence(missing: readonly StaleRole[]): string {
  if (!missing.length) return t('chat.failure.rolesStaleUnnamed');
  const roles = missing.map((m) => (m.model ? `${roleName(m.role)} (${modelDisplayName(m.model)})` : roleName(m.role))).join(', ');
  return t('chat.failure.rolesStale', { roles });
}
