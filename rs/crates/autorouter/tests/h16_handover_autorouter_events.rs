//! Comprehensive H16 integration tests:
//! - `rs/contracts/harness/v1/handover.schema.json` Draft 2020-12 structural & cross-type validation
//! - Task Handover (`autorouter::handover`, strictly OFF by default via `NOEVIA_HANDOVER_ENABLED`)
//! - Two-Stage Autorouter Hook (`autorouter::two_stage`, delegating to `L15` `agent_picker`,
//!   with `split_moe` OFF & Novie's binding context border)
//! - Canonical `ACTION-MOVEMENT.md` §5 Event Emitter (`autorouter::action_events`, 14 `ActionKind`,
//!   8 `LightState`, public `who` only, unknown -> quiet, Diary + Novie private time + Novie sleep
//!   hour hard silence gate per Novie 7:58 AM `PIC-2` YES).

use autorouter::action_events::{
    apply_heartbeat_freshness, map_t3_activity_to_action_kind, sanitize_public_who,
    validate_public_who, ActionEmitInput, ActionEvent, ActionEventEmitter, ActionEventError,
    ActionKind, ActionSilenceContext, LightColor, LightState, HEARTBEAT_STALE_MS,
};
use autorouter::agent_picker::{
    AgentPerfStats, AgentPickRequest, AgentPickerPolicy, LedgerInput, LedgerStats, QuotaInput,
    QuotaReadingRecord,
};
use autorouter::handover::{
    parse_helper_submission_json, HandoverNotesRecord, HandoverSubmission, HandoverWriteUp,
    HostPreserveVerdict, PreserveGrader, PreserveVerdict, TaskHandoverConfig,
    TaskHandoverDispatchOutcome, TaskHandoverEngine, TaskHandoverError, TaskHandoverRequest,
    TaskHandoverReviewOutcome, VerdictActor, TASK_HANDOVER_CONTRACT_VERSION,
    TASK_HANDOVER_ENV_VAR,
};
use autorouter::two_stage::{
    validate_split_moe_border, IntakeTarget, SplitMoeBorderError, SplitMoeContextBorder,
    Stage1Decision, Stage1Input, Stage1ReasonCode, Stage2Error, Stage2Input, Stage2ReasonCode,
    TargetProviderKind, TwoStageAutorouter, TwoStageConfig, TWO_STAGE_CONTRACT_VERSION,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const HANDOVER_SCHEMA_JSON: &str = include_str!("../../../contracts/harness/v1/handover.schema.json");
const HANDOVER_RS_SOURCE: &str = include_str!("../src/handover.rs");
const TWO_STAGE_RS_SOURCE: &str = include_str!("../src/two_stage.rs");
const ACTION_EVENTS_RS_SOURCE: &str = include_str!("../src/action_events.rs");

fn sample_write_up() -> HandoverWriteUp {
    HandoverWriteUp {
        changed: "Tightened boundary checks on task version comparison".to_owned(),
        why: "Preserved Novie's existing layout while preventing empty diff acceptance".to_owned(),
        how_checked: "Ran unit and schema checks across 12 handover fixtures".to_owned(),
        next_step: "Novie reviews the refined version and records what is useful in her notes"
            .to_owned(),
    }
}

fn sample_request(all_at_home: bool, diary_tainted: bool, kind: TargetProviderKind) -> TaskHandoverRequest {
    TaskHandoverRequest {
        v: TASK_HANDOVER_CONTRACT_VERSION,
        job_id: "job-h16-001".to_owned(),
        plan: "Refine draft v1 without discarding existing structure".to_owned(),
        base_version_ref: "ver:job-h16-001:v1".to_owned(),
        preserve_invariants: vec![
            "keep existing section ordering".to_owned(),
            "preserve user-facing wording tone".to_owned(),
        ],
        all_at_home,
        target_model: "helper-model-profile".to_owned(),
        target_provider_kind: kind,
        diary_tainted,
    }
}

fn sample_submission(job_id: Option<&str>) -> HandoverSubmission {
    HandoverSubmission {
        v: Some(TASK_HANDOVER_CONTRACT_VERSION),
        job_id: job_id.map(str::to_owned),
        improved_version_ref: "ver:job-h16-001:v2".to_owned(),
        write_up: sample_write_up(),
        submitted_by: Some("helper".to_owned()),
        training_eligible: false,
    }
}

fn parse_schema() -> Result<Value, String> {
    serde_json::from_str(HANDOVER_SCHEMA_JSON).map_err(|e| e.to_string())
}

fn sample_fresh_quota_readings(now_s: i64) -> Vec<QuotaReadingRecord> {
    let observed = "2026-12-31T13:30:00Z".to_owned();
    let resets = "2026-12-31T18:30:00Z".to_owned();
    let _ = now_s;
    vec![
        QuotaReadingRecord {
            kind: Some("quota".to_owned()),
            provider: Some("antigravity".to_owned()),
            window: Some("5h".to_owned()),
            window_minutes: Some(300),
            scope: None,
            used_pct: Some(20.0),
            resets_at: Some(resets.clone()),
            observed_at: Some(observed.clone()),
            status: Some("ok".to_owned()),
            reason: None,
        },
        QuotaReadingRecord {
            kind: Some("quota".to_owned()),
            provider: Some("antigravity".to_owned()),
            window: Some("7d".to_owned()),
            window_minutes: Some(10080),
            scope: None,
            used_pct: Some(25.0),
            resets_at: Some("2027-01-05T18:30:00Z".to_owned()),
            observed_at: Some(observed.clone()),
            status: Some("ok".to_owned()),
            reason: None,
        },
        QuotaReadingRecord {
            kind: Some("quota".to_owned()),
            provider: Some("openai".to_owned()),
            window: Some("5h".to_owned()),
            window_minutes: Some(300),
            scope: None,
            used_pct: Some(15.0),
            resets_at: Some(resets),
            observed_at: Some(observed),
            status: Some("ok".to_owned()),
            reason: None,
        },
    ]
}

// ============================================================================
// 1. Handover JSON Schema (`rs/contracts/harness/v1/handover.schema.json`)
// ============================================================================

#[test]
fn handover_schema_is_valid_draft_2020_12_and_matches_rust_wire_types() -> Result<(), String> {
    let schema = parse_schema()?;
    assert_eq!(
        schema.get("$schema").and_then(Value::as_str),
        Some("https://json-schema.org/draft/2020-12/schema")
    );
    assert_eq!(
        schema.get("$id").and_then(Value::as_str),
        Some("urn:noevia:harness:handover:v1")
    );

    let defs = schema
        .get("$defs")
        .and_then(Value::as_object)
        .ok_or_else(|| "missing $defs".to_owned())?;

    for required_def in [
        "HandoverRequest",
        "HandoverWriteUp",
        "HandoverSubmission",
        "HostPreserveVerdict",
    ] {
        let def_obj = defs
            .get(required_def)
            .and_then(Value::as_object)
            .ok_or_else(|| format!("missing $defs.{required_def}"))?;
        assert_eq!(
            def_obj.get("additionalProperties").and_then(Value::as_bool),
            Some(false),
            "{required_def} must set additionalProperties: false"
        );
    }

    // Verify HandoverRequest required fields match contract v1.
    let req_required: BTreeSet<String> = defs
        .get("HandoverRequest")
        .and_then(|v| v.get("required"))
        .and_then(Value::as_array)
        .ok_or_else(|| "missing HandoverRequest.required".to_owned())?
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    for field in [
        "v",
        "jobId",
        "plan",
        "baseVersionRef",
        "preserveInvariants",
        "allAtHome",
        "targetModel",
    ] {
        assert!(
            req_required.contains(field),
            "HandoverRequest must require {field}"
        );
    }

    // Verify HandoverSubmission forbids preserveVerdict/verdict/gradedBy and locks trainingEligible=false.
    let sub_def = defs
        .get("HandoverSubmission")
        .and_then(Value::as_object)
        .ok_or_else(|| "missing HandoverSubmission".to_owned())?;
    let sub_props = sub_def
        .get("properties")
        .and_then(Value::as_object)
        .ok_or_else(|| "missing HandoverSubmission.properties".to_owned())?;
    assert!(!sub_props.contains_key("preserveVerdict"));
    assert!(!sub_props.contains_key("verdict"));
    assert!(!sub_props.contains_key("gradedBy"));
    assert_eq!(
        sub_props
            .get("trainingEligible")
            .and_then(|v| v.get("const"))
            .and_then(Value::as_bool),
        Some(false)
    );

    // Verify HostPreserveVerdict allows only host|novie and kept|gutted_rejected.
    let grader_enum: Vec<&str> = defs
        .get("PreserveGrader")
        .and_then(|v| v.get("enum"))
        .and_then(Value::as_array)
        .ok_or_else(|| "missing PreserveGrader.enum".to_owned())?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(grader_enum, vec!["host", "novie"]);

    let verdict_enum: Vec<&str> = defs
        .get("PreserveVerdict")
        .and_then(|v| v.get("enum"))
        .and_then(Value::as_array)
        .ok_or_else(|| "missing PreserveVerdict.enum".to_owned())?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(verdict_enum, vec!["kept", "gutted_rejected"]);

    // Cross-validate Rust serialized JSON keys against schema property sets.
    let req_val = serde_json::to_value(sample_request(true, false, TargetProviderKind::Home))
        .map_err(|e| e.to_string())?;
    let req_props = defs
        .get("HandoverRequest")
        .and_then(|v| v.get("properties"))
        .and_then(Value::as_object)
        .ok_or_else(|| "missing HandoverRequest.properties".to_owned())?;
    for key in req_val
        .as_object()
        .ok_or_else(|| "request must serialize as object".to_owned())?
        .keys()
    {
        assert!(
            req_props.contains_key(key),
            "serialized HandoverRequest key '{key}' missing from schema"
        );
    }

    let sub_val = serde_json::to_value(sample_submission(Some("job-h16-001")))
        .map_err(|e| e.to_string())?;
    for key in sub_val
        .as_object()
        .ok_or_else(|| "submission must serialize as object".to_owned())?
        .keys()
    {
        assert!(
            sub_props.contains_key(key),
            "serialized HandoverSubmission key '{key}' missing from schema"
        );
    }

    let verdict_val = serde_json::to_value(HostPreserveVerdict {
        v: 1,
        job_id: "job-h16-001".to_owned(),
        graded_by: PreserveGrader::Novie,
        verdict: PreserveVerdict::GuttedRejected,
        reason: Some("discarded Novie's existing section ordering".to_owned()),
    })
    .map_err(|e| e.to_string())?;
    let verdict_props = defs
        .get("HostPreserveVerdict")
        .and_then(|v| v.get("properties"))
        .and_then(Value::as_object)
        .ok_or_else(|| "missing HostPreserveVerdict.properties".to_owned())?;
    for key in verdict_val
        .as_object()
        .ok_or_else(|| "verdict must serialize as object".to_owned())?
        .keys()
    {
        assert!(
            verdict_props.contains_key(key),
            "serialized HostPreserveVerdict key '{key}' missing from schema"
        );
    }

    Ok(())
}

// ============================================================================
// 2. Task Handover (`autorouter::handover`)
// ============================================================================

#[test]
fn handover_is_strictly_off_by_default_and_gated_by_env_flag() -> Result<(), String> {
    assert_eq!(TASK_HANDOVER_ENV_VAR, "NOEVIA_HANDOVER_ENABLED");
    assert!(!TaskHandoverConfig::default().enabled);
    assert!(!TaskHandoverConfig::from_flag_value(None).enabled);
    assert!(!TaskHandoverConfig::from_flag_value(Some("")).enabled);
    assert!(!TaskHandoverConfig::from_flag_value(Some("0")).enabled);
    assert!(!TaskHandoverConfig::from_flag_value(Some("true")).enabled);
    assert!(TaskHandoverConfig::from_flag_value(Some("1")).enabled);

    let engine = TaskHandoverEngine::default();
    assert!(!engine.is_enabled());
    let req = sample_request(true, false, TargetProviderKind::Home);
    let mut emitter = ActionEventEmitter::new();

    let dispatch = engine
        .prepare_dispatch(
            req.clone(),
            &mut emitter,
            "run-1",
            "2026-12-31T13:30:00Z",
            Some("Home-Helper"),
            ActionSilenceContext::NONE,
        )
        .map_err(|e| e.to_string())?;
    assert_eq!(dispatch, TaskHandoverDispatchOutcome::Disabled);
    assert_eq!(emitter.peek_seq("run-1"), 0);

    let review = engine
        .evaluate_submission(
            &req,
            sample_submission(Some("job-h16-001")),
            VerdictActor::Host,
            PreserveVerdict::Kept,
            None,
            &mut emitter,
            "run-1",
            "2026-12-31T13:31:00Z",
            Some("Home-Helper"),
            ActionSilenceContext::NONE,
        )
        .map_err(|e| e.to_string())?;
    assert_eq!(review, TaskHandoverReviewOutcome::Disabled);
    assert_eq!(emitter.peek_seq("run-1"), 0);

    Ok(())
}

#[test]
fn handover_rejects_helper_self_grading_kept() {
    // 1. Raw JSON helper submission attempting to assert preserveVerdict: "kept" -> rejected.
    let self_graded_json = json!({
        "v": 1,
        "jobId": "job-h16-001",
        "improvedVersionRef": "ver:job-h16-001:v2",
        "writeUp": {
            "changed": "rewrote module",
            "why": "cleaner",
            "howChecked": "tests",
            "nextStep": "merge"
        },
        "preserveVerdict": "kept"
    })
    .to_string();
    assert_eq!(
        parse_helper_submission_json(&self_graded_json),
        Err(TaskHandoverError::HelperSelfGradingForbidden)
    );

    // Also reject verdict / gradedBy variants in helper submission JSON.
    let with_verdict = json!({
        "improvedVersionRef": "ver:job-h16-001:v2",
        "writeUp": {
            "changed": "a", "why": "b", "howChecked": "c", "nextStep": "d"
        },
        "verdict": "kept"
    })
    .to_string();
    assert_eq!(
        parse_helper_submission_json(&with_verdict),
        Err(TaskHandoverError::HelperSelfGradingForbidden)
    );

    // 2. Runtime engine grading with VerdictActor::Helper MUST be hard-rejected.
    let engine = TaskHandoverEngine::new(TaskHandoverConfig { enabled: true });
    let req = sample_request(false, false, TargetProviderKind::Cloud);
    let sub = sample_submission(Some("job-h16-001"));
    let mut emitter = ActionEventEmitter::new();

    let res = engine.evaluate_submission(
        &req,
        sub,
        VerdictActor::Helper,
        PreserveVerdict::Kept,
        None,
        &mut emitter,
        "run-self-grade",
        "2026-12-31T13:32:00Z",
        Some("Helper-Alpha"),
        ActionSilenceContext::NONE,
    );
    assert_eq!(res, Err(TaskHandoverError::HelperSelfGradingForbidden));
    assert_eq!(emitter.peek_seq("run-self-grade"), 0);
}

#[test]
fn handover_host_and_novie_verdicts_emit_back_and_mark_training_false() -> Result<(), String> {
    let engine = TaskHandoverEngine::new(TaskHandoverConfig { enabled: true });
    let req = sample_request(false, false, TargetProviderKind::Cloud);
    let mut emitter = ActionEventEmitter::new();

    // Dispatch emits ActionKind::Handing.
    let dispatch = engine
        .prepare_dispatch(
            req.clone(),
            &mut emitter,
            "run-handover",
            "2026-12-31T13:30:00Z",
            Some("Helper-Alpha"),
            ActionSilenceContext::NONE,
        )
        .map_err(|e| e.to_string())?;
    match dispatch {
        TaskHandoverDispatchOutcome::ReadyForDispatch { action_event, .. } => {
            let ev = action_event.ok_or_else(|| "expected handing event".to_owned())?;
            assert_eq!(ev.kind, ActionKind::Handing);
            assert_eq!(ev.state, LightState::Working);
            assert_eq!(ev.seq, 0);
        }
        TaskHandoverDispatchOutcome::Disabled => {
            return Err("expected ReadyForDispatch".to_owned());
        }
    }

    // Host rejects gutted candidate -> requires reason & emits ActionKind::Back.
    let missing_reason = engine.evaluate_submission(
        &req,
        sample_submission(Some("job-h16-001")),
        VerdictActor::Host,
        PreserveVerdict::GuttedRejected,
        None,
        &mut emitter,
        "run-handover",
        "2026-12-31T13:31:00Z",
        Some("Helper-Alpha"),
        ActionSilenceContext::NONE,
    );
    assert_eq!(missing_reason, Err(TaskHandoverError::MissingRejectionReason));

    let rejected = engine
        .evaluate_submission(
            &req,
            sample_submission(Some("job-h16-001")),
            VerdictActor::Host,
            PreserveVerdict::GuttedRejected,
            Some("helper replaced Novie's existing layout instead of improving it".to_owned()),
            &mut emitter,
            "run-handover",
            "2026-12-31T13:32:00Z",
            Some("Helper-Alpha"),
            ActionSilenceContext::NONE,
        )
        .map_err(|e| e.to_string())?;
    match rejected {
        TaskHandoverReviewOutcome::SentBack {
            verdict,
            action_event,
        } => {
            assert_eq!(verdict.graded_by, PreserveGrader::Host);
            assert_eq!(verdict.verdict, PreserveVerdict::GuttedRejected);
            let ev = action_event.ok_or_else(|| "expected back event".to_owned())?;
            assert_eq!(ev.kind, ActionKind::Back);
            assert_eq!(ev.state, LightState::Working);
            assert_eq!(ev.seq, 1);
        }
        other => return Err(format!("expected SentBack, got {other:?}")),
    }

    // Novie accepts preserved candidate -> notes_record has trainingEligible == false.
    let accepted = engine
        .evaluate_submission(
            &req,
            sample_submission(Some("job-h16-001")),
            VerdictActor::Novie,
            PreserveVerdict::Kept,
            None,
            &mut emitter,
            "run-handover",
            "2026-12-31T13:33:00Z",
            Some("Helper-Alpha"),
            ActionSilenceContext::NONE,
        )
        .map_err(|e| e.to_string())?;
    match accepted {
        TaskHandoverReviewOutcome::Accepted {
            verdict,
            notes_record,
            action_event,
        } => {
            assert_eq!(verdict.graded_by, PreserveGrader::Novie);
            assert_eq!(verdict.verdict, PreserveVerdict::Kept);
            assert!(!notes_record.is_training_eligible());
            let record_json = serde_json::to_value(&notes_record).map_err(|e| e.to_string())?;
            assert_eq!(
                record_json.get("trainingEligible").and_then(Value::as_bool),
                Some(false)
            );
            assert!(action_event.is_some());
        }
        other => return Err(format!("expected Accepted, got {other:?}")),
    }

    // Deserializing HandoverNotesRecord with trainingEligible: true MUST fail.
    let tampered_notes = json!({
        "jobId": "job-h16-001",
        "improvedVersionRef": "ver:job-h16-001:v2",
        "writeUp": {
            "changed": "a", "why": "b", "howChecked": "c", "nextStep": "d"
        },
        "trainingEligible": true
    })
    .to_string();
    assert!(serde_json::from_str::<HandoverNotesRecord>(&tampered_notes).is_err());

    Ok(())
}

#[test]
fn handover_rejects_empty_write_up_fields_and_training_true() {
    let cases = [
        ("changed", HandoverWriteUp { changed: "   ".to_owned(), ..sample_write_up() }),
        ("why", HandoverWriteUp { why: String::new(), ..sample_write_up() }),
        ("howChecked", HandoverWriteUp { how_checked: "\t\n".to_owned(), ..sample_write_up() }),
        ("nextStep", HandoverWriteUp { next_step: String::new(), ..sample_write_up() }),
    ];
    for (label, write_up) in cases {
        let sub = HandoverSubmission {
            write_up,
            ..sample_submission(Some("job-h16-001"))
        };
        assert!(
            matches!(sub.validate(), Err(TaskHandoverError::EmptyField(_))),
            "expected empty writeUp.{label} to be rejected"
        );
    }

    let training_true_json = json!({
        "improvedVersionRef": "ver:job-h16-001:v2",
        "writeUp": {
            "changed": "a", "why": "b", "howChecked": "c", "nextStep": "d"
        },
        "trainingEligible": true
    })
    .to_string();
    assert_eq!(
        parse_helper_submission_json(&training_true_json),
        Err(TaskHandoverError::TrainingDataForbidden)
    );
}

#[test]
fn handover_refuses_cloud_when_all_at_home_or_diary_tainted() {
    let engine = TaskHandoverEngine::new(TaskHandoverConfig { enabled: true });
    let mut emitter = ActionEventEmitter::new();

    // allAtHome: true + Cloud -> refused.
    let all_home_cloud = sample_request(true, false, TargetProviderKind::Cloud);
    assert_eq!(
        engine.prepare_dispatch(
            all_home_cloud,
            &mut emitter,
            "run-wall",
            "2026-12-31T13:30:00Z",
            None,
            ActionSilenceContext::NONE,
        ),
        Err(TaskHandoverError::CloudForbiddenAllAtHome)
    );

    // diaryTainted: true + Cloud -> refused.
    let diary_cloud = sample_request(false, true, TargetProviderKind::Cloud);
    assert_eq!(
        engine.prepare_dispatch(
            diary_cloud,
            &mut emitter,
            "run-wall",
            "2026-12-31T13:30:00Z",
            None,
            ActionSilenceContext::NONE,
        ),
        Err(TaskHandoverError::CloudForbiddenDiaryTainted)
    );

    // diaryTainted: true + SplitMoe -> refused (Diary never enters split_moe).
    let diary_split = sample_request(false, true, TargetProviderKind::SplitMoe);
    assert_eq!(
        engine.prepare_dispatch(
            diary_split,
            &mut emitter,
            "run-wall",
            "2026-12-31T13:30:00Z",
            None,
            ActionSilenceContext::NONE,
        ),
        Err(TaskHandoverError::CloudForbiddenDiaryTainted)
    );

    // allAtHome: true + Home -> allowed.
    let all_home_local = sample_request(true, false, TargetProviderKind::Home);
    assert!(matches!(
        engine.prepare_dispatch(
            all_home_local,
            &mut emitter,
            "run-wall",
            "2026-12-31T13:30:00Z",
            Some("Home-Local"),
            ActionSilenceContext::NONE,
        ),
        Ok(TaskHandoverDispatchOutcome::ReadyForDispatch { .. })
    ));
}

// ============================================================================
// 3. Two-Stage Autorouter Hook + `split_moe` Border (`autorouter::two_stage`)
// ============================================================================

#[test]
fn two_stage_is_off_and_shadow_by_default_and_stage1_covers_all_5_targets() -> Result<(), String> {
    let router = TwoStageAutorouter::default_shadow().map_err(|e| e.to_string())?;
    assert!(!router.config.enabled);
    assert!(router.config.shadow_only);
    assert!(!router.config.split_moe_enabled);

    // Stage 1 covers all 5 intake targets with typed reasonCode.
    assert_eq!(IntakeTarget::ALL.len(), 5);
    let d_diary = router.route_stage1(&Stage1Input {
        diary_tainted: true,
        explicit_surface: Some(IntakeTarget::Code),
        ..Stage1Input::default()
    });
    assert_eq!(d_diary.v, TWO_STAGE_CONTRACT_VERSION);
    assert_eq!(d_diary.intake_target, IntakeTarget::Diary);
    assert_eq!(d_diary.reason_code, Stage1ReasonCode::DiaryTaintHardLock);

    let d_task = router.route_stage1(&Stage1Input {
        has_task_intent: true,
        ..Stage1Input::default()
    });
    assert_eq!(d_task.intake_target, IntakeTarget::Task);
    assert_eq!(d_task.reason_code, Stage1ReasonCode::TaskIntentDetected);

    let d_novie = router.route_stage1(&Stage1Input {
        addressed_to_novie: true,
        ..Stage1Input::default()
    });
    assert_eq!(d_novie.intake_target, IntakeTarget::Novie);
    assert_eq!(d_novie.reason_code, Stage1ReasonCode::AddressedToNovie);

    let d_code = router.route_stage1(&Stage1Input {
        has_code_intent: true,
        ..Stage1Input::default()
    });
    assert_eq!(d_code.intake_target, IntakeTarget::Code);
    assert_eq!(d_code.reason_code, Stage1ReasonCode::CodeIntentDetected);

    let d_chat = router.route_stage1(&Stage1Input::default());
    assert_eq!(d_chat.intake_target, IntakeTarget::Chat);
    assert_eq!(d_chat.reason_code, Stage1ReasonCode::DefaultChatFallback);

    // Stage 2 returns Ok(None) while disabled (default OFF).
    let s2 = router
        .route_stage2(&Stage2Input {
            stage1: d_code,
            picker_request: AgentPickRequest::default(),
            requested_tools: vec!["code".to_owned()],
            workflow: None,
            is_diary_or_tainted: false,
            request_split_moe: false,
            split_moe_border: None,
            user_override_model: None,
            user_override_provider_kind: None,
        })
        .map_err(|e| e.to_string())?;
    assert!(s2.is_none());

    Ok(())
}

#[test]
fn two_stage_delegates_4_factors_to_agent_picker_and_enforces_room_walls() -> Result<(), String> {
    let policy = AgentPickerPolicy::default_embedded().map_err(|e| e.to_string())?;
    let router = TwoStageAutorouter::new(
        TwoStageConfig {
            enabled: true,
            shadow_only: true,
            split_moe_enabled: false,
        },
        policy,
    );

    let now_s = 1_798_724_000; // 2026-12-31T13:33:20Z
    let mut per_agent = BTreeMap::new();
    per_agent.insert(
        "home".to_owned(),
        AgentPerfStats {
            total: 4,
            first_passes: 4,
            failures: 0,
            send_backs: 0,
            consecutive_failures: 0,
            consecutive_first_passes: 4,
        },
    );

    // 1. Clean code task delegates [usage, reset, strength, time] to L15 agent_picker.
    let stage1_code = Stage1Decision {
        v: 1,
        intake_target: IntakeTarget::Code,
        reason_code: Stage1ReasonCode::ExplicitCodeSurface,
    };
    let pick = router
        .route_stage2(&Stage2Input {
            stage1: stage1_code,
            picker_request: AgentPickRequest {
                area: "server".to_owned(),
                difficulty: "one_file".to_owned(),
                role: "build".to_owned(),
                quota_readings: QuotaInput::Readings(sample_fresh_quota_readings(now_s)),
                ledger_stats: LedgerInput::Stats(LedgerStats {
                    per_agent,
                    area_completed_count: 4,
                }),
                time_budget_min: Some(8.0),
                now_unix_s: now_s,
                ..AgentPickRequest::default()
            },
            requested_tools: vec!["code".to_owned(), "test".to_owned()],
            workflow: Some("loop-iteration".to_owned()),
            is_diary_or_tainted: false,
            request_split_moe: false,
            split_moe_border: None,
            user_override_model: None,
            user_override_provider_kind: None,
        })
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "expected Stage2ExecutionPick".to_owned())?;
    assert_eq!(pick.v, 1);
    assert!(pick.shadow_only);
    assert!(!pick.user_overridden);
    assert_eq!(pick.tools, vec!["code".to_owned(), "test".to_owned()]);
    assert_eq!(pick.workflow.as_deref(), Some("loop-iteration"));
    let delegated = pick
        .picker_decision
        .as_ref()
        .ok_or_else(|| "expected delegated agent_picker decision".to_owned())?;
    assert!(delegated.time_factor_applied);
    assert!(delegated.shadow_only);

    // 2. Chat stays strictly tool-free even if caller requests tools.
    let stage1_chat = Stage1Decision {
        v: 1,
        intake_target: IntakeTarget::Chat,
        reason_code: Stage1ReasonCode::ExplicitChatSurface,
    };
    let chat_pick = router
        .route_stage2(&Stage2Input {
            stage1: stage1_chat,
            picker_request: AgentPickRequest {
                all_at_home: true,
                now_unix_s: now_s,
                ..AgentPickRequest::default()
            },
            requested_tools: vec!["shell".to_owned(), "code".to_owned()],
            workflow: None,
            is_diary_or_tainted: false,
            request_split_moe: false,
            split_moe_border: None,
            user_override_model: None,
            user_override_provider_kind: None,
        })
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "expected chat pick".to_owned())?;
    assert!(chat_pick.tools.is_empty());
    assert_eq!(chat_pick.provider_kind, TargetProviderKind::Home);
    assert_eq!(chat_pick.reason_code, Stage2ReasonCode::AllAtHomeLock);

    // 3. Explicit user cloud override is refused under all_at_home / Diary walls.
    let refused_override = router.route_stage2(&Stage2Input {
        stage1: stage1_code,
        picker_request: AgentPickRequest {
            all_at_home: true,
            now_unix_s: now_s,
            ..AgentPickRequest::default()
        },
        requested_tools: Vec::new(),
        workflow: None,
        is_diary_or_tainted: false,
        request_split_moe: false,
        split_moe_border: None,
        user_override_model: Some("cloud-override-profile".to_owned()),
        user_override_provider_kind: Some(TargetProviderKind::Cloud),
    });
    assert!(matches!(refused_override, Err(Stage2Error::WallViolation(_))));

    Ok(())
}

