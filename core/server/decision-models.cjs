'use strict';
const { STANDARD, COMPACT } = require('./decision-wording.cjs');
// #1639: which decision profile serves a decision endpoint, and what follows from it: the wire protocol,
// the wording the callers use, and the calibration temperature applied to its scores.
//
// The profile is an explicit id the operator sets next to the endpoint's URL (COWORK_DECISION_MODEL, and
// COWORK_SENSITIVITY_DECISION_MODEL for the sensitivity override), never a file name or a name the
// service reports: wording must be chosen before the first request is sent. Unset or unknown ids get the
// default profile, which is exactly what every release before #1639 sent: the /v1/decisions contract, the
// standard wording and no temperature.
//
// Adding or changing a profile changes what production sends; the compact wording (behind 'typesafe') was
// tuned and measured on the #1639 split (tools/decision-eval), the temperature fitted there (T 0.45).

// Owner order 2026-12-01: the profiles are keyed by the decision PROTOCOL a service speaks, never by a model name:
// any system-one model behind the endpoint fills it.
//   'system-one'  POST /v1/decisions { state, question, options } -> { selected, scores, model, ... } (services/laya's
//                 contract), the standard wording, no temperature. The default.
//   'typesafe'    the TypeSafe /v1/decisions protocol (a bearer key), the compact wording and the calibration temperature
//                 fitted on the #1639 split (T 0.45). The model the TypeSafe server should run is configuration:
//                 NOEVIA_DECISION_SERVED_MODEL (or COWORK_DECISION_SERVED_MODEL).
const PROFILES = Object.freeze({
  'system-one': Object.freeze({ id: 'system-one', protocol: 'decisions', wording: STANDARD, temperature: 1 }),
  typesafe: Object.freeze({ id: 'typesafe', protocol: 'typesafe', wording: COMPACT, temperature: 0.45 }),
});
// Persisted values (the `decision:configuration` row's `model`, COWORK_DECISION_MODEL) from before the rename name the
// profile by a model id. They are read here and nowhere else; new saves write the profile id (phase 1 of the rename:
// read old, write new). LEGACY_TYPESAFE_SERVED_MODEL is what the old TypeSafe setting sent, used only while a
// deployment still names that old id and sets no served model.
const LEGACY_PROFILE_IDS = Object.freeze({ laya: 'system-one', 'kev-0.8b': 'typesafe' });
const LEGACY_TYPESAFE_SERVED_MODEL = 'ollaya.dev/library/kev:0.8b';
/** The old id that names `profileId` (for the one-release `legacyModel` field), or null. */
function legacyIdOf(profileId) {
  return Object.keys(LEGACY_PROFILE_IDS).find((k) => LEGACY_PROFILE_IDS[k] === profileId) || null;
}

/** A profile id from an operator value: a profile id, an old model id mapped to its profile, or '' (unknown/unset). */
function normalizeProfileId(id) {
  const key = typeof id === 'string' ? id.trim().toLowerCase() : '';
  if (Object.prototype.hasOwnProperty.call(PROFILES, key)) return key;
  return Object.prototype.hasOwnProperty.call(LEGACY_PROFILE_IDS, key) ? LEGACY_PROFILE_IDS[key] : '';
}

/** The profile for an operator-set id (profile id or old model id); unset or unknown: the default, 'system-one'. */
function profileFor(id) {
  return PROFILES[normalizeProfileId(id) || 'system-one'];
}

/** True when `id` names a known profile, by its id or an old id (for a startup warning on a typo). Unset counts as known. */
function knownModel(id) {
  const key = typeof id === 'string' ? id.trim().toLowerCase() : '';
  return !key || !!normalizeProfileId(key);
}

const isLegacyTypesafe = (id) => LEGACY_PROFILE_IDS[typeof id === 'string' ? id.trim().toLowerCase() : ''] === 'typesafe';

/** The model a TypeSafe server is asked to run: NOEVIA_DECISION_SERVED_MODEL, else COWORK_DECISION_SERVED_MODEL, else what
 *  the old TypeSafe setting sent, while the deployment (COWORK_DECISION_MODEL) or the chosen id still names the old
 *  TypeSafe id. A Settings save writes `typesafe` for an old id, so the deployment's old id alone keeps the served model
 *  (review of #3525, B1). null when none applies. */
function servedModelFor(env = process.env, chosenId = env.COWORK_DECISION_MODEL) {
  for (const k of ['NOEVIA_DECISION_SERVED_MODEL', 'COWORK_DECISION_SERVED_MODEL']) {
    const v = typeof env[k] === 'string' ? env[k].trim() : '';
    if (v && v.length <= 200) return v;
  }
  return isLegacyTypesafe(chosenId) || isLegacyTypesafe(env.COWORK_DECISION_MODEL) ? LEGACY_TYPESAFE_SERVED_MODEL : null;
}

/** The /v1/decisions service's own key (#3096): NOEVIA_SYSTEM_ONE_API_KEY, else the old LAYA_API_KEY. A blank new key
 *  counts as unset, so it never hides a real old one. */
function systemOneKeyFrom(env = process.env) {
  for (const k of ['NOEVIA_SYSTEM_ONE_API_KEY', 'LAYA_API_KEY']) {
    if (typeof env[k] === 'string' && env[k].trim()) return env[k];
  }
  return undefined;
}

/** The profile ids a reply may be reported as (#221: only a known id ever reaches a client). */
const PROFILE_IDS = Object.freeze(Object.keys(PROFILES));

/** Scores sharpened (T < 1) or flattened (T > 1) by a calibration temperature: s^(1/T), renormalised.
 *  T 1 (or anything not a positive finite number) returns the scores object itself, untouched. The
 *  order of the options, and so the argmax, never changes. */
function tempered(scores, temperature) {
  if (!(Number.isFinite(temperature) && temperature > 0) || temperature === 1) return scores;
  const ids = Object.keys(scores);
  const w = ids.map((id) => Math.max(scores[id], 1e-9) ** (1 / temperature));
  const z = w.reduce((a, b) => a + b, 0);
  return Object.fromEntries(ids.map((id, i) => [id, w[i] / z]));
}

module.exports = { PROFILES, PROFILE_IDS, LEGACY_PROFILE_IDS, legacyIdOf, normalizeProfileId, profileFor, knownModel, servedModelFor, systemOneKeyFrom, tempered };
