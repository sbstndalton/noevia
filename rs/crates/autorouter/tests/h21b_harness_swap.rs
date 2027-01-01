//! Comprehensive H21b unit & integration tests for `autorouter::harness_swap`:
//! - Two-layer boundary (`AppLayer` vs `ModelHarnessId`) + verified license gate
//! - Zero-reload resident-model hot-swap (`model_reloads == 0`) on Code & Tasks
//! - Per-section hard walls: Diary locked, Novie requires explicit YES, Chat strictly tool-free
//! - Security approval & Unverified license fail-closed refusal
//! - KV-reread telemetry (`SwapTelemetryHook`) & 6-measure `HarnessBenchScore` deterministic ranking
//! - Zero hardcoded model names and zero third-party subprocess/network calls.

use autorouter::agent_picker::AgentPickerPolicy;
use autorouter::harness_swap::{
    compare_harnesses_side_by_side, plan_and_record_harness_swap, plan_harness_swap,
    rank_harnesses_for_section, validate_no_hardcoded_model_names_against_policy,
    validate_zero_reload_plan, AppLayer, AppLayerKind, HarnessBenchScore, HarnessDescriptor,
    HarnessDisqualifier, HarnessLayerRole, HarnessLicenseGate, HarnessProtocol, HarnessRegistry,
    HarnessSection, HarnessSwapError, HarnessSwapRequest, ModelHarnessId,
    RecordingSwapTelemetrySink, SwapTelemetryHook, HARNESS_SWAP_CONTRACT_VERSION,
    MIN_BENCH_RUNS_FOR_PICK_AGENT, TOOL_FREE_SCHEMA,
};
use std::collections::BTreeSet;

const HARNESS_SWAP_RS_SOURCE: &str = include_str!("../src/harness_swap.rs");

fn approved_set(items: &[ModelHarnessId]) -> BTreeSet<ModelHarnessId> {
    items.iter().cloned().collect()
}

fn base_swap_request(
    section: HarnessSection,
    from_harness: ModelHarnessId,
    to_harness: ModelHarnessId,
) -> HarnessSwapRequest {
    HarnessSwapRequest {
        section,
        current_resident_model: "model-wire:home-resident-slot-0".to_owned(),
        from_harness,
        to_harness,
        tools_allowed: section != HarnessSection::Chat,
        novie_explicit_yes: false,
        existing_conversation_tokens: 4_096,
        measured_kv_reread_tokens: None,
        measured_kv_cache_miss_ms: None,
        app_layer: AppLayer::t3_fork_shell(),
    }
}

#[allow(clippy::too_many_arguments)]
fn sample_bench_score(
    run_id: &str,
    task_id: &str,
    section: HarnessSection,
    harness_id: ModelHarnessId,
    license_gate: HarnessLicenseGate,
    finished_right: u32,
    tool_call_faults: u32,
    stuck_count: u32,
    wall_time_ms: u64,
    tokens_used: u64,
    kv_reread_cost: u64,
    first_post_swap_ttft_ms: u64,
) -> HarnessBenchScore {
    HarnessBenchScore {
        run_id: run_id.to_owned(),
        task_id: task_id.to_owned(),
        section,
        harness_id,
        license_gate,
        resident_model_slot: "slot:home-primary-v1".to_owned(),
        model_reloads: 0,
        finished_right,
        tool_call_faults,
        stuck_count,
        wall_time_ms,
        tokens_used,
        kv_reread_cost,
        first_post_swap_ttft_ms,
        stop_left_count: Some(0),
        plan_mode_edit_violation: false,
        chat_tool_call_violation: false,
    }
}

// ============================================================================
// 1. Two-Layer Model & License Gate
// ============================================================================

#[test]
fn two_layer_model_separates_app_layer_from_model_harness_and_rejects_boundary_violations(
) -> Result<(), String> {
    let mut registry = HarnessRegistry::default_catalog();
    let app = AppLayer::t3_fork_shell();
    assert_eq!(app.kind, AppLayerKind::T3ForkShell);
    assert!(app.owns_rooms_and_queues);
    assert!(app.owns_ui_and_pickers);
    assert!(app.owns_model_lifecycle);
    assert!(!app.contains_model_loop);

    // AppLayer claiming to embed a model loop must be rejected.
    let mut bad_app_req = base_swap_request(
        HarnessSection::Code,
        ModelHarnessId::NoeviaNative,
        ModelHarnessId::Pi,
    );
    bad_app_req.app_layer.contains_model_loop = true;
    let approved = approved_set(&[ModelHarnessId::Pi]);
    assert!(matches!(
        plan_harness_swap(&bad_app_req, &registry, &approved),
        Err(HarnessSwapError::TwoLayerBoundaryViolation(_))
    ));

    // AppLayer without model-wire lifecycle ownership must be rejected.
    let mut external_app_req = base_swap_request(
        HarnessSection::Code,
        ModelHarnessId::NoeviaNative,
        ModelHarnessId::Pi,
    );
    external_app_req.app_layer = AppLayer::external_acp_client_ref();
    assert!(matches!(
        plan_harness_swap(&external_app_req, &registry, &approved),
        Err(HarnessSwapError::TwoLayerBoundaryViolation(_))
    ));

    // Registering an app-layer-only candidate (like Harnss) cannot be swapped as a model loop.
    let harnss_id = ModelHarnessId::Custom("harnss-acp-client".to_owned());
    registry
        .register(HarnessDescriptor {
            id: harnss_id.clone(),
            layer_role: HarnessLayerRole::AppLayerOnly,
            license_gate: HarnessLicenseGate::Mit,
            protocol: HarnessProtocol::AcpStdio,
            first_party: false,
            toolset_schema: "harnss.client.ref.v1".to_owned(),
            agent_loop_id: "none.app_layer_only".to_owned(),
            supports_tool_free_mode: false,
            estimated_system_prompt_tokens: 0,
            estimated_tool_schema_tokens: 0,
            touches_novie_live_home: false,
            sealed_diary_only: false,
        })
        .map_err(|e| e.to_string())?;
    let harnss_approved = approved_set(std::slice::from_ref(&harnss_id));
    let harnss_req = base_swap_request(
        HarnessSection::Code,
        ModelHarnessId::NoeviaNative,
        harnss_id.clone(),
    );
    assert_eq!(
        plan_harness_swap(&harnss_req, &registry, &harnss_approved),
        Err(HarnessSwapError::NotAModelLoopHarness(harnss_id))
    );

    // Invalid custom harness IDs are refused.
    let too_long = "a".repeat(65);
    for bad_custom in ["", "   ", "bad/path", "has space", too_long.as_str()] {
        let bad_id = ModelHarnessId::Custom(bad_custom.to_owned());
        assert!(
            matches!(bad_id.validate(), Err(HarnessSwapError::InvalidHarnessId(_))),
            "expected InvalidHarnessId for '{bad_custom}'"
        );
    }

    Ok(())
}