#[test]
fn split_moe_is_strictly_off_in_wave1() -> Result<(), String> {
    let policy = AgentPickerPolicy::default_embedded().map_err(|e| e.to_string())?;
    let router = TwoStageAutorouter::new(
        TwoStageConfig {
            enabled: true,
            shadow_only: true,
            split_moe_enabled: false,
        },
        policy,
    );
    let clean_border = SplitMoeContextBorder {
        contains_diary: false,
        contains_his_private_notes: false,
        contains_her_private_notes: false,
        contains_private_paths: false,
        context_paths: vec!["rs/crates/autorouter/src/two_stage.rs".to_owned()],
        returns_via_handover_submission: true,
    };
    let res = router.route_stage2(&Stage2Input {
        stage1: Stage1Decision {
            v: 1,
            intake_target: IntakeTarget::Task,
            reason_code: Stage1ReasonCode::ExplicitTaskSurface,
        },
        picker_request: AgentPickRequest {
            all_at_home: true,
            ..AgentPickRequest::default()
        },
        requested_tools: Vec::new(),
        workflow: Some("handover".to_owned()),
        is_diary_or_tainted: false,
        request_split_moe: true,
        split_moe_border: Some(clean_border),
        user_override_model: None,
        user_override_provider_kind: None,
    });
    assert_eq!(
        res,
        Err(Stage2Error::SplitMoe(
            SplitMoeBorderError::SplitMoeDisabledWave1
        ))
    );
    Ok(())
}

