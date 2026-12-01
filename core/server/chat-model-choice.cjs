'use strict';
// Per-chat model choice on a turn Node runs (noevia-rs chat_model.rs, `perChatModel`). The Rust front's native
// prepare honours a chat's own `routing` / `model`; a turn it defers to Node (brain context, skills ledger, routing
// modes, ...) is relayed with the same body and, when the front's switch is on, the header
// rust-chat-turn.cjs CHOICE_HEADER. Only then are the fields read here; without it they are ignored, as before.
//
// | body                                          | choice                                                   |
// |-----------------------------------------------|----------------------------------------------------------|
// | neither field (or both null)                  | inherit: the project's setting, else the account default |
// | routing "auto" (model absent or null)         | auto: true Auto, even where the project holds a model    |
// | model "<id>" (routing absent or "manual")     | manual: that model, on this box's engine                 |
// | anything else                                 | invalid: 400 chat_model_invalid, never ignored           |
//
// No model name decides anything here: a manual id is only compared with the served catalogue.

/** The longest `model`, in UTF-16 units: server-projects chats.rs CHAT_MODEL_MAX (what a saved chat holds). */
const MODEL_MAX = 400;
const INVALID_CODE = 'chat_model_invalid';
const UNAVAILABLE_CODE = 'chat_model_unavailable';
const NOT_CHAT_CODE = 'chat_model_not_chat';
const INVALID_TEXT = 'The model choice for this chat is not valid. Pick Auto or a model from the list.';
const INHERIT = Object.freeze({ kind: 'inherit', model: null });

const nullish = (v) => v === undefined || v === null;

/** The choice a turn's body carries: { kind: 'inherit'|'auto'|'manual', model } or { kind: 'invalid' }. */
function parse(body) {
  if (!body || typeof body !== 'object' || Array.isArray(body)) return INHERIT;
  const r = body.routing, m = body.model;
  let routing = null, model = null;
  if (!nullish(r)) {
    if (r !== 'auto' && r !== 'manual') return { kind: 'invalid', model: null };
    routing = r;
  }
  if (!nullish(m)) {
    if (typeof m !== 'string' || !m || m.length > MODEL_MAX) return { kind: 'invalid', model: null };
    model = m;
  }
  if (routing === null && model === null) return INHERIT;
  if (routing === 'auto' && model === null) return { kind: 'auto', model: null };
  if (routing !== 'auto' && model !== null) return { kind: 'manual', model };
  return { kind: 'invalid', model: null };
}

/** The choice for this turn: read only when the front asked for it (`honoured`), else inherit (today's turn). */
function fromTurn(body, honoured) {
  return honoured ? parse(body) : INHERIT;
}

const invalidAnswer = () => ({ error: INVALID_TEXT, code: INVALID_CODE });
const unavailableAnswer = (model) => ({
  error: `The model chosen for this chat (${model}) is not available on this server any more. Pick another model or Auto for this chat.`,
  code: UNAVAILABLE_CODE,
});
const notChatAnswer = (model) => ({
  error: `${model} is an embedding, reranking or routing model and cannot answer chat messages — pick a chat model in the model popup.`,
  code: NOT_CHAT_CODE,
});

module.exports = { MODEL_MAX, INVALID_CODE, UNAVAILABLE_CODE, NOT_CHAT_CODE, INHERIT, parse, fromTurn, invalidAnswer, unavailableAnswer, notChatAnswer };
