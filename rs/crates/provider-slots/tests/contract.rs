//! Table tests for the slots contract (plan §1): every §1.5 validation code, seeding from
//! auto-roles fixtures, the member redaction snapshot and the status view. Fixtures use
//! `model-a`, `model-b`, ... only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use provider_slots::*;
use serde_json::{json, Value};

fn fact(id: &str, driver: &str, cloud: bool) -> ProviderFact {
    ProviderFact {
        id: id.into(),
        driver: driver.into(),
        driver_label: format!("{driver} label"),
        cloud,
        enabled: true,
        selectable: true,
        private: false,
        member_visible: false,
        catalogue: None,
    }
}

fn models(list: &[(&str, &str)]) -> Option<Vec<CatalogueModel>> {
    Some(
        list.iter()
            .map(|(id, kind)| CatalogueModel {
                id: (*id).into(),
                kind: (*kind).into(),
            })
            .collect(),
    )
}

/// The default engine row (known catalogue), a disabled row, a cloud row with an unknown
/// catalogue, a shared ChatGPT row and an administrator-private local row.
fn facts() -> Facts {
    let mut default = fact("default", "noevia-engine", false);
    default.member_visible = true;
    default.catalogue = models(&[
        ("model-a", "chat"),
        ("model-b", "chat"),
        ("model-c", "vision"),
        ("model-e", "embedding"),
        ("model-r", "reranker"),
        ("model-d", "decision"),
    ]);
    let mut off = fact("prov-off", "openai-compatible", false);
    off.enabled = false;
    let cloud = fact("prov-cloud", "openai", true);
    let mut gpt = fact("shared-gpt", "chatgpt", true);
    gpt.selectable = false;
    let mut private = fact("prov-1764720000000-pr1v8t", "openai-compatible", false);
    private.private = true;
    private.catalogue = models(&[("model-p", "chat")]);
    let gpus = [
        EngineGpu {
            id: "card0".into(),
            vram_mib: Some(16_000),
        },
        EngineGpu {
            id: "card1".into(),
            vram_mib: Some(16_000),
        },
    ];
    Facts {
        viewer: ADMIN_A.into(),
        providers: vec![default, off, cloud, gpt, private],
        devices: devices_from_engine(Some(gpus.as_slice())),
    }
}

/// The administrator whose facts [`facts`] are (the private row is theirs).
const ADMIN_A: &str = "admin-a";

/// Another account's facts: the same instance rows without `admin-a`'s private one.
fn facts_of(viewer: &str) -> Facts {
    let mut f = facts();
    f.viewer = viewer.into();
    f.providers.retain(|p| !p.private);
    f
}

fn seeds() -> Seeds {
    Seeds {
        default_provider: "default".into(),
        decision: Some("model-d".into()),
        embedding: Some("model-e".into()),
        ..Seeds::default()
    }
    .with_auto_roles(&fixture("auto-roles.json"))
}

fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Runs a collection write against the empty file (all seeded); `Err` is the refusal.
fn write(body: Value, force: bool) -> Result<Vec<Row>, SlotError> {
    write_over(&Stored::default(), body, force)
}

fn write_over(stored: &Stored, body: Value, force: bool) -> Result<Vec<Row>, SlotError> {
    let w = parse_collection(&body)?;
    let s = seeds();
    let next = apply(stored, &s, &w.patches, &facts());
    let changed: Vec<Slot> = w.patches.iter().map(|(slot, _)| *slot).collect();
    validate(&effective(&next, &s), &changed, &facts(), force)?;
    Ok(rows(&next, &s))
}

fn code(body: Value) -> (&'static str, Option<String>, Option<String>, u16) {
    let e = write(body, false).expect_err("write should be refused");
    (e.code, e.slot, e.field, e.status)
}

fn one(slot: &str, patch: Value) -> Value {
    json!({"generation": 0, "slots": {slot: patch}})
}