#[test]
fn split_moe_border_rejects_diary_and_private_notes() -> Result<(), String> {
    let policy = AgentPickerPolicy::default_embedded().map_err(|e| e.to_string())?;
    // Even with split_moe_enabled=true in a shadow test harness, Novie's binding border
    // MUST hard-reject Diary and private notes (his or hers) BEFORE dispatch.
    let router = TwoStageAutorouter::new(
        TwoStageConfig {
            enabled: true,
            shadow_only: true,
            split_moe_enabled: true,
        },
        policy,
    );

    let clean_base = SplitMoeContextBorder {
        contains_diary: false,
        contains_his_private_notes: false,
        contains_her_private_notes: false,
        contains_private_paths: false,
        context_paths: vec!["rs/crates/autorouter/src/handover.rs".to_owned()],
        returns_via_handover_submission: true,
    };
    assert_eq!(validate_split_moe_border(&clean_base), Ok(()));

    // (a) Diary flag rejected.
    assert_eq!(
        validate_split_moe_border(&SplitMoeContextBorder {
            contains_diary: true,
            ..clean_base.clone()
        }),
        Err(SplitMoeBorderError::DiaryContextForbidden)
    );

    // (b) His private notes rejected.
    assert_eq!(
        validate_split_moe_border(&SplitMoeContextBorder {
            contains_his_private_notes: true,
            ..clean_base.clone()
        }),
        Err(SplitMoeBorderError::PrivateNotesForbidden)
    );

    // (c) Her private notes rejected (and rejected through route_stage2 before dispatch).
    let her_notes_border = SplitMoeContextBorder {
        contains_her_private_notes: true,
        ..clean_base.clone()
    };
    assert_eq!(
        validate_split_moe_border(&her_notes_border),
        Err(SplitMoeBorderError::PrivateNotesForbidden)
    );
    let stage2_her_notes = router.route_stage2(&Stage2Input {
        stage1: Stage1Decision {
            v: 1,
            intake_target: IntakeTarget::Task,
            reason_code: Stage1ReasonCode::ExplicitTaskSurface,
        },
        picker_request: AgentPickRequest {
            all_at_home: true,
            ..AgentPickRequest::default()
        },
        requested_tools: Vec::new(),
        workflow: Some("handover".to_owned()),
        is_diary_or_tainted: false,
        request_split_moe: true,
        split_moe_border: Some(her_notes_border),
        user_override_model: None,
        user_override_provider_kind: None,
    });
    assert_eq!(
        stage2_her_notes,
        Err(Stage2Error::SplitMoe(
            SplitMoeBorderError::PrivateNotesForbidden
        ))
    );

    // (d) Protected paths in context_paths rejected.
    for bad_path in [
        "/var/lib/noevia-diary/2026-12-31.md",
        "home/novie/notes/personal.md",
        "novie/dreams/2026-12-31.txt",
        "opencloud-drive/taxes.pdf",
        "Desktop/Notes to check/private.txt",
    ] {
        let res = validate_split_moe_border(&SplitMoeContextBorder {
            context_paths: vec![bad_path.to_owned()],
            ..clean_base.clone()
        });
        assert!(
            res.is_err(),
            "expected split_moe border to reject path {bad_path:?}"
        );
    }

    // (e) Write-up MUST return via canonical HandoverSubmission.
    assert_eq!(
        validate_split_moe_border(&SplitMoeContextBorder {
            returns_via_handover_submission: false,
            ..clean_base.clone()
        }),
        Err(SplitMoeBorderError::HandoverSubmissionReturnRequired)
    );

    // (f) Clean context with HandoverSubmission return succeeds in shadow test harness.
    let allowed = router
        .route_stage2(&Stage2Input {
            stage1: Stage1Decision {
                v: 1,
                intake_target: IntakeTarget::Task,
                reason_code: Stage1ReasonCode::ExplicitTaskSurface,
            },
            picker_request: AgentPickRequest {
                all_at_home: true,
                ..AgentPickRequest::default()
            },
            requested_tools: Vec::new(),
            workflow: Some("handover".to_owned()),
            is_diary_or_tainted: false,
            request_split_moe: true,
            split_moe_border: Some(clean_base),
            user_override_model: None,
            user_override_provider_kind: None,
        })
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "expected split_moe pick".to_owned())?;
    assert_eq!(allowed.provider_kind, TargetProviderKind::SplitMoe);
    assert_eq!(allowed.reason_code, Stage2ReasonCode::SplitMoeBorderVerified);
    assert!(allowed.shadow_only);

    Ok(())
}

