"use strict";
// #221: no service-provided text reaches a client as the decision model. Since the 2026-12-01 rename (no model
// names in logic) the model is reported as the decision PROFILE id (decision-models.cjs): the endpoint gives the
// profile id when the service named the model that answered, null otherwise; the router shows only a known
// profile id. Whatever the service writes in `model` (a name, a URL, a key) is never passed on.
const test = require("node:test");
const assert = require("node:assert/strict");
const { PROFILE_IDS } = require("./decision-models.cjs");
const { createDecisionEndpoint } = require("./decision-endpoint.cjs");
const { createSystemOneRouter } = require("./system-one-router.cjs");

const env = { COWORK_DECISION_URL: "http://decision:8040" };
const options = [{ id: "a", label: "A" }, { id: "b", label: "B" }];

test("the reportable ids are the profile ids, and no model name is among them", () => {
  assert.deepEqual([...PROFILE_IDS], ["system-one", "typesafe"]);
});

async function endpointModel(reported, extraEnv = {}) {
  const endpoint = createDecisionEndpoint({ env: { ...env, ...extraEnv }, fetchImpl: async () => Response.json({
    selected: "b", scores: { a: 0.4, b: 0.6 }, ...(reported === undefined ? {} : { model: reported }) }) });
  return (await endpoint.choice({ state: "synthetic", question: "Pick", options })).metadata.model;
}

test("endpoint: a named model is reported as the profile id, never as the service's text; no name, null", async () => {
  for (const reported of ["convaiinnovations/laya", "synthetic/other-model", "https://private.example/key"]) {
    assert.equal(await endpointModel(reported), "system-one", reported);
  }
  assert.equal(await endpointModel("synthetic/x", { COWORK_DECISION_MODEL: "laya" }), "system-one", "the old id selects the same profile");
  for (const other of ["", "   ", 7, null, {}, ["x"], undefined]) {
    assert.equal(await endpointModel(other), null, JSON.stringify(other));
  }
});

async function routedModel(reported) {
  const router = createSystemOneRouter({ enabled: () => true, roles: () => ({ fast: "f", smart: "s" }),
    fallback: async () => "smart", log: () => {}, backend: { id: "decision-service", supports: () => true, locality: "local",
      decide: async () => ({ selected: "smart", scores: { fast: 0.2, smart: 0.8 },
        metadata: reported === undefined ? { calibrated: false } : { model: reported, calibrated: false } }) } });
  const { routingDecision } = await router.classifyWithDetails("explain synthetic things in detail please");
  assert.equal(routingDecision.status, "accepted");
  assert.equal(routingDecision.selectedRole, "smart");
  return routingDecision.model;
}

test("router: a known profile id is shown on an accepted decision, every other value is nulled and routing is unchanged", async () => {
  for (const id of PROFILE_IDS) assert.equal(await routedModel(id), id);
  for (const other of ["convaiinnovations/laya", "synthetic/other-model", "SYSTEM-ONE", " system-one", "", 7, null, {}, undefined]) {
    assert.equal(await routedModel(other), null, JSON.stringify(other));
  }
});