#[test]
fn every_validation_code_is_refused_with_its_slot_and_field() {
    // (body, code, slot, field)
    let cases: Vec<(Value, &str, &str, &str)> = vec![
        (json!({"slots": {}}), "generation_required", "", ""),
        (
            json!({"generation": -1, "slots": {}}),
            "generation_required",
            "",
            "",
        ),
        (
            one("bogus_slot", json!({})),
            "unknown_slot",
            "bogus_slot",
            "",
        ),
        (json!({"generation": 0}), "invalid_body", "", "slots"),
        (json!([1]), "invalid_body", "", ""),
        (
            one("fast_worker", json!({"surprise": 1})),
            "invalid_body",
            "fast_worker",
            "surprise",
        ),
        (
            one("fast_worker", json!({"enabled": "yes"})),
            "invalid_body",
            "fast_worker",
            "enabled",
        ),
        (
            one(
                "fast_worker",
                json!({"providerId": "prov-nope", "modelId": "model-a"}),
            ),
            "unknown_provider",
            "fast_worker",
            "providerId",
        ),
        (
            one(
                "fast_worker",
                json!({"providerId": "shared-gpt", "modelId": "model-a"}),
            ),
            "unknown_provider",
            "fast_worker",
            "providerId",
        ),
        (
            one("image_gen", json!({"modelId": "model-a"})),
            "unknown_provider",
            "image_gen",
            "providerId",
        ),
        (
            one("fast_worker", json!({"providerId": 7})),
            "unknown_provider",
            "fast_worker",
            "providerId",
        ),
        (
            one(
                "fast_worker",
                json!({"providerId": "prov-off", "modelId": "model-a"}),
            ),
            "provider_disabled",
            "fast_worker",
            "providerId",
        ),
        (
            one(
                "fast_worker",
                json!({"providerId": "default", "modelId": "model-z"}),
            ),
            "model_missing",
            "fast_worker",
            "modelId",
        ),
        (
            one("fast_worker", json!({"modelId": ""})),
            "model_missing",
            "fast_worker",
            "modelId",
        ),
        (
            one("retrieval", json!({"modelId": "model-a"})),
            "kind_mismatch",
            "retrieval",
            "modelId",
        ),
        (
            one("fast_worker", json!({"modelId": "model-e"})),
            "kind_mismatch",
            "fast_worker",
            "modelId",
        ),
        (
            one(
                "image_gen",
                json!({"providerId": "default", "modelId": "model-a"}),
            ),
            "kind_mismatch",
            "image_gen",
            "modelId",
        ),
        (
            one("fast_worker", json!({"policy": {"residency": "on_demand"}})),
            "residency_not_allowed",
            "fast_worker",
            "policy.residency",
        ),
        (
            one("fast_worker", json!({"policy": {"residency": "always"}})),
            "residency_not_allowed",
            "fast_worker",
            "policy.residency",
        ),
        (
            one("fast_worker", json!({"policy": {"devicePin": "npu"}})),
            "device_not_allowed",
            "fast_worker",
            "policy.devicePin",
        ),
        (
            one("code_rag", json!({"policy": {"devicePin": "both"}})),
            "device_not_allowed",
            "code_rag",
            "policy.devicePin",
        ),
        (
            // A cloud driver must be pinned to `cloud`.
            one(
                "creative",
                json!({"providerId": "prov-cloud", "modelId": "model-x"}),
            ),
            "device_not_allowed",
            "creative",
            "policy.devicePin",
        ),
        (
            // `cloud` only for a cloud driver.
            one(
                "creative",
                json!({"providerId": "default", "modelId": "model-a", "policy": {"devicePin": "cloud"}}),
            ),
            "device_not_allowed",
            "creative",
            "policy.devicePin",
        ),
        (
            // fast_worker is seeded resident on gpu1.
            one("code_rag", json!({"policy": {"devicePin": "gpu1"}})),
            "device_conflict",
            "code_rag",
            "policy.devicePin",
        ),
        (
            // The engine advertises gpu0, gpu1, both and cpu; no npu lane yet.
            one("retrieval", json!({"policy": {"devicePin": "npu"}})),
            "device_unavailable",
            "retrieval",
            "policy.devicePin",
        ),
        (
            one("fast_worker", json!({"policy": {"idleTtlSeconds": 600}})),
            "ttl_range",
            "fast_worker",
            "policy.idleTtlSeconds",
        ),
        (
            one("creative", json!({"policy": {"idleTtlSeconds": null}})),
            "ttl_range",
            "creative",
            "policy.idleTtlSeconds",
        ),
        (
            one("creative", json!({"policy": {"idleTtlSeconds": 59}})),
            "ttl_range",
            "creative",
            "policy.idleTtlSeconds",
        ),
        (
            one("creative", json!({"policy": {"idleTtlSeconds": 86_401}})),
            "ttl_range",
            "creative",
            "policy.idleTtlSeconds",
        ),
        (
            one("creative", json!({"policy": {"idleTtlSeconds": "x"}})),
            "ttl_range",
            "creative",
            "policy.idleTtlSeconds",
        ),
        (
            one(
                "creative",
                json!({"policy": {"minComplexityThreshold": 101}}),
            ),
            "threshold_range",
            "creative",
            "policy.minComplexityThreshold",
        ),
        (
            one(
                "creative",
                json!({"policy": {"minComplexityThreshold": -1}}),
            ),
            "threshold_range",
            "creative",
            "policy.minComplexityThreshold",
        ),
        (
            one(
                "creative",
                json!({"policy": {"minComplexityThreshold": 4.5}}),
            ),
            "threshold_range",
            "creative",
            "policy.minComplexityThreshold",
        ),
        (
            one(
                "creative",
                json!({"policy": {"minPromptTokens": 1_000_001}}),
            ),
            "threshold_range",
            "creative",
            "policy.minPromptTokens",
        ),
        (
            one("creative", json!({"policy": {"maxSwapWaitMs": 120_001}})),
            "threshold_range",
            "creative",
            "policy.maxSwapWaitMs",
        ),
        (
            one(
                "creative",
                json!({"policy": {"overflowOrder": ["fast_worker", "code_rag", "retrieval", "system_one", "sota_local"]}}),
            ),
            "overflow_invalid",
            "creative",
            "policy.overflowOrder",
        ),
        (
            one(
                "creative",
                json!({"policy": {"overflowOrder": ["fast_worker", "fast_worker"]}}),
            ),
            "overflow_invalid",
            "creative",
            "policy.overflowOrder",
        ),
        (
            one(
                "creative",
                json!({"policy": {"overflowOrder": ["creative"]}}),
            ),
            "overflow_invalid",
            "creative",
            "policy.overflowOrder",
        ),
        (
            one(
                "creative",
                json!({"policy": {"overflowOrder": ["image_gen"]}}),
            ),
            "overflow_invalid",
            "creative",
            "policy.overflowOrder",
        ),
        (
            one(
                "creative",
                json!({"policy": {"overflowOrder": ["nowhere"]}}),
            ),
            "overflow_invalid",
            "creative",
            "policy.overflowOrder",
        ),
        (
            one(
                "creative",
                json!({"policy": {"overflowOrder": ["cloud:prov-nope"]}}),
            ),
            "overflow_invalid",
            "creative",
            "policy.overflowOrder",
        ),
        (
            one(
                "creative",
                json!({"policy": {"overflowOrder": ["cloud:default"]}}),
            ),
            "overflow_invalid",
            "creative",
            "policy.overflowOrder",
        ),
        (
            one(
                "creative",
                json!({"policy": {"overflowOrder": ["cloud:shared-gpt"]}}),
            ),
            "overflow_invalid",
            "creative",
            "policy.overflowOrder",
        ),
        (
            one(
                "creative",
                json!({"policy": {"overflowOrder": "fast_worker"}}),
            ),
            "overflow_invalid",
            "creative",
            "policy.overflowOrder",
        ),
        (
            // code_rag -> fast_worker -> code_rag.
            one(
                "fast_worker",
                json!({"policy": {"overflowOrder": ["code_rag"]}}),
            ),
            "overflow_invalid",
            "fast_worker",
            "policy.overflowOrder",
        ),
        (
            one(
                "fast_worker",
                json!({"policy": {"plannerDelegateSlot": "code_rag"}}),
            ),
            "delegate_invalid",
            "fast_worker",
            "policy.plannerDelegateSlot",
        ),
        (
            one(
                "sota_local",
                json!({"policy": {"plannerDelegateSlot": "creative"}}),
            ),
            "delegate_invalid",
            "sota_local",
            "policy.plannerDelegateSlot",
        ),
        (
            one(
                "sota_local",
                json!({"policy": {"plannerDelegateSlot": "sota_local"}}),
            ),
            "delegate_invalid",
            "sota_local",
            "policy.plannerDelegateSlot",
        ),
        (
            one("sota_local", json!({"policy": {"plannerDelegateSlot": 3}})),
            "delegate_invalid",
            "sota_local",
            "policy.plannerDelegateSlot",
        ),
    ];
    for (body, want, slot, field) in cases {
        let shown = body.to_string();
        let (got, got_slot, got_field, status) = code(body);
        assert_eq!(got, want, "{shown}");
        assert_eq!(status, 400, "{shown}");
        assert_eq!(got_slot.as_deref().unwrap_or(""), slot, "{shown}");
        assert_eq!(got_field.as_deref().unwrap_or(""), field, "{shown}");
    }
}