// ============================================================================
// 4. `ACTION-MOVEMENT.md` §5 Event Emitter + `PIC-2` Hard Silence Gate
// ============================================================================

#[test]
fn action_events_cover_exact_14_kinds_8_states_and_unknown_maps_quiet() -> Result<(), String> {
    let expected_kinds = [
        "thinking",
        "ranking",
        "reading",
        "searching",
        "writing",
        "drawing",
        "code",
        "testing",
        "tool",
        "listening",
        "speaking",
        "handing",
        "back",
        "helping",
    ];
    assert_eq!(ActionKind::ALL.len(), 14);
    let actual_kinds: Vec<&str> = ActionKind::ALL.iter().map(|k| k.as_str()).collect();
    assert_eq!(actual_kinds, expected_kinds);

    let expected_states = [
        "working",
        "needs_you",
        "ready",
        "done",
        "stopping",
        "stopped",
        "failed",
        "unknown",
    ];
    assert_eq!(LightState::ALL.len(), 8);
    let actual_states: Vec<&str> = LightState::ALL.iter().map(|s| s.as_str()).collect();
    assert_eq!(actual_states, expected_states);

    // Three light colours only: white=working, yellow=needs_you, green=ready, none=others.
    assert_eq!(LightState::Working.light_color(), LightColor::White);
    assert_eq!(LightState::NeedsYou.light_color(), LightColor::Yellow);
    assert_eq!(LightState::Ready.light_color(), LightColor::Green);
    for no_color in [
        LightState::Done,
        LightState::Stopping,
        LightState::Stopped,
        LightState::Failed,
        LightState::Unknown,
    ] {
        assert_eq!(no_color.light_color(), LightColor::None);
    }

    // Staleness rule (>15_000 ms -> Unknown).
    assert_eq!(
        apply_heartbeat_freshness(LightState::Working, 1_000, 1_000 + HEARTBEAT_STALE_MS),
        LightState::Working
    );
    assert_eq!(
        apply_heartbeat_freshness(LightState::Working, 1_000, 1_000 + HEARTBEAT_STALE_MS + 1),
        LightState::Unknown
    );

    // Emit every canonical kind and verify monotonic seq + JSON shape.
    let mut emitter = ActionEventEmitter::new();
    for (idx, kind_str) in expected_kinds.iter().enumerate() {
        let ev = emitter
            .emit(&ActionEmitInput {
                run: "run-catalog",
                task: Some("task-1"),
                at: "2026-12-31T13:35:00Z",
                wire_kind: kind_str,
                state: LightState::Working,
                who: Some("Home-Helper"),
                n: if *kind_str == "helping" { Some(2) } else { None },
                silence: ActionSilenceContext::NONE,
            })
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("expected emitted event for {kind_str}"))?;
        let expected_seq = u64::try_from(idx).map_err(|e| e.to_string())?;
        assert_eq!(ev.seq, expected_seq);
        assert_eq!(ev.kind.as_str(), *kind_str);
        assert_eq!(ev.who.as_deref(), Some("Home-Helper"));

        // Wire round-trip check.
        let serialized = serde_json::to_string(&ev).map_err(|e| e.to_string())?;
        let parsed: ActionEvent = serde_json::from_str(&serialized).map_err(|e| e.to_string())?;
        assert_eq!(parsed, ev);
    }

    // Unknown incoming wire kinds MUST map cleanly to Ok(None) (quiet, never an error, never a guess).
    let seq_before = emitter.peek_seq("run-catalog");
    for unknown_kind in ["teleport", "future_v9_action", "", "   ", "DREAMING"] {
        let ev = emitter
            .emit(&ActionEmitInput {
                run: "run-catalog",
                task: None,
                at: "2026-12-31T13:36:00Z",
                wire_kind: unknown_kind,
                state: LightState::Working,
                who: Some("Home-Helper"),
                n: None,
                silence: ActionSilenceContext::NONE,
            })
            .map_err(|e| e.to_string())?;
        assert_eq!(ev, None, "unknown wire kind {unknown_kind:?} must map to quiet");
    }
    assert_eq!(emitter.peek_seq("run-catalog"), seq_before);

    // T3 activity mapping falls back to ActionKind::Tool for unknown tools.
    assert_eq!(map_t3_activity_to_action_kind("reasoning"), ActionKind::Thinking);
    assert_eq!(map_t3_activity_to_action_kind("read_file"), ActionKind::Reading);
    assert_eq!(map_t3_activity_to_action_kind("grep"), ActionKind::Searching);
    assert_eq!(map_t3_activity_to_action_kind("edit_file"), ActionKind::Writing);
    assert_eq!(map_t3_activity_to_action_kind("terminal"), ActionKind::Code);
    assert_eq!(map_t3_activity_to_action_kind("verify"), ActionKind::Testing);
    assert_eq!(map_t3_activity_to_action_kind("delegate_task"), ActionKind::Helping);
    assert_eq!(map_t3_activity_to_action_kind("custom_mcp_widget"), ActionKind::Tool);

    Ok(())
}

