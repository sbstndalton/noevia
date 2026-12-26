'use strict';
// Whether an answer rests on the chat alone, as far as this server put things before the model: no file, picture or excerpt of a
// project, no list of its Code tasks, and a turn that was not kept here as sensitive. Said on the turn's `meta` event and saved with
// the answer; the front lets an answer of another model go along to one of the person's sign-ins only with it (sign_in_history.rs).
// Told by what the project HAS, not by what was found in it: a picture or an unnamed excerpt leaves no other trace. Instructions and
// memories stand behind every answer and are not told apart. chat_prepare_native.rs `chat_only` says the same for the front's own turns.
const none = (list) => list === undefined || list === null || (Array.isArray(list) && list.length === 0);

function chatOnly({ project, routeTarget, provider, own, env = process.env }) {
  if (!/^(1|true)$/i.test(String(env.NOEVIA_FEATURE_SIGN_IN_OTHER_ANSWERS || ''))) return undefined;
  if (routeTarget && routeTarget.route !== 'cloud') return undefined;
  // A model at an address somebody added may be an agent with tools and notes of its own. Known: this server's engine, its machines, the cloud model.
  if (!provider || !(provider.id === own || provider.machine || routeTarget?.route === 'cloud')) return undefined;
  if (project) {
    if (!none(project.files) || !none(project.assets)) return undefined;
    try { if (require('./shared-context.cjs').read(project).chat) return undefined; } catch { return undefined; }
  }
  return true;
}
module.exports = { chatOnly };