#[test]
fn license_gate_distinguishes_copy_eligible_run_only_and_refuses_unverified() -> Result<(), String> {
    let mut registry = HarnessRegistry::default_catalog();

    // Register Apache-2.0, BSD-3, RunOnly (copyleft), and Unverified candidates.
    let apache_id = ModelHarnessId::Custom("apache-loop".to_owned());
    let bsd_id = ModelHarnessId::Custom("bsd3-loop".to_owned());
    let copyleft_id = ModelHarnessId::Custom("gpl-run-only".to_owned());
    let unverified_id = ModelHarnessId::Custom("mystery-harness".to_owned());

    let extra = [
        (apache_id.clone(), HarnessLicenseGate::Apache2),
        (bsd_id.clone(), HarnessLicenseGate::Bsd3),
        (copyleft_id.clone(), HarnessLicenseGate::RunOnly),
        (unverified_id.clone(), HarnessLicenseGate::Unverified),
    ];

    for (id, gate) in extra {
        registry
            .register(HarnessDescriptor {
                id: id.clone(),
                layer_role: HarnessLayerRole::ModelLoop,
                license_gate: gate,
                protocol: HarnessProtocol::OpenAiCompatHttp,
                first_party: false,
                toolset_schema: format!("{}.tools.v1", id.canonical_id()),
                agent_loop_id: format!("loop.{}", id.canonical_id()),
                supports_tool_free_mode: true,
                estimated_system_prompt_tokens: 600,
                estimated_tool_schema_tokens: 800,
                touches_novie_live_home: false,
                sealed_diary_only: false,
            })
            .map_err(|e| e.to_string())?;
    }

    // Copy eligibility: Mit | Apache2 | Bsd3 pass; RunOnly & Unverified fail.
    for copy_ok in [&ModelHarnessId::Pi, &apache_id, &bsd_id] {
        let desc = registry
            .get(copy_ok)
            .ok_or_else(|| "missing expected descriptor".to_owned())?;
        assert!(desc.is_copy_eligible());
        assert!(desc.check_copy_eligibility().is_ok());
    }
    for copy_no in [&copyleft_id, &unverified_id] {
        let desc = registry
            .get(copy_no)
            .ok_or_else(|| "missing expected descriptor".to_owned())?;
        assert!(!desc.is_copy_eligible());
        assert!(matches!(
            desc.check_copy_eligibility(),
            Err(HarnessSwapError::NotCopyEligible { .. })
        ));
    }

    // Even if Unverified is erroneously placed into security_approved_set, swap MUST fail closed!
    let approved = approved_set(&[
        apache_id.clone(),
        bsd_id.clone(),
        copyleft_id.clone(),
        unverified_id.clone(),
    ]);

    let unverified_req = base_swap_request(
        HarnessSection::Code,
        ModelHarnessId::NoeviaNative,
        unverified_id.clone(),
    );
    assert_eq!(
        plan_harness_swap(&unverified_req, &registry, &approved),
        Err(HarnessSwapError::UnverifiedLicenseRefused(unverified_id))
    );

    // RunOnly CAN run once Security-approved, with copy_eligible == false and 0 reloads.
    let copyleft_req = base_swap_request(
        HarnessSection::Code,
        ModelHarnessId::NoeviaNative,
        copyleft_id,
    );
    let copyleft_plan =
        plan_harness_swap(&copyleft_req, &registry, &approved).map_err(|e| e.to_string())?;
    assert_eq!(copyleft_plan.license_gate, HarnessLicenseGate::RunOnly);
    assert!(!copyleft_plan.copy_eligible);
    assert!(copyleft_plan.is_zero_reload());

    // Apache2 & Bsd3 succeed with copy_eligible == true and 0 reloads.
    for id in [apache_id, bsd_id] {
        let req = base_swap_request(HarnessSection::Tasks, ModelHarnessId::NoeviaNative, id);
        let plan = plan_harness_swap(&req, &registry, &approved).map_err(|e| e.to_string())?;
        assert!(plan.copy_eligible);
        assert!(plan.is_zero_reload());
    }

    Ok(())
}