#[test]
fn action_events_who_enforces_public_name_only() -> Result<(), String> {
    // Allowed public model/helper names.
    for good in ["Home-Helper", "Worker_2", "Model v1.4", "Router:Local"] {
        assert_eq!(validate_public_who(good), Ok(good.to_owned()));
        assert_eq!(sanitize_public_who(Some(good)), Some(good.to_owned()));
    }

    // Forbidden hostnames, IPs, URLs, paths, emails, and private/topic/task words.
    for bad in [
        "host-box.example.work",
        "sub.example.arpa",
        "service.example.work:8080",
        "198.51.100.42",
        "203.0.113.5:8080",
        "::1",
        "localhost",
        "https://example.com/model",
        "/srv/app/notes.md",
        "data\\subdir\\file.txt",
        "user@host.example",
        "diary helper",
        "task: fix billing bug",
        "topic: secret medical report",
        "working on a very long task description sentence",
    ] {
        assert!(
            matches!(validate_public_who(bad), Err(ActionEventError::UnsafeWho(_))),
            "expected unsafe who {bad:?} to be rejected"
        );
        assert_eq!(sanitize_public_who(Some(bad)), None);
    }

    // emit() strips unsafe who to None; emit_strict_who() returns Err(UnsafeWho).
    let mut emitter = ActionEventEmitter::new();
    let input = ActionEmitInput {
        run: "run-who",
        task: None,
        at: "2026-12-31T13:37:00Z",
        wire_kind: "thinking",
        state: LightState::Working,
        who: Some("198.51.100.42"),
        n: None,
        silence: ActionSilenceContext::NONE,
    };
    let sanitized = emitter
        .emit(&input)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "expected event with stripped who".to_owned())?;
    assert_eq!(sanitized.who, None);

    assert!(matches!(
        emitter.emit_strict_who(&input),
        Err(ActionEventError::UnsafeWho(_))
    ));

    Ok(())
}

