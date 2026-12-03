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
    let mut private = fact("prov-private", "openai-compatible", false);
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
        providers: vec![default, off, cloud, gpt, private],
        devices: devices_from_engine(Some(gpus.as_slice())),
    }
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
    let next = apply(stored, &s, &w.patches);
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
    assert_eq!(problems(retrieval, &facts()), vec!["device_unavailable"]);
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
    assert_eq!(problems(code_rag, &facts()), vec!["provider_missing"]);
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
    let next = apply(&Stored::default(), &s, &w.patches);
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
        slots: apply(&Stored::default(), &s, &w.patches),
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
    private.provider_id = Some("prov-private".into());
    private.model_id = Some("model-p".into());
    private.enabled = true;
    stored.slots.insert(Slot::Creative, private);
    let mut cloud = Record::unset(Slot::CloudFrontier);
    cloud.provider_id = Some("prov-cloud".into());
    cloud.model_id = Some("model-x".into());
    cloud.enabled = true;
    stored.slots.insert(Slot::CloudFrontier, cloud);
    let rows = rows(&stored.slots, &seeds());
    let got = member_view(&rows, &facts());
    let engine = json!({"kind": "local", "label": "noevia-engine label"});
    let want = json!({"slots": [
        {"slot": "system_one", "enabled": true, "answeredBy": engine, "modelId": "model-d", "residency": "resident"},
        {"slot": "retrieval", "enabled": true, "answeredBy": engine, "modelId": "model-e", "residency": "resident"},
        {"slot": "fast_worker", "enabled": true, "answeredBy": engine, "modelId": "model-a", "residency": "resident"},
        {"slot": "code_rag", "enabled": true, "answeredBy": engine, "modelId": "model-c", "residency": "resident"},
        {"slot": "creative", "enabled": true, "answeredBy": {"kind": "local", "label": "openai-compatible label"}, "modelId": null, "residency": "on_demand"},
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
    ] {
        assert!(!text.contains(hidden), "member view leaks {hidden}");
    }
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
    let stale = SlotError::stale(8).to_json();
    assert_eq!(doc["examples"]["stale"], stale);
    for (code, status) in [
        ("stale_generation", 409),
        ("body_too_large", 413),
        ("generation_required", 400),
    ] {
        assert_eq!(doc["errors"][code], status);
    }
}