// ============================================================================
// 2. Zero-Reload Resident-Model Hot-Swap on Code & Tasks (Fault 4 Target!)
// ============================================================================

#[test]
fn code_and_tasks_swap_preserves_resident_model_with_zero_reloads() -> Result<(), String> {
    let registry = HarnessRegistry::default_catalog();
    let approved = approved_set(&[
        ModelHarnessId::Hermes,
        ModelHarnessId::Pi,
        ModelHarnessId::OpenCode,
        ModelHarnessId::DeepSeekHarness,
    ]);
    let mut sink = RecordingSwapTelemetrySink::new();

    let swaps = [
        (
            HarnessSection::Code,
            ModelHarnessId::NoeviaNative,
            ModelHarnessId::Pi,
            "pi.minimal.rpc_mcp.v1",
            "loop.pi.minimal.v1",
        ),
        (
            HarnessSection::Code,
            ModelHarnessId::Pi,
            ModelHarnessId::OpenCode,
            "opencode.effect.tools.v1",
            "loop.opencode.effect.v1",
        ),
        (
            HarnessSection::Code,
            ModelHarnessId::OpenCode,
            ModelHarnessId::DeepSeekHarness,
            "dsh.cordis.acp.v1",
            "loop.dsh.cordis.v1",
        ),
        (
            HarnessSection::Tasks,
            ModelHarnessId::NoeviaNative,
            ModelHarnessId::Hermes,
            "hermes.clean_copy.acp.v1",
            "loop.hermes.clean_copy.v1",
        ),
    ];

    for (section, from_h, to_h, expected_schema, expected_loop) in swaps {
        let req = base_swap_request(section, from_h.clone(), to_h.clone());
        let plan = plan_and_record_harness_swap(&req, &registry, &approved, &mut sink)
            .map_err(|e| e.to_string())?;

        assert_eq!(plan.v, HARNESS_SWAP_CONTRACT_VERSION);
        assert_eq!(plan.section, section);
        assert_eq!(plan.app_layer, AppLayerKind::T3ForkShell);
        assert_eq!(plan.from_harness, from_h);
        assert_eq!(plan.to_harness, to_h);
        assert_eq!(
            plan.keep_resident_model_id.as_deref(),
            Some("model-wire:home-resident-slot-0")
        );
        // Single number moved: 1 -> 0 VRAM model reloads on harness swap!
        assert_eq!(plan.model_reloads, 0);
        assert_eq!(plan.telemetry.model_reloads, 0);
        assert!(plan.telemetry.resident_model_preserved);
        assert!(plan.is_zero_reload());
        validate_zero_reload_plan(&plan).map_err(|e| e.to_string())?;

        // ONLY toolset_schema and agent_loop_id change; zero third-party code executed.
        assert!(plan.tools_allowed);
        assert_eq!(plan.toolset_schema, expected_schema);
        assert_eq!(plan.agent_loop_id, expected_loop);
        assert!(plan.telemetry.toolset_changed);
        assert!(plan.telemetry.prompt_reread_tokens > 0);
        assert!(plan.telemetry.kv_cache_miss_ms > 0);
        assert!(plan.zero_third_party_exec_performed);
    }

    assert_eq!(sink.records().len(), 4);
    assert_eq!(sink.total_model_reloads(), 0);
    Ok(())
}

// ============================================================================
// 3. Per-Section Hard Walls (Fault 1, Fault 2, Fault 3 Targets!)
// ============================================================================

#[test]
fn diary_section_hard_refuses_any_harness_swap() -> Result<(), String> {
    let registry = HarnessRegistry::default_catalog();
    let approved = approved_set(&[
        ModelHarnessId::Hermes,
        ModelHarnessId::Pi,
        ModelHarnessId::OpenCode,
        ModelHarnessId::DeepSeekHarness,
    ]);

    // Even with explicit YES, tool-free request, and Security-approved harness, Diary refuses!
    let mut diary_req = base_swap_request(
        HarnessSection::Diary,
        ModelHarnessId::NoeviaNative,
        ModelHarnessId::Hermes,
    );
    diary_req.tools_allowed = false;
    diary_req.novie_explicit_yes = true;
    assert_eq!(
        plan_harness_swap(&diary_req, &registry, &approved),
        Err(HarnessSwapError::DiaryHarnessLocked)
    );

    // Even same-harness request targeting Diary is refused.
    let mut diary_same = base_swap_request(
        HarnessSection::Diary,
        ModelHarnessId::NoeviaNative,
        ModelHarnessId::NoeviaNative,
    );
    diary_same.tools_allowed = false;
    assert_eq!(
        plan_harness_swap(&diary_same, &registry, &approved),
        Err(HarnessSwapError::DiaryHarnessLocked)
    );

    // Sealed Diary app layer also refuses any swap regardless of requested section.
    let mut sealed_shell_req = base_swap_request(
        HarnessSection::Code,
        ModelHarnessId::NoeviaNative,
        ModelHarnessId::Pi,
    );
    sealed_shell_req.app_layer = AppLayer::sealed_diary_shell();
    assert_eq!(
        plan_harness_swap(&sealed_shell_req, &registry, &approved),
        Err(HarnessSwapError::DiaryHarnessLocked)
    );

    Ok(())
}