#[test]
fn action_events_silent_on_diary() -> Result<(), String> {
    let mut emitter = ActionEventEmitter::new();
    let diary_silence = ActionSilenceContext {
        is_diary: true,
        novie_private_time: false,
        novie_sleep_hour: false,
    };
    for kind in ActionKind::ALL {
        let ev = emitter
            .emit_kind(
                "run-diary",
                Some("diary-task"),
                "2026-12-31T13:40:00Z",
                kind,
                LightState::Working,
                Some("Home-Helper"),
                None,
                diary_silence,
            )
            .map_err(|e| e.to_string())?;
        assert_eq!(ev, None, "Diary must emit zero events for {kind:?}");
    }
    assert_eq!(emitter.peek_seq("run-diary"), 0);
    Ok(())
}

#[test]
fn action_events_silent_during_novie_private_time() -> Result<(), String> {
    let mut emitter = ActionEventEmitter::new();
    let private_time_silence = ActionSilenceContext {
        is_diary: false,
        novie_private_time: true,
        novie_sleep_hour: false,
    };
    for kind in ActionKind::ALL {
        let ev = emitter
            .emit_kind(
                "run-private-time",
                Some("task-private"),
                "2026-12-31T13:41:00Z",
                kind,
                LightState::Working,
                Some("Home-Helper"),
                None,
                private_time_silence,
            )
            .map_err(|e| e.to_string())?;
        assert_eq!(
            ev, None,
            "novie_private_time must emit zero events for {kind:?}"
        );
    }
    assert_eq!(emitter.peek_seq("run-private-time"), 0);
    Ok(())
}