#[test]
fn the_non_validation_codes_have_their_status_and_shape() {
    let e = SlotError::stale(7);
    assert_eq!(e.status, 409);
    assert_eq!(
        e.to_json(),
        json!({"error": "slots changed", "code": "stale_generation", "generation": 7})
    );
    let e = SlotError::too_large();
    assert_eq!((e.status, e.code), (413, "body_too_large"));
    let e = SlotError::confirm_required();
    assert_eq!((e.status, e.code), (400, "confirm_required"));
    let e = parse_single("bogus", &json!({"generation": 0})).unwrap_err();
    assert_eq!((e.status, e.code), (400, "unknown_slot"));
    let e = parse_single("fast_worker", &json!({"enabled": true})).unwrap_err();
    assert_eq!(e.code, "generation_required");
    let w = parse_single(
        "fast_worker",
        &json!({"generation": 3, "policy": {"devicePin": "gpu0"}}),
    )
    .unwrap();
    assert_eq!(w.generation, 3);
    assert_eq!(w.patches.len(), 1);
}

#[test]
fn the_first_failure_wins_and_slots_are_checked_in_listing_order() {
    let body = json!({"generation": 0, "slots": {
        "creative": {"policy": {"idleTtlSeconds": 1}},
        "fast_worker": {"policy": {"devicePin": "npu"}},
    }});
    let e = write(body, false).unwrap_err();
    assert_eq!(
        (e.code, e.slot.as_deref()),
        ("device_not_allowed", Some("fast_worker"))
    );
    // Within a slot the table's order: the provider before the residency.
    let e = write(
        one(
            "fast_worker",
            json!({"providerId": "prov-off", "modelId": "model-a", "policy": {"residency": "job_only"}}),
        ),
        false,
    )
    .unwrap_err();
    assert_eq!(e.code, "provider_disabled");
}

#[test]
fn accepted_writes_and_their_problems() {
    // A pin the engine does not advertise is accepted with force, then shows as a problem.
    let rows = write(
        one("retrieval", json!({"policy": {"devicePin": "npu"}})),
        true,
    )
    .unwrap();
    let retrieval = rows.iter().find(|r| r.slot == Slot::Retrieval).unwrap();
    assert_eq!(retrieval.source, Source::Stored);
    assert_eq!(
        problems(retrieval, &rows, &facts()),
        vec!["device_unavailable"]
    );
    // An unknown catalogue accepts any model and reports modelKnown null.
    let rows = write(
        one(
            "cloud_frontier",
            json!({"providerId": "prov-cloud", "modelId": "model-x"}),
        ),
        false,
    )
    .unwrap();
    let cf = rows.iter().find(|r| r.slot == Slot::CloudFrontier).unwrap();
    assert_eq!(model_known(cf, &facts()), None);
    assert!(cf.record.enabled);
    // Rerankers and embeddings both fit retrieval; vision fits a chat slot; a decision model fits
    // system_one only.
    write(one("retrieval", json!({"modelId": "model-r"})), false).unwrap();
    write(one("fast_worker", json!({"modelId": "model-c"})), false).unwrap();
    let e = write(one("fast_worker", json!({"modelId": "model-d"})), false).unwrap_err();
    assert_eq!(e.code, "kind_mismatch");
    // Moving both residents at once keeps one per lane.
    write(
        json!({"generation": 0, "slots": {
            "fast_worker": {"policy": {"devicePin": "gpu0"}},
            "code_rag": {"policy": {"devicePin": "gpu1"}},
        }}),
        false,
    )
    .unwrap();
    // A disabled resident does not hold its lane.
    write(
        json!({"generation": 0, "slots": {
            "fast_worker": {"enabled": false},
            "code_rag": {"policy": {"devicePin": "gpu1"}},
        }}),
        false,
    )
    .unwrap();
    // Valid overflow: a slot and an enabled cloud row.
    write(
        one(
            "creative",
            json!({"policy": {"overflowOrder": ["fast_worker", "cloud:prov-cloud"]}}),
        ),
        false,
    )
    .unwrap();
    // Clearing the provider unsets the slot.
    let rows = write(one("fast_worker", json!({"providerId": null})), false).unwrap();
    let fw = rows.iter().find(|r| r.slot == Slot::FastWorker).unwrap();
    assert_eq!(fw.source, Source::Unset);
    assert!(!fw.record.enabled);
    assert_eq!(fw.record.model_id, None);
}

#[test]
fn a_provider_problem_on_an_untouched_slot_never_refuses_another_write() {
    let mut stored = Stored::default();
    let mut r = Record::unset(Slot::CodeRag);
    r.provider_id = Some("prov-gone".into());
    r.model_id = Some("model-a".into());
    r.enabled = true;
    stored.slots.insert(Slot::CodeRag, r);
    let rows = write_over(
        &stored,
        one(
            "creative",
            json!({"policy": {"minComplexityThreshold": 10}}),
        ),
        false,
    )
    .unwrap();
    let code_rag = rows.iter().find(|r| r.slot == Slot::CodeRag).unwrap();
    assert_eq!(
        problems(code_rag, &rows, &facts()),
        vec!["provider_missing"]
    );
}