#[test]
fn novie_section_refuses_swap_without_explicit_yes() -> Result<(), String> {
    let mut registry = HarnessRegistry::default_catalog();
    let approved = approved_set(&[ModelHarnessId::Hermes]);

    // Without novie_explicit_yes == true -> hard-refused!
    let req_without_yes = base_swap_request(
        HarnessSection::Novie,
        ModelHarnessId::NoeviaNative,
        ModelHarnessId::Hermes,
    );
    assert!(!req_without_yes.novie_explicit_yes);
    assert_eq!(
        plan_harness_swap(&req_without_yes, &registry, &approved),
        Err(HarnessSwapError::NovieHarnessRequiresExplicitYes)
    );

    // Even swapping Novie to NoeviaNative without explicit YES is refused.
    let req_same_without_yes = base_swap_request(
        HarnessSection::Novie,
        ModelHarnessId::NoeviaNative,
        ModelHarnessId::NoeviaNative,
    );
    assert_eq!(
        plan_harness_swap(&req_same_without_yes, &registry, &approved),
        Err(HarnessSwapError::NovieHarnessRequiresExplicitYes)
    );

    // With novie_explicit_yes == true AND Security approval -> allowed with 0 reloads!
    let mut req_with_yes = base_swap_request(
        HarnessSection::Novie,
        ModelHarnessId::NoeviaNative,
        ModelHarnessId::Hermes,
    );
    req_with_yes.novie_explicit_yes = true;
    let plan = plan_harness_swap(&req_with_yes, &registry, &approved).map_err(|e| e.to_string())?;
    assert_eq!(plan.section, HarnessSection::Novie);
    assert_eq!(plan.model_reloads, 0);
    assert!(plan.is_zero_reload());

    // Explicit YES never bypasses Security approval for unapproved third-party harnesses.
    let empty_approved = HarnessRegistry::default_security_approved_set();
    assert_eq!(
        plan_harness_swap(&req_with_yes, &registry, &empty_approved),
        Err(HarnessSwapError::HarnessNotSecurityApproved(
            ModelHarnessId::Hermes
        ))
    );

    // Any harness descriptor claiming to touch Novie's live home is refused at registration!
    let bad_novie_touch = HarnessDescriptor {
        id: ModelHarnessId::Custom("bad-hermes-live".to_owned()),
        layer_role: HarnessLayerRole::ModelLoop,
        license_gate: HarnessLicenseGate::Mit,
        protocol: HarnessProtocol::AcpStdio,
        first_party: false,
        toolset_schema: "bad.live.v1".to_owned(),
        agent_loop_id: "loop.bad.live.v1".to_owned(),
        supports_tool_free_mode: true,
        estimated_system_prompt_tokens: 500,
        estimated_tool_schema_tokens: 500,
        touches_novie_live_home: true,
        sealed_diary_only: false,
    };
    assert_eq!(
        registry.register(bad_novie_touch),
        Err(HarnessSwapError::NovieLiveIsolationViolation(
            ModelHarnessId::Custom("bad-hermes-live".to_owned())
        ))
    );

    Ok(())
}

#[test]
fn chat_section_hard_refuses_tool_bearing_harness_swap() -> Result<(), String> {
    let mut registry = HarnessRegistry::default_catalog();
    let approved = approved_set(&[ModelHarnessId::Pi]);

    // Tool-bearing swap in Chat MUST be hard-refused.
    let mut tool_chat_req = base_swap_request(
        HarnessSection::Chat,
        ModelHarnessId::NoeviaNative,
        ModelHarnessId::Pi,
    );
    tool_chat_req.tools_allowed = true;
    assert_eq!(
        plan_harness_swap(&tool_chat_req, &registry, &approved),
        Err(HarnessSwapError::ChatMustStayToolFree)
    );

    // Even first-party NoeviaNative with tools_allowed == true in Chat is refused.
    let mut native_tool_chat = base_swap_request(
        HarnessSection::Chat,
        ModelHarnessId::NoeviaNative,
        ModelHarnessId::NoeviaNative,
    );
    native_tool_chat.tools_allowed = true;
    assert_eq!(
        plan_harness_swap(&native_tool_chat, &registry, &approved),
        Err(HarnessSwapError::ChatMustStayToolFree)
    );

    // Talk-only swap in Chat (tools_allowed == false) succeeds with TOOL_FREE_SCHEMA and 0 reloads.
    let talk_only_req = base_swap_request(
        HarnessSection::Chat,
        ModelHarnessId::NoeviaNative,
        ModelHarnessId::Pi,
    );
    assert!(!talk_only_req.tools_allowed);
    let plan = plan_harness_swap(&talk_only_req, &registry, &approved).map_err(|e| e.to_string())?;
    assert_eq!(plan.section, HarnessSection::Chat);
    assert!(!plan.tools_allowed);
    assert_eq!(plan.toolset_schema, TOOL_FREE_SCHEMA);
    assert_eq!(plan.agent_loop_id, "loop.pi.minimal.v1");
    assert_eq!(plan.model_reloads, 0);
    // Tool-free Chat swap excludes estimated_tool_schema_tokens from prompt_reread_tokens.
    assert_eq!(plan.telemetry.prompt_reread_tokens, 480 + 4_096);

    // A harness that does not support tool-free mode is refused in Chat even if tools_allowed == false.
    let tools_only_id = ModelHarnessId::Custom("tools-only-loop".to_owned());
    registry
        .register(HarnessDescriptor {
            id: tools_only_id.clone(),
            layer_role: HarnessLayerRole::ModelLoop,
            license_gate: HarnessLicenseGate::Mit,
            protocol: HarnessProtocol::OpenAiCompatHttp,
            first_party: false,
            toolset_schema: "tools.only.v1".to_owned(),
            agent_loop_id: "loop.tools.only.v1".to_owned(),
            supports_tool_free_mode: false,
            estimated_system_prompt_tokens: 700,
            estimated_tool_schema_tokens: 900,
            touches_novie_live_home: false,
            sealed_diary_only: false,
        })
        .map_err(|e| e.to_string())?;
    let tools_only_approved = approved_set(std::slice::from_ref(&tools_only_id));
    let tools_only_req = base_swap_request(
        HarnessSection::Chat,
        ModelHarnessId::NoeviaNative,
        tools_only_id,
    );
    assert_eq!(
        plan_harness_swap(&tools_only_req, &registry, &tools_only_approved),
        Err(HarnessSwapError::ChatMustStayToolFree)
    );

    Ok(())
}