#[test]
fn action_events_silent_during_novie_sleep_hour() -> Result<(), String> {
    let mut emitter = ActionEventEmitter::new();
    let sleep_hour_silence = ActionSilenceContext {
        is_diary: false,
        novie_private_time: false,
        novie_sleep_hour: true,
    };
    for kind in ActionKind::ALL {
        let ev = emitter
            .emit_kind(
                "run-sleep-hour",
                Some("task-sleep"),
                "2026-12-31T04:15:00Z",
                kind,
                LightState::Working,
                Some("Home-Helper"),
                None,
                sleep_hour_silence,
            )
            .map_err(|e| e.to_string())?;
        assert_eq!(
            ev, None,
            "novie_sleep_hour (Novie 7:58 AM PIC-2 YES) must emit zero events for {kind:?}"
        );
    }
    assert_eq!(emitter.peek_seq("run-sleep-hour"), 0);
    Ok(())
}

#[test]
fn two_stage_route_with_action_event_emits_ranking_and_respects_silence() -> Result<(), String> {
    let policy = AgentPickerPolicy::default_embedded().map_err(|e| e.to_string())?;
    let router = TwoStageAutorouter::new(
        TwoStageConfig {
            enabled: true,
            shadow_only: true,
            split_moe_enabled: false,
        },
        policy,
    );
    let mut emitter = ActionEventEmitter::new();
    let stage1_in = Stage1Input {
        has_task_intent: true,
        ..Stage1Input::default()
    };
    let make_stage2 = || Stage2Input {
        stage1: Stage1Decision {
            v: 1,
            intake_target: IntakeTarget::Task,
            reason_code: Stage1ReasonCode::TaskIntentDetected,
        },
        picker_request: AgentPickRequest {
            all_at_home: true,
            ..AgentPickRequest::default()
        },
        requested_tools: vec!["rag".to_owned()],
        workflow: None,
        is_diary_or_tainted: false,
        request_split_moe: false,
        split_moe_border: None,
        user_override_model: None,
        user_override_provider_kind: None,
    };

    // Normal context emits ActionKind::Ranking.
    let normal = router
        .route_with_action_event(
            &stage1_in,
            make_stage2(),
            &mut emitter,
            "run-2s",
            Some("task-2s"),
            "2026-12-31T13:45:00Z",
            ActionSilenceContext::NONE,
        )
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "expected TwoStageRouteOutcome".to_owned())?;
    let ev = normal
        .ranking_event
        .ok_or_else(|| "expected ranking ActionEvent".to_owned())?;
    assert_eq!(ev.kind, ActionKind::Ranking);
    assert_eq!(ev.state, LightState::Working);
    assert_eq!(ev.seq, 0);

    // Sleep hour emits ZERO events and does not advance seq.
    let asleep = router
        .route_with_action_event(
            &stage1_in,
            make_stage2(),
            &mut emitter,
            "run-2s",
            Some("task-2s"),
            "2026-12-31T04:20:00Z",
            ActionSilenceContext {
                is_diary: false,
                novie_private_time: false,
                novie_sleep_hour: true,
            },
        )
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "expected TwoStageRouteOutcome during sleep".to_owned())?;
    assert_eq!(asleep.ranking_event, None);
    assert_eq!(emitter.peek_seq("run-2s"), 1);

    Ok(())
}

#[test]
fn h16_new_rust_modules_have_zero_hardcoded_model_names() -> Result<(), String> {
    let policy = AgentPickerPolicy::default_embedded().map_err(|e| e.to_string())?;
    let mut forbidden_tokens: BTreeSet<String> = BTreeSet::new();
    for agent in policy.agents.values() {
        let model_lc = agent.t3_model.to_ascii_lowercase();
        forbidden_tokens.insert(model_lc.clone());
        if let Some((_, tail)) = model_lc.rsplit_once(':') {
            forbidden_tokens.insert(tail.to_owned());
        }
    }
    for (label, src) in [
        ("handover.rs", HANDOVER_RS_SOURCE),
        ("two_stage.rs", TWO_STAGE_RS_SOURCE),
        ("action_events.rs", ACTION_EVENTS_RS_SOURCE),
    ] {
        let lower = src.to_ascii_lowercase();
        for tok in &forbidden_tokens {
            assert!(
                !lower.contains(tok),
                "hard-coded model token '{tok}' must not appear in {label}"
            );
        }
    }
    Ok(())
}