#[test]
fn seeding_reads_the_auto_roles_fixtures_and_is_never_stored() {
    let rows = rows(&Stored::default().slots, &seeds());
    let got: Vec<(&str, &str, Option<&str>)> = rows
        .iter()
        .map(|r| {
            (
                r.slot.as_str(),
                r.source.as_str(),
                r.record.model_id.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        got,
        vec![
            ("system_one", "seeded", Some("model-d")),
            ("retrieval", "seeded", Some("model-e")),
            ("fast_worker", "seeded", Some("model-a")),
            ("code_rag", "seeded", Some("model-c")),
            ("creative", "unset", None),
            ("sota_local", "seeded", Some("model-b")),
            ("image_gen", "unset", None),
            ("design_3d", "unset", None),
            ("cloud_frontier", "unset", None),
        ]
    );
    assert!(rows.iter().filter(|r| r.source == Source::Seeded).all(|r| r
        .record
        .provider_id
        .as_deref()
        == Some("default")
        && r.record.enabled));
    // The partial fixture: a missing role, a blank role and a non-string role all seed nothing.
    let partial = Seeds {
        default_provider: "default".into(),
        ..Seeds::default()
    }
    .with_auto_roles(&fixture("auto-roles-partial.json"));
    let rows2 = provider_slots::rows(&Stored::default().slots, &partial);
    let seeded: Vec<&str> = rows2
        .iter()
        .filter(|r| r.source == Source::Seeded)
        .map(|r| r.slot.as_str())
        .collect();
    assert_eq!(seeded, vec!["fast_worker"]);
    // No auto-roles file at all.
    let none = Seeds {
        default_provider: "default".into(),
        ..Seeds::default()
    }
    .with_auto_roles(&Value::Null);
    assert!(provider_slots::rows(&Stored::default().slots, &none)
        .iter()
        .all(|r| r.source == Source::Unset));
}

#[test]
fn a_patch_on_a_seeded_slot_stores_the_seed_plus_the_change() {
    let s = seeds();
    let w = parse_collection(&one("code_rag", json!({"policy": {"maxSwapWaitMs": 5000}}))).unwrap();
    let next = apply(&Stored::default(), &s, &w.patches, &facts());
    assert_eq!(next.len(), 1);
    let r = &next[&Slot::CodeRag];
    assert_eq!(r.model_id.as_deref(), Some("model-c"));
    assert_eq!(r.policy.max_swap_wait_ms, 5000);
    assert_eq!(r.policy.device_pin, Lane::Gpu0);
}

#[test]
fn the_file_round_trips_and_a_damaged_one_is_refused() {
    let s = seeds();
    let w = parse_collection(&one(
        "sota_local",
        json!({"policy": {"idleTtlSeconds": 900, "overflowOrder": ["fast_worker", "cloud:prov-cloud"]}}),
    ))
    .unwrap();
    let stored = Stored {
        generation: 4,
        updated_at: 1_796_217_600_000,
        updated_by: Some("user-1".into()),
        slots: apply(&Stored::default(), &s, &w.patches, &facts()),
    };
    let text = serde_json::to_string_pretty(&stored.to_json()).unwrap();
    assert_eq!(Stored::parse(&text).unwrap(), stored);
    for damaged in [
        "",
        "[]",
        r#"{"version":2,"generation":1,"slots":{}}"#,
        r#"{"version":1,"slots":{}}"#,
        r#"{"version":1,"generation":1,"slots":[]}"#,
        r#"{"version":1,"generation":1,"slots":{"fast_worker":{"policy":{"residency":7}}}}"#,
    ] {
        assert!(Stored::parse(damaged).is_err(), "{damaged}");
    }
    // A slot this build does not know is ignored.
    let s = Stored::parse(r#"{"version":1,"generation":2,"slots":{"later_slot":{}}}"#).unwrap();
    assert_eq!(s.generation, 2);
    assert!(s.slots.is_empty());
}

#[test]
fn member_redaction_snapshot() {
    let mut stored = Stored::default();
    let mut private = Record::unset(Slot::Creative);
    private.provider_id = Some("prov-1764720000000-pr1v8t".into());
    private.model_id = Some("model-p".into());
    private.provider_owner = Some(ADMIN_A.into());
    private.enabled = true;
    stored.slots.insert(Slot::Creative, private);
    let mut cloud = Record::unset(Slot::CloudFrontier);
    cloud.provider_id = Some("prov-cloud".into());
    cloud.model_id = Some("model-x".into());
    cloud.enabled = true;
    stored.slots.insert(Slot::CloudFrontier, cloud);
    let rows = rows(&stored.slots, &seeds());
    // A member: admin-a's private row serves admin-a only (R4), so creative is answered by nobody.
    let got = member_view(&rows, &facts_of("member-b"));
    let engine = json!({"kind": "local", "label": "noevia-engine label"});
    let want = json!({"slots": [
        {"slot": "system_one", "enabled": true, "answeredBy": engine, "modelId": "model-d", "residency": "resident"},
        {"slot": "retrieval", "enabled": true, "answeredBy": engine, "modelId": "model-e", "residency": "resident"},
        {"slot": "fast_worker", "enabled": true, "answeredBy": engine, "modelId": "model-a", "residency": "resident"},
        {"slot": "code_rag", "enabled": true, "answeredBy": engine, "modelId": "model-c", "residency": "resident"},
        {"slot": "creative", "enabled": true, "answeredBy": null, "modelId": null, "residency": "on_demand"},
        {"slot": "sota_local", "enabled": true, "answeredBy": engine, "modelId": "model-b", "residency": "on_demand"},
        {"slot": "image_gen", "enabled": false, "answeredBy": null, "modelId": null, "residency": "job_only"},
        {"slot": "design_3d", "enabled": false, "answeredBy": null, "modelId": null, "residency": "job_only"},
        {"slot": "cloud_frontier", "enabled": true, "answeredBy": {"kind": "cloud", "label": "openai label"}, "modelId": null, "residency": "on_demand"},
    ]});
    assert_eq!(got, want);
    // Nothing about configuration leaks.
    let text = got.to_string();
    for hidden in [
        "providerId",
        "driver",
        "policy",
        "problems",
        "generation",
        "updatedBy",
        "devicePin",
        "prov-",
        "openai-compatible",
        ADMIN_A,
    ] {
        assert!(!text.contains(hidden), "member view leaks {hidden}");
    }
    // The owner sees who answers it (the model stays hidden: a private row is not member-visible).
    let own = member_view(&rows, &facts());
    assert_eq!(
        own["slots"][4]["answeredBy"],
        json!({"kind": "local", "label": "openai-compatible label"})
    );
}

#[test]
fn admin_view_lists_nine_rows_in_order_with_problems_and_model_known() {
    let rows = rows(&Stored::default().slots, &seeds());
    let v = admin_view(0, false, &rows, &facts());
    assert_eq!(v["generation"], 0);
    assert_eq!(v["routingActive"], false);
    let slots = v["slots"].as_array().unwrap();
    let names: Vec<&str> = slots.iter().map(|s| s["slot"].as_str().unwrap()).collect();
    assert_eq!(names, SLOTS.map(Slot::as_str));
    let fw = &slots[2];
    assert_eq!(fw["driver"], "noevia-engine");
    assert_eq!(fw["modelKnown"], true);
    assert_eq!(fw["policy"]["devicePin"], "gpu1");
    assert_eq!(fw["problems"], json!([]));
    // system_one's seed pin is npu, which the engine does not advertise yet.
    assert_eq!(slots[0]["problems"], json!(["device_unavailable"]));
    let unset = &slots[6];
    assert_eq!(unset["source"], "unset");
    assert_eq!(unset["providerId"], Value::Null);
    assert_eq!(unset["modelKnown"], Value::Null);
    assert_eq!(unset["enabled"], false);
}

#[test]
fn status_view_reads_engine_facts_and_redacts_for_members() {
    let rows = rows(&Stored::default().slots, &seeds());
    let admin = status_view(&rows, &facts(), 1_796_217_600_000, true);
    assert_eq!(admin["checkedAt"], 1_796_217_600_000_u64);
    let states: Vec<(&str, &str)> = admin["slots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["slot"].as_str().unwrap(), s["state"].as_str().unwrap()))
        .collect();
    assert_eq!(
        states,
        vec![
            ("system_one", "unavailable"),
            ("retrieval", "resident"),
            ("fast_worker", "resident"),
            ("code_rag", "resident"),
            ("creative", "unset"),
            ("sota_local", "idle_unloaded"),
            ("image_gen", "unset"),
            ("design_3d", "unset"),
            ("cloud_frontier", "unset"),
        ]
    );
    let devices = admin["devices"].as_array().unwrap();
    let lanes: Vec<(&str, &Value)> = devices
        .iter()
        .map(|d| (d["lane"].as_str().unwrap(), &d["loadedSlot"]))
        .collect();
    assert_eq!(
        lanes,
        vec![
            ("gpu0", &json!("code_rag")),
            ("gpu1", &json!("fast_worker")),
            ("both", &Value::Null),
            ("cpu", &json!("retrieval")),
        ]
    );
    assert_eq!(devices[0]["label"], "GPU0 · card0");
    assert_eq!(devices[2]["vramCapMiB"], 32_000);
    let member = status_view(&rows, &facts(), 1, false);
    assert_eq!(member.as_object().unwrap().len(), 1);
    for s in member["slots"].as_array().unwrap() {
        let keys: Vec<&String> = s.as_object().unwrap().keys().collect();
        assert_eq!(keys, vec!["slot", "state"]);
    }
    // Unknown engine facts: no devices, no device problems, nothing refused for a pin.
    let mut unknown = facts();
    unknown.devices = None;
    let v = status_view(&rows, &unknown, 1, true);
    assert_eq!(v["devices"], json!([]));
    assert_eq!(v["slots"][0]["state"], "resident");
    assert_eq!(devices_from_engine(None), None);
}

#[test]
fn every_seed_policy_is_itself_valid() {
    // The defaults must pass the same rules a write does (forced: the npu lane is not up yet).
    let s = seeds();
    let all = effective(&Stored::default().slots, &s);
    validate(&all, &SLOTS, &facts(), true).unwrap();
}

#[test]
fn the_contract_fixture_matches_the_crate() {
    let path = format!(
        "{}/../../contracts/http/provider-slots.v1.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(doc["file"], FILE);
    let slots = doc["slots"].as_array().unwrap();
    assert_eq!(slots.len(), SLOTS.len());
    for (entry, slot) in slots.iter().zip(SLOTS) {
        assert_eq!(entry["slot"], slot.as_str());
        let residency: Vec<&str> = slot.residencies().iter().map(|r| r.as_str()).collect();
        assert_eq!(entry["residency"], json!(residency), "{}", slot.as_str());
        let pins: Vec<&str> = slot.pins().iter().map(|l| l.as_str()).collect();
        assert_eq!(entry["devicePin"], json!(pins), "{}", slot.as_str());
        assert_eq!(
            entry["defaultPolicy"],
            slot.default_policy().to_json(),
            "{}",
            slot.as_str()
        );
    }
    // Every problem code a read can report is listed (R1 added device_conflict; R4 adds none).
    let listed: Vec<&str> = doc["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    for code in [
        "provider_missing",
        "provider_disabled",
        "model_missing",
        "device_unavailable",
        "device_conflict",
    ] {
        assert!(listed.contains(&code), "{code}");
    }
    let stale = SlotError::stale(8).to_json();
    assert_eq!(doc["examples"]["stale"], stale);
    for (code, status) in [
        ("stale_generation", 409),
        ("body_too_large", 413),
        ("generation_required", 400),
        ("generation_exhausted", 500),
    ] {
        assert_eq!(doc["errors"][code], status);
    }
}

// ---------------------------------------------------------------------------------------------
// noevia-rs#884 follow-ups.

fn record(slot: Slot, pin: Lane, overflow: &[&str]) -> Record {
    let mut r = Record::unset(slot);
    r.provider_id = Some("default".into());
    r.model_id = Some("model-a".into());
    r.enabled = true;
    r.policy.device_pin = pin;
    r.policy.overflow_order = overflow.iter().map(|s| (*s).to_owned()).collect();
    r
}

/// R1: resetting one slot can bring back a seed that clashes with a stored slot or closes an
/// overflow loop. The whole-table rules catch both, naming the first slot in listing order.
#[test]
fn r1_the_table_rules_catch_a_reset_that_clashes_or_loops() {
    let s = seeds();
    // fast_worker moved to gpu0 and code_rag to gpu1 (valid together).
    let mut stored = Stored::default();
    stored
        .slots
        .insert(Slot::FastWorker, record(Slot::FastWorker, Lane::Gpu0, &[]));
    stored
        .slots
        .insert(Slot::CodeRag, record(Slot::CodeRag, Lane::Gpu1, &[]));
    validate_table(&effective(&stored.slots, &s)).unwrap();
    // Resetting fast_worker puts it back on gpu1 beside code_rag.
    let mut next = stored.slots.clone();
    next.remove(&Slot::FastWorker);
    let e = validate_table(&effective(&next, &s)).unwrap_err();
    assert_eq!(
        (e.code, e.slot.as_deref(), e.field.as_deref(), e.status),
        (
            "device_conflict",
            Some("fast_worker"),
            Some("policy.devicePin"),
            400
        )
    );
    // fast_worker overflows to code_rag and code_rag to nothing; resetting code_rag brings back
    // its seed overflow to fast_worker: a 2-cycle.
    let mut stored = Stored::default();
    stored.slots.insert(
        Slot::FastWorker,
        record(Slot::FastWorker, Lane::Gpu1, &["code_rag"]),
    );
    stored
        .slots
        .insert(Slot::CodeRag, record(Slot::CodeRag, Lane::Gpu0, &[]));
    validate_table(&effective(&stored.slots, &s)).unwrap();
    let mut next = stored.slots.clone();
    next.remove(&Slot::CodeRag);
    let e = validate_table(&effective(&next, &s)).unwrap_err();
    assert_eq!(
        (e.code, e.slot.as_deref(), e.field.as_deref()),
        (
            "overflow_invalid",
            Some("fast_worker"),
            Some("policy.overflowOrder")
        )
    );
    // Every write runs the same rules over the whole set: a clash between two untouched slots
    // refuses an unrelated edit until it is fixed.
    let mut clash = Stored::default();
    clash
        .slots
        .insert(Slot::CodeRag, record(Slot::CodeRag, Lane::Gpu1, &[]));
    let e = write_over(
        &clash,
        one(
            "creative",
            json!({"policy": {"minComplexityThreshold": 10}}),
        ),
        false,
    )
    .unwrap_err();
    assert_eq!(
        (e.code, e.slot.as_deref()),
        ("device_conflict", Some("fast_worker"))
    );
}

/// R1: a clash that comes from the defaults (a role appears, so a seeded slot takes its lane) is
/// reported in `problems[]` on read, with no write.
#[test]
fn r1_a_clash_from_the_defaults_is_a_problem_on_read() {
    // code_rag was moved to gpu1 while no fast role existed (fast_worker unset).
    let mut stored = Stored::default();
    stored
        .slots
        .insert(Slot::CodeRag, record(Slot::CodeRag, Lane::Gpu1, &[]));
    let no_fast = Seeds {
        fast: None,
        ..seeds()
    };
    let before = rows(&stored.slots, &no_fast);
    for row in &before {
        assert!(
            !problems(row, &before, &facts()).contains(&"device_conflict"),
            "{:?}",
            row.slot
        );
    }
    // The fast role appears in the defaults: fast_worker is seeded onto gpu1 too.
    let after = rows(&stored.slots, &seeds());
    let with_problem: Vec<&str> = after
        .iter()
        .filter(|row| problems(row, &after, &facts()).contains(&"device_conflict"))
        .map(|row| row.slot.as_str())
        .collect();
    assert_eq!(with_problem, ["fast_worker", "code_rag"]);
    let v = admin_view(0, false, &after, &facts());
    assert_eq!(v["slots"][2]["problems"], json!(["device_conflict"]));
    // A slot with a problem is not resident: routing skips it.
    let st = status_view(&after, &facts(), 1, true);
    assert_eq!(st["slots"][2]["state"], "unavailable");
    assert_eq!(st["slots"][3]["state"], "unavailable");
}

/// R4: a slot bound to a row private to one account serves only that account.
#[test]
fn r4_a_private_provider_serves_only_its_owner() {
    let s = seeds();
    // admin-a binds creative to their private row: the record names them.
    let w = parse_collection(&one(
        "creative",
        json!({"providerId": "prov-1764720000000-pr1v8t", "modelId": "model-p"}),
    ))
    .unwrap();
    let next = apply(&Stored::default(), &s, &w.patches, &facts());
    let creative = &next[&Slot::Creative];
    assert_eq!(creative.provider_owner.as_deref(), Some(ADMIN_A));
    // The default row binds nobody.
    let w = parse_collection(&one(
        "creative",
        json!({"providerId": "default", "modelId": "model-a"}),
    ))
    .unwrap();
    assert_eq!(
        apply(&Stored::default(), &s, &w.patches, &facts())[&Slot::Creative].provider_owner,
        None
    );
    // The owner: served by the row.
    assert!(matches!(
        effective_slot_for(creative, &facts()),
        SlotView::Serves(p) if p.id == "prov-1764720000000-pr1v8t"
    ));
    // Anyone else: unavailable, whatever their own rows are called.
    for viewer in ["member-b", "admin-c"] {
        assert_eq!(
            effective_slot_for(creative, &facts_of(viewer)),
            SlotView::Unavailable
        );
        let mut colliding = facts_of(viewer);
        let mut theirs = colliding.providers[0].clone();
        theirs.id = "prov-1764720000000-pr1v8t".into();
        theirs.private = true;
        colliding.providers.push(theirs);
        assert_eq!(
            effective_slot_for(creative, &colliding),
            SlotView::Unavailable,
            "{viewer}: a row of their own with the same id is never borrowed"
        );
    }
    // Unset and shared/default rows.
    assert_eq!(
        effective_slot_for(&Record::unset(Slot::Creative), &facts()),
        SlotView::Unset
    );
    let seeded = rows(&Stored::default().slots, &s);
    let fw = &seeded[2].record;
    assert!(matches!(
        effective_slot_for(fw, &facts_of("member-b")),
        SlotView::Serves(p) if p.id == "default"
    ));
}

/// R4: another account's private row reads, and is refused, exactly like a missing id.
#[test]
fn r4_another_accounts_private_row_looks_missing() {
    let mut stored = Stored::default();
    let mut creative = record(Slot::Creative, Lane::Gpu1, &["fast_worker"]);
    creative.provider_id = Some("prov-1764720000000-pr1v8t".into());
    creative.model_id = Some("model-p".into());
    creative.provider_owner = Some(ADMIN_A.into());
    creative.policy.residency = Residency::OnDemand;
    creative.policy.idle_ttl_seconds = Some(600);
    stored.slots.insert(Slot::Creative, creative);
    let all = rows(&stored.slots, &seeds());
    let other = facts_of("admin-c");
    let row = &all[4];
    assert_eq!(problems(row, &all, &facts()), Vec::<&str>::new());
    assert_eq!(problems(row, &all, &other), vec!["provider_missing"]);
    assert_eq!(model_known(row, &other), None);
    let v = admin_view(0, false, &all, &other);
    assert_eq!(v["slots"][4]["driver"], Value::Null);
    assert_eq!(v["slots"][4]["modelKnown"], Value::Null);
    // admin-c's edit of that slot is refused like an id that does not exist.
    let w = parse_collection(&one(
        "creative",
        json!({"policy": {"minComplexityThreshold": 5}}),
    ))
    .unwrap();
    let next = apply(&stored, &seeds(), &w.patches, &other);
    let e = validate(
        &effective(&next, &seeds()),
        &[Slot::Creative],
        &other,
        false,
    )
    .unwrap_err();
    let w2 = parse_collection(&one(
        "creative",
        json!({"providerId": "prov-nope", "modelId": "model-p"}),
    ))
    .unwrap();
    let next2 = apply(&Stored::default(), &seeds(), &w2.patches, &other);
    let missing = validate(
        &effective(&next2, &seeds()),
        &[Slot::Creative],
        &other,
        false,
    )
    .unwrap_err();
    assert_eq!(e, missing);
    assert_eq!(e.code, "unknown_provider");
    // The owner's own edit is accepted and keeps the binding.
    let mine = apply(&stored, &seeds(), &w.patches, &facts());
    validate(
        &effective(&mine, &seeds()),
        &[Slot::Creative],
        &facts(),
        false,
    )
    .unwrap();
    assert_eq!(
        mine[&Slot::Creative].provider_owner.as_deref(),
        Some(ADMIN_A)
    );
}

/// R4: the binding is stored in the file, never taken from a request body, and clearing the
/// provider drops it.
#[test]
fn r4_the_owner_round_trips_and_is_never_a_body_field() {
    let mut stored = Stored::default();
    let mut creative = Record::unset(Slot::Creative);
    creative.provider_id = Some("prov-1764720000000-pr1v8t".into());
    creative.model_id = Some("model-p".into());
    creative.enabled = true;
    creative.provider_owner = Some(ADMIN_A.into());
    stored.slots.insert(Slot::Creative, creative);
    let text = serde_json::to_string(&stored.to_json()).unwrap();
    assert_eq!(Stored::parse(&text).unwrap(), stored);
    assert!(Stored::parse(
        r#"{"version":1,"generation":1,"slots":{"creative":{"providerId":"p","modelId":"m","providerOwner":7}}}"#
    )
    .is_err());
    let e = parse_collection(&one("creative", json!({"providerOwner": "admin-c"}))).unwrap_err();
    assert_eq!(e.code, "invalid_body");
    let w = parse_collection(&one("creative", json!({"providerId": null}))).unwrap();
    let cleared = apply(&stored, &seeds(), &w.patches, &facts());
    assert_eq!(cleared[&Slot::Creative].provider_owner, None);
    assert!(cleared[&Slot::Creative].is_unset());
}

/// R8: `slots` is a reserved provider id: no slot binds to it and no overflow names it, even when
/// a hand-edited registry row carries it.
#[test]
fn r8_slots_is_a_reserved_provider_id() {
    assert!(reserved_provider("slots"));
    assert_eq!(RESERVED_PROVIDER_IDS, ["slots"]);
    let mut f = facts();
    let mut local = fact("slots", "openai-compatible", false);
    local.catalogue = models(&[("model-a", "chat")]);
    let mut cloud = local.clone();
    cloud.cloud = true;
    cloud.driver = "openai".into();
    f.providers.insert(0, local);
    let check = |body: Value, f: &Facts| {
        let w = parse_collection(&body).unwrap();
        let next = apply(&Stored::default(), &seeds(), &w.patches, f);
        let changed: Vec<Slot> = w.patches.iter().map(|(s, _)| *s).collect();
        validate(&effective(&next, &seeds()), &changed, f, false)
    };
    let e = check(
        one(
            "fast_worker",
            json!({"providerId": "slots", "modelId": "model-a"}),
        ),
        &f,
    )
    .unwrap_err();
    assert_eq!(
        (e.code, e.field.as_deref()),
        ("unknown_provider", Some("providerId"))
    );
    let mut fc = facts();
    fc.providers.insert(0, cloud);
    let e = check(
        one(
            "creative",
            json!({"policy": {"overflowOrder": ["cloud:slots"]}}),
        ),
        &fc,
    )
    .unwrap_err();
    assert_eq!(e.code, "overflow_invalid");
}

/// The image and 3D slots each take only their own kind (noevia-web#294 `SLOT_MODEL_KINDS`).
#[test]
fn the_image_and_3d_slots_take_only_their_own_kind() {
    let mut f = facts();
    f.providers[0].catalogue = models(&[("model-i", "image"), ("model-3", "3d")]);
    let check = |slot: &str, model: &str| {
        let w = parse_collection(&one(
            slot,
            json!({"providerId": "default", "modelId": model}),
        ))
        .unwrap();
        let next = apply(&Stored::default(), &seeds(), &w.patches, &f);
        let changed: Vec<Slot> = w.patches.iter().map(|(s, _)| *s).collect();
        validate(&effective(&next, &seeds()), &changed, &f, true).map_err(|e| e.code)
    };
    assert_eq!(check("image_gen", "model-i"), Ok(()));
    assert_eq!(check("image_gen", "model-3"), Err("kind_mismatch"));
    assert_eq!(check("design_3d", "model-3"), Ok(()));
    assert_eq!(check("design_3d", "model-i"), Err("kind_mismatch"));
}

// ---------------------------------------------------------------------------------------------
// noevia-rs#892.

/// A slot bound to the private row before the owner was recorded (#890).
fn legacy_private() -> Stored {
    let mut stored = Stored::default();
    let mut creative = record(Slot::Creative, Lane::Gpu1, &["fast_worker"]);
    creative.provider_id = Some("prov-1764720000000-pr1v8t".into());
    creative.model_id = Some("model-p".into());
    creative.provider_owner = None;
    creative.policy.residency = Residency::OnDemand;
    creative.policy.idle_ttl_seconds = Some(600);
    stored.slots.insert(Slot::Creative, creative);
    stored
}

/// R2: a binding with no recorded owner on a row that is the viewer's own private row is theirs
/// (only the row's owner can see it); everyone else still reads it as missing.
#[test]
fn r2_a_legacy_private_binding_belongs_to_the_rows_owner() {
    let stored = legacy_private();
    let all = rows(&stored.slots, &seeds());
    let row = &all[4];
    assert!(matches!(
        effective_slot_for(&row.record, &facts()),
        SlotView::Serves(p) if p.id == "prov-1764720000000-pr1v8t"
    ));
    assert_eq!(problems(row, &all, &facts()), Vec::<&str>::new());
    assert_eq!(model_known(row, &facts()), Some(true));
    let mine = admin_view(0, false, &all, &facts());
    assert_eq!(mine["slots"][4]["providerId"], "prov-1764720000000-pr1v8t");
    assert_eq!(mine["slots"][4]["driver"], "openai-compatible");
    for viewer in ["admin-c", "member-b"] {
        let other = facts_of(viewer);
        assert_eq!(
            effective_slot_for(&row.record, &other),
            SlotView::Unavailable
        );
        assert_eq!(problems(row, &all, &other), vec!["provider_missing"]);
        assert_eq!(
            member_view(&all, &other)["slots"][4]["answeredBy"],
            Value::Null
        );
    }
    // The owner's next write, to any slot, records them as the owner.
    let w = parse_collection(&one(
        "sota_local",
        json!({"policy": {"minComplexityThreshold": 5}}),
    ))
    .unwrap();
    let next = apply(&stored, &seeds(), &w.patches, &facts());
    assert_eq!(
        next[&Slot::Creative].provider_owner.as_deref(),
        Some(ADMIN_A)
    );
    // Another account's write leaves it unowned (they cannot see the row).
    let next = apply(&stored, &seeds(), &w.patches, &facts_of("admin-c"));
    assert_eq!(next[&Slot::Creative].provider_owner, None);
    // A binding recorded for someone else is never adopted, even by a row of the same id.
    let mut theirs = stored.clone();
    theirs
        .slots
        .get_mut(&Slot::Creative)
        .unwrap()
        .provider_owner = Some("admin-c".into());
    let next = apply(&theirs, &seeds(), &w.patches, &facts());
    assert_eq!(
        next[&Slot::Creative].provider_owner.as_deref(),
        Some("admin-c")
    );
    assert_eq!(
        effective_slot_for(&next[&Slot::Creative], &facts()),
        SlotView::Unavailable
    );
}

/// R3: another account's private binding shows neither its provider nor its model, and its row
/// is identical to one whose provider is gone.
#[test]
fn r3_a_private_binding_is_redacted_for_everyone_else() {
    let mut owned = legacy_private();
    owned.slots.get_mut(&Slot::Creative).unwrap().provider_owner = Some(ADMIN_A.into());
    let mut gone = owned.clone();
    {
        let r = gone.slots.get_mut(&Slot::Creative).unwrap();
        r.provider_id = Some("prov-gone".into());
        r.model_id = Some("model-gone".into());
        r.provider_owner = None;
    }
    for stored in [&owned, &legacy_private()] {
        let all = rows(&stored.slots, &seeds());
        let mine = admin_view(0, false, &all, &facts());
        assert_eq!(mine["slots"][4]["providerId"], "prov-1764720000000-pr1v8t");
        assert_eq!(mine["slots"][4]["modelId"], "model-p");
        for viewer in ["admin-c", "member-b"] {
            let other = facts_of(viewer);
            let v = admin_view(0, false, &all, &other);
            assert_eq!(v["slots"][4]["providerId"], Value::Null, "{viewer}");
            assert_eq!(v["slots"][4]["modelId"], Value::Null, "{viewer}");
            let g = admin_view(0, false, &rows(&gone.slots, &seeds()), &other);
            assert_eq!(v["slots"][4], g["slots"][4], "{viewer}");
            assert!(!v.to_string().contains("prov-1764720000000-pr1v8t"));
            assert!(!v.to_string().contains("model-p"));
            let m = member_view(&all, &other);
            assert_eq!(m["slots"][4]["modelId"], Value::Null);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// noevia-rs#903.

/// The #892 R2 claim rests on private ids being generated per row (`prov-<ms>-<rand6>`): a legacy
/// binding to a fixed or foreign-format private id is never claimed, by the account whose view
/// holds such a row or by anyone else; it stays the missing view and no write backfills an owner.
#[test]
fn r2_never_claims_a_legacy_binding_to_a_fixed_private_id() {
    for fixed in [
        "prov-private",
        "prov-s",
        "prov-1",
        "private",
        "prov-12-ABCDEF",
        "prov-12-abcdef-x",
    ] {
        let mut stored = legacy_private();
        stored.slots.get_mut(&Slot::Creative).unwrap().provider_id = Some(fixed.into());
        // Two accounts whose private lists both hold a row of that id.
        let holder = |viewer: &str| {
            let mut f = facts();
            f.viewer = viewer.into();
            for p in &mut f.providers {
                if p.private {
                    p.id = fixed.into();
                }
            }
            f
        };
        let all = rows(&stored.slots, &seeds());
        let row = &all[4];
        for viewer in [ADMIN_A, "admin-c", "member-b"] {
            for f in [holder(viewer), facts_of(viewer)] {
                assert_eq!(
                    effective_slot_for(&row.record, &f),
                    SlotView::Unavailable,
                    "{fixed} for {viewer}"
                );
                assert_eq!(problems(row, &all, &f), vec!["provider_missing"], "{fixed}");
            }
        }
        let w = parse_collection(&one(
            "sota_local",
            json!({"policy": {"minComplexityThreshold": 5}}),
        ))
        .unwrap();
        for viewer in [ADMIN_A, "admin-c"] {
            let next = apply(&stored, &seeds(), &w.patches, &holder(viewer));
            assert_eq!(
                next[&Slot::Creative].provider_owner,
                None,
                "{fixed}: {viewer} claimed it"
            );
        }
    }
    // The generated-id row is still claimed by its owner (R2 unchanged).
    let stored = legacy_private();
    let w = parse_collection(&one(
        "sota_local",
        json!({"policy": {"minComplexityThreshold": 5}}),
    ))
    .unwrap();
    let next = apply(&stored, &seeds(), &w.patches, &facts());
    assert_eq!(
        next[&Slot::Creative].provider_owner.as_deref(),
        Some(ADMIN_A)
    );
}