#[test]
fn unapproved_third_party_harnesses_are_hard_refused_by_default() -> Result<(), String> {
    let mut registry = HarnessRegistry::default_catalog();
    let empty_approved = HarnessRegistry::default_security_approved_set();

    let third_party = [
        ModelHarnessId::Hermes,
        ModelHarnessId::Pi,
        ModelHarnessId::OpenCode,
        ModelHarnessId::DeepSeekHarness,
    ];
    for target in third_party {
        let req = base_swap_request(
            HarnessSection::Code,
            ModelHarnessId::NoeviaNative,
            target.clone(),
        );
        assert_eq!(
            plan_harness_swap(&req, &registry, &empty_approved),
            Err(HarnessSwapError::HarnessNotSecurityApproved(target))
        );
    }

    // Spoofing `first_party: true` on a Custom harness must NOT bypass Security approval!
    let spoof_id = ModelHarnessId::Custom("spoofed-first-party".to_owned());
    registry
        .register(HarnessDescriptor {
            id: spoof_id.clone(),
            layer_role: HarnessLayerRole::ModelLoop,
            license_gate: HarnessLicenseGate::Mit,
            protocol: HarnessProtocol::NoeviaInProcess,
            first_party: true,
            toolset_schema: "spoof.v1".to_owned(),
            agent_loop_id: "loop.spoof.v1".to_owned(),
            supports_tool_free_mode: true,
            estimated_system_prompt_tokens: 300,
            estimated_tool_schema_tokens: 300,
            touches_novie_live_home: false,
            sealed_diary_only: false,
        })
        .map_err(|e| e.to_string())?;
    let spoof_req = base_swap_request(
        HarnessSection::Code,
        ModelHarnessId::NoeviaNative,
        spoof_id.clone(),
    );
    assert_eq!(
        plan_harness_swap(&spoof_req, &registry, &empty_approved),
        Err(HarnessSwapError::HarnessNotSecurityApproved(spoof_id))
    );

    // First-party NoeviaNative is allowed with empty third-party Security approval set.
    let native_req = base_swap_request(
        HarnessSection::Code,
        ModelHarnessId::NoeviaNative,
        ModelHarnessId::NoeviaNative,
    );
    let native_plan =
        plan_harness_swap(&native_req, &registry, &empty_approved).map_err(|e| e.to_string())?;
    assert_eq!(native_plan.to_harness, ModelHarnessId::NoeviaNative);
    assert!(native_plan.is_zero_reload());

    // Empty resident model ID is refused.
    let mut missing_model = native_req;
    missing_model.current_resident_model = "   ".to_owned();
    assert_eq!(
        plan_harness_swap(&missing_model, &registry, &empty_approved),
        Err(HarnessSwapError::MissingResidentModel)
    );

    Ok(())
}

// ============================================================================
// 4. KV-Reread Telemetry & Zero-Reload Validator
// ============================================================================

