# The Node Code executor is gone from noevia-core (area cw)

noevia-core no longer has `server/code-service.cjs`, `code-harness.cjs`, `code-pipeline.cjs`, `code-pipeline-verify.cjs`,
`code-review.cjs`, `planner-plan.cjs`, `role-engine.cjs` or `routes/code.cjs`: the front runs every Code task
(bins/noevia-server/src/code_routes.rs). Their behaviour is pinned here by the fixtures they recorded, which the replays
keep reading unchanged:

| deleted Node module (and its tests) | recorded fixture | replay |
|---|---|---|
| code-service.cjs (code-service.test.cjs, routes/code.test.cjs) | crates/code-harness/tests/fixtures/service-node.v1.json | crates/code-harness/tests/service.rs |
| code-harness.cjs (code-harness.test.cjs, task-lifecycle-authority.test.cjs) | executor-node.v1.json, files-node.v1.json, session-node.v1.json, code-harness.v1.json | executor.rs, files.rs, session.rs, fixtures.rs |
| code-review.cjs, the review gate (code-review.test.cjs) | review-gate-node.v1.json | review_gate.rs, review_service.rs |
| code-pipeline.cjs, code-pipeline-verify.cjs (code-pipeline*.test.cjs) | pipeline-service-node.v1.json, crates/code-pipeline/tests/fixtures/*, crates/code-verify/tests/fixtures/node.v1.json | pipeline_service.rs, crates/code-pipeline/tests/{driver,fixtures}.rs, crates/code-verify/tests/replay.rs |
| role-engine.cjs, planner-plan.cjs (role-engine.test.cjs, planner-plan.test.cjs) | crates/role-engine/tests/fixtures/role-engine.v1.json | crates/role-engine/tests/replay.rs |
| the whole route surface end to end | (recorded answers above) | bins/noevia-server/tests/code_native.rs |

To record again, run a recorder against a noevia-core checkout from before the deletion (core main `0e995b5` or
earlier): `node crates/code-harness/tools/gen-<x>-fixtures.cjs <that checkout>/server > ...`. The recorders are kept
for that; a recorder run against current core fails at its first `require`.