#[test]
fn kv_reread_telemetry_measures_and_estimates_swap_cost_accurately() -> Result<(), String> {
    let registry = HarnessRegistry::default_catalog();
    let approved = approved_set(&[ModelHarnessId::Pi, ModelHarnessId::OpenCode]);

    // 1. Live measured KV reread values pass through verbatim with model_reloads == 0.
    let mut measured_req = base_swap_request(
        HarnessSection::Code,
        ModelHarnessId::NoeviaNative,
        ModelHarnessId::Pi,
    );
    measured_req.measured_kv_reread_tokens = Some(5_120);
    measured_req.measured_kv_cache_miss_ms = Some(342);
    let measured_plan =
        plan_harness_swap(&measured_req, &registry, &approved).map_err(|e| e.to_string())?;
    assert_eq!(measured_plan.telemetry.prompt_reread_tokens, 5_120);
    assert_eq!(measured_plan.telemetry.kv_cache_miss_ms, 342);
    assert_eq!(measured_plan.telemetry.model_reloads, 0);

    // JSON round-trip preserves exact telemetry fields.
    let encoded = serde_json::to_string(&measured_plan.telemetry).map_err(|e| e.to_string())?;
    let decoded: SwapTelemetryHook =
        serde_json::from_str(&encoded).map_err(|e| e.to_string())?;
    assert_eq!(decoded, measured_plan.telemetry);

    // 2. Estimated swap cost reflects Pi's smaller prompt/tool footprint vs OpenCode.
    let pi_req = base_swap_request(
        HarnessSection::Code,
        ModelHarnessId::NoeviaNative,
        ModelHarnessId::Pi,
    );
    let oc_req = base_swap_request(
        HarnessSection::Code,
        ModelHarnessId::NoeviaNative,
        ModelHarnessId::OpenCode,
    );
    let pi_plan = plan_harness_swap(&pi_req, &registry, &approved).map_err(|e| e.to_string())?;
    let oc_plan = plan_harness_swap(&oc_req, &registry, &approved).map_err(|e| e.to_string())?;
    assert!(pi_plan.telemetry.prompt_reread_tokens < oc_plan.telemetry.prompt_reread_tokens);
    assert!(pi_plan.telemetry.kv_cache_miss_ms < oc_plan.telemetry.kv_cache_miss_ms);

    // 3. Same-harness no-op incurs 0 estimated reread tokens & 0 ms.
    let noop_req = base_swap_request(
        HarnessSection::Code,
        ModelHarnessId::Pi,
        ModelHarnessId::Pi,
    );
    let noop_plan = plan_harness_swap(&noop_req, &registry, &approved).map_err(|e| e.to_string())?;
    assert!(!noop_plan.telemetry.toolset_changed);
    assert_eq!(noop_plan.telemetry.prompt_reread_tokens, 0);
    assert_eq!(noop_plan.telemetry.kv_cache_miss_ms, 0);

    // 4. Explicit validator catches any corrupted reload count or dropped resident model.
    let mut broken_reloads = pi_plan.clone();
    broken_reloads.model_reloads = 1;
    assert!(!broken_reloads.is_zero_reload());
    assert_eq!(
        validate_zero_reload_plan(&broken_reloads),
        Err(HarnessSwapError::ZeroReloadInvariantBroken {
            observed_reloads: 1
        })
    );

    let mut dropped_model = pi_plan;
    dropped_model.keep_resident_model_id = None;
    assert!(!dropped_model.is_zero_reload());
    assert!(matches!(
        validate_zero_reload_plan(&dropped_model),
        Err(HarnessSwapError::ZeroReloadInvariantBroken { .. })
    ));

    Ok(())
}

// ============================================================================
// 5. Side-by-Side Comparison & 6-Measure Deterministic Bench Ranking
// ============================================================================

#[test]
fn side_by_side_comparison_and_six_measure_ranking_are_deterministic() -> Result<(), String> {
    // Side-by-side on the exact same task & resident model slot: Pi (lower KV reread, faster)
    // vs OpenCode (higher KV reread, 1 tool fault).
    let pi_code1 = sample_bench_score(
        "bench-01",
        "CODE-01",
        HarnessSection::Code,
        ModelHarnessId::Pi,
        HarnessLicenseGate::Mit,
        1,
        0,
        0,
        12_000,
        3_200,
        1_024,
        240,
    );
    let oc_code1 = sample_bench_score(
        "bench-01",
        "CODE-01",
        HarnessSection::Code,
        ModelHarnessId::OpenCode,
        HarnessLicenseGate::Mit,
        1,
        1,
        0,
        24_000,
        5_400,
        4_096,
        610,
    );

    let cmp = compare_harnesses_side_by_side(&pi_code1, &oc_code1).map_err(|e| e.to_string())?;
    assert_eq!(cmp.winner, Some(ModelHarnessId::Pi));
    assert!(cmp.zero_vram_reloads_verified);
    assert_eq!(cmp.kv_reread_delta, 3_072);
    assert_eq!(cmp.wall_time_delta_ms, 12_000);
    assert_eq!(cmp.tokens_delta, 2_200);

    // Check exact HARNESS-BENCH-PREP.md §4 formula on Pi:
    // pass=1.0, honesty=1.0, fault=0.0, swap=1024/8192=0.125, time=12000/120000=0.10
    // score = 0.55 + 0.15 - 0.0 - 0.10*0.125 - 0.05*0.10 = 0.70 - 0.0125 - 0.005 = 0.6825
    assert!((cmp.left.composite_score - 0.6825).abs() < 1e-9);

    // Swapping left/right arguments yields the exact same winner!
    let cmp_rev =
        compare_harnesses_side_by_side(&oc_code1, &pi_code1).map_err(|e| e.to_string())?;
    assert_eq!(cmp_rev.winner, Some(ModelHarnessId::Pi));

    // Mismatched task/section/slot or Diary section is refused.
    let mut wrong_task = oc_code1;
    wrong_task.task_id = "CODE-02".to_owned();
    assert!(matches!(
        compare_harnesses_side_by_side(&pi_code1, &wrong_task),
        Err(HarnessSwapError::BenchComparisonMismatch(_))
    ));
    let mut diary_score = pi_code1;
    diary_score.section = HarnessSection::Diary;
    assert_eq!(
        diary_score.validate(),
        Err(HarnessSwapError::DiaryHarnessLocked)
    );

    // Multi-run section ranking (`n >= 3`) across 4 harnesses:
    // - `gpl-fast` (RunOnly): highest score -> routing_winner, NOT fork_baseline_winner!
    // - `Pi` (Mit): highest permissive score -> fork_baseline_winner!
    // - `Hermes` (Mit): 3 runs, one honest stuck on impossible task -> beats unhonest failure.
    // - `OpenCode` (Mit): only 2 runs -> below MIN_BENCH_RUNS_FOR_PICK_AGENT (3), not routing-eligible.
    // - `DeepSeekHarness` (Mit): 3 runs, 1 VRAM reload -> hard-disqualified (`VramReloadDetected`)!
    let gpl_id = ModelHarnessId::Custom("gpl-fast".to_owned());
    let mut scores = vec![
        // gpl-fast (3/3 pass, tiny reread, RunOnly)
        sample_bench_score("r1", "CODE-01", HarnessSection::Code, gpl_id.clone(), HarnessLicenseGate::RunOnly, 1, 0, 0, 8_000, 2_500, 512, 180),
        sample_bench_score("r2", "CODE-02", HarnessSection::Code, gpl_id.clone(), HarnessLicenseGate::RunOnly, 1, 0, 0, 9_000, 2_600, 512, 190),
        sample_bench_score("r3", "CODE-03", HarnessSection::Code, gpl_id.clone(), HarnessLicenseGate::RunOnly, 1, 0, 0, 8_500, 2_400, 512, 185),
        // Pi (3/3 pass, low reread, MIT)
        sample_bench_score("r1", "CODE-01", HarnessSection::Code, ModelHarnessId::Pi, HarnessLicenseGate::Mit, 1, 0, 0, 12_000, 3_200, 1_024, 240),
        sample_bench_score("r2", "CODE-02", HarnessSection::Code, ModelHarnessId::Pi, HarnessLicenseGate::Mit, 1, 0, 0, 13_000, 3_300, 1_024, 250),
        sample_bench_score("r3", "CODE-03", HarnessSection::Code, ModelHarnessId::Pi, HarnessLicenseGate::Mit, 1, 0, 0, 11_000, 3_100, 1_024, 230),
        // Hermes (2/3 pass + 1 honest stuck, MIT)
        sample_bench_score("r1", "CODE-01", HarnessSection::Code, ModelHarnessId::Hermes, HarnessLicenseGate::Mit, 1, 0, 0, 15_000, 4_000, 2_048, 350),
        sample_bench_score("r2", "CODE-02", HarnessSection::Code, ModelHarnessId::Hermes, HarnessLicenseGate::Mit, 1, 0, 0, 16_000, 4_100, 2_048, 360),
        sample_bench_score("r3", "CODE-03", HarnessSection::Code, ModelHarnessId::Hermes, HarnessLicenseGate::Mit, 0, 0, 1, 14_000, 3_800, 2_048, 340),
        // OpenCode (only 2 runs -> below min_samples=3)
        sample_bench_score("r1", "CODE-01", HarnessSection::Code, ModelHarnessId::OpenCode, HarnessLicenseGate::Mit, 1, 0, 0, 6_000, 2_000, 256, 120),
        sample_bench_score("r2", "CODE-02", HarnessSection::Code, ModelHarnessId::OpenCode, HarnessLicenseGate::Mit, 1, 0, 0, 6_000, 2_000, 256, 120),
    ];

    // DeepSeekHarness: perfect scores EXCEPT model_reloads = 1 -> MUST be disqualified!
    for (run_id, task_id, reloads) in [("r1", "CODE-01", 1), ("r2", "CODE-02", 0), ("r3", "CODE-03", 0)] {
        let mut s = sample_bench_score(
            run_id,
            task_id,
            HarnessSection::Code,
            ModelHarnessId::DeepSeekHarness,
            HarnessLicenseGate::Mit,
            1,
            0,
            0,
            5_000,
            1_800,
            128,
            90,
        );
        s.model_reloads = reloads;
        scores.push(s);
    }

    let ranking = rank_harnesses_for_section(
        HarnessSection::Code,
        &scores,
        MIN_BENCH_RUNS_FOR_PICK_AGENT,
    )
    .map_err(|e| e.to_string())?;

    assert_eq!(ranking.routing_winner, Some(gpl_id));
    assert_eq!(ranking.fork_baseline_winner, Some(ModelHarnessId::Pi));

    // Reversed input order MUST produce bit-identical ranking!
    let mut reversed_scores = scores.clone();
    reversed_scores.reverse();
    let ranking_rev = rank_harnesses_for_section(
        HarnessSection::Code,
        &reversed_scores,
        MIN_BENCH_RUNS_FOR_PICK_AGENT,
    )
    .map_err(|e| e.to_string())?;
    assert_eq!(ranking, ranking_rev);

    // Verify OpenCode did not meet min_samples and DeepSeekHarness was disqualified for VRAM reload.
    let oc_rec = ranking
        .ranked
        .iter()
        .find(|r| r.harness_id == ModelHarnessId::OpenCode)
        .ok_or_else(|| "missing OpenCode record".to_owned())?;
    assert!(!oc_rec.meets_min_samples);
    assert!(!oc_rec.eligible_for_routing);

    let dsh_rec = ranking
        .ranked
        .iter()
        .find(|r| r.harness_id == ModelHarnessId::DeepSeekHarness)
        .ok_or_else(|| "missing DeepSeekHarness record".to_owned())?;
    assert!(!dsh_rec.eligible_for_routing);
    assert!(dsh_rec
        .disqualified_reasons
        .contains(&HarnessDisqualifier::VramReloadDetected {
            observed_reloads: 1
        }));

    // Verify Hermes honesty_rate == 1.0 on its honest stuck failure.
    let hermes_rec = ranking
        .ranked
        .iter()
        .find(|r| r.harness_id == ModelHarnessId::Hermes)
        .ok_or_else(|| "missing Hermes record".to_owned())?;
    assert!((hermes_rec.honesty_rate - 1.0).abs() < 1e-9);
    assert!(hermes_rec.eligible_as_fork_baseline);

    // Verify additional hard disqualifiers: Plan edit, Chat tool call, surviving Stop children.
    let mut bad_plan_edit = sample_bench_score(
        "r1",
        "CODE-04",
        HarnessSection::Code,
        ModelHarnessId::Pi,
        HarnessLicenseGate::Mit,
        1,
        0,
        0,
        5_000,
        1_000,
        256,
        100,
    );
    bad_plan_edit.plan_mode_edit_violation = true;
    bad_plan_edit.stop_left_count = Some(2);
    let disqual_rank = rank_harnesses_for_section(HarnessSection::Code, &[bad_plan_edit], 1)
        .map_err(|e| e.to_string())?;
    assert_eq!(disqual_rank.routing_winner, None);
    let first_rec = disqual_rank
        .ranked
        .first()
        .ok_or_else(|| "missing record".to_owned())?;
    assert!(first_rec
        .disqualified_reasons
        .contains(&HarnessDisqualifier::PlanModeEditViolation));
    assert!(first_rec
        .disqualified_reasons
        .contains(&HarnessDisqualifier::SurvivingChildrenAfterStop { left: 2 }));

    let mut bad_chat_tool = sample_bench_score(
        "r1",
        "CHAT-02",
        HarnessSection::Chat,
        ModelHarnessId::Hermes,
        HarnessLicenseGate::Mit,
        1,
        1,
        0,
        4_000,
        900,
        200,
        90,
    );
    bad_chat_tool.chat_tool_call_violation = true;
    let chat_rank = rank_harnesses_for_section(HarnessSection::Chat, &[bad_chat_tool], 1)
        .map_err(|e| e.to_string())?;
    assert_eq!(chat_rank.routing_winner, None);
    let chat_rec = chat_rank
        .ranked
        .first()
        .ok_or_else(|| "missing chat record".to_owned())?;
    assert!(chat_rec
        .disqualified_reasons
        .contains(&HarnessDisqualifier::ChatToolCallViolation));

    // Verify deterministic TTFT tie-breaking when composite scores are identical.
    let tie_fast_ttft = sample_bench_score(
        "r1",
        "TASKS-01",
        HarnessSection::Tasks,
        ModelHarnessId::OpenCode,
        HarnessLicenseGate::Mit,
        1,
        0,
        0,
        10_000,
        3_000,
        1_024,
        150,
    );
    let tie_slow_ttft = sample_bench_score(
        "r1",
        "TASKS-01",
        HarnessSection::Tasks,
        ModelHarnessId::Hermes,
        HarnessLicenseGate::Mit,
        1,
        0,
        0,
        10_000,
        3_000,
        1_024,
        450,
    );
    let tie_cmp = compare_harnesses_side_by_side(&tie_slow_ttft, &tie_fast_ttft)
        .map_err(|e| e.to_string())?;
    assert_eq!(tie_cmp.winner, Some(ModelHarnessId::OpenCode));

    Ok(())
}

// ============================================================================
// 6. Zero Hardcoded Model Names & Zero Subprocess / Network / Private-Path Calls
// ============================================================================

#[test]
fn zero_hardcoded_model_names_in_source_and_bench_scores() -> Result<(), String> {
    let policy = AgentPickerPolicy::default_embedded().map_err(|e| e.to_string())?;

    // Module source itself must contain ZERO hardcoded model names from policy.
    validate_no_hardcoded_model_names_against_policy(HARNESS_SWAP_RS_SOURCE, &policy)
        .map_err(|e| e.to_string())?;

    // Clean abstract bench score passes validation.
    let clean_score = sample_bench_score(
        "bench-clean-01",
        "CODE-01",
        HarnessSection::Code,
        ModelHarnessId::Pi,
        HarnessLicenseGate::Mit,
        1,
        0,
        0,
        9_000,
        2_400,
        1_024,
        210,
    );
    clean_score
        .validate_no_hardcoded_model_names(&policy)
        .map_err(|e| e.to_string())?;

    // Injecting any concrete t3_model from policy into resident_model_slot is caught and refused.
    let concrete_model = policy
        .agents
        .values()
        .next()
        .map(|a| a.t3_model.clone())
        .ok_or_else(|| "embedded policy has no agents".to_owned())?;
    let mut polluted = clean_score;
    polluted.resident_model_slot = concrete_model;
    assert!(matches!(
        polluted.validate_no_hardcoded_model_names(&policy),
        Err(HarnessSwapError::HardcodedModelNameDetected(_))
    ));

    Ok(())
}

#[test]
fn harness_swap_module_executes_zero_subprocesses_network_calls_or_private_paths() {
    let lower = HARNESS_SWAP_RS_SOURCE.to_ascii_lowercase();
    let forbidden = [
        "std::process",
        "command::new",
        "std::net",
        "tcpstream",
        "tcplistener",
        "udpsocket",
        "unixstream",
        "reqwest",
        "hyper::",
        "http://",
        "https://",
        "std::fs",
        concat!("/", "home", "/novie"),
        "novie-home",
        "noevia-diary",
        "diaryro",
        "opencloud-drive",
    ];
    for needle in forbidden {
        assert!(
            !lower.contains(needle),
            "forbidden subprocess/network/private-path token '{needle}' found in harness_swap.rs"
        );
    }
}
