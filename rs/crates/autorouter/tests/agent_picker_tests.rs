use autorouter::agent_picker::{
    pick_agent, AgentPerfStats, AgentPickDecision, AgentPickRequest, AgentPicker,
    AgentPickerConfig, AgentPickerError, AgentPickerPolicy, AgentPickerShadowMetrics, LedgerInput,
    LedgerStats, QuotaInput, QuotaReadingRecord, DEFAULT_AGENT_PICKER_POLICY_JSON,
    DEFAULT_AGENT_PICKER_POLICY_SHA256,
};
use serde::Deserialize;
use std::collections::BTreeMap;

const PARITY_FIXTURES_JSON: &str = include_str!("fixtures/agent_picker_parity.json");
const AGENT_PICKER_SOURCE: &str = include_str!("../src/agent_picker.rs");

#[derive(Debug, Deserialize)]
struct ParityBundle {
    schema_version: u32,
    policy_sha256: String,
    case_count: usize,
    cases: Vec<ParityCase>,
}

#[derive(Debug, Deserialize)]
struct ParityCase {
    id: String,
    input: ParityInput,
    expected: ParityExpected,
}

#[derive(Debug, Deserialize)]
struct ParityInput {
    area: String,
    difficulty: String,
    role: String,
    private: bool,
    files: Vec<String>,
    builder: Option<String>,
    owner_pick: Option<String>,
    exclude: Vec<String>,
    quota_kind: String,
    quota_jsonl: Option<String>,
    allow_offline_policy: bool,
    ledgers: Vec<String>,
    time_budget_min: Option<f64>,
    now_unix_s: i64,
}

#[derive(Debug, Deserialize)]
struct ParityExpected {
    schema_version: u32,
    refused: bool,
    wall_violation: Option<String>,
    agent: Option<String>,
    chosen: Option<String>,
    thinking: Option<String>,
    provider: Option<String>,
    t3_provider: Option<String>,
    t3_model: Option<String>,
    reason: String,
    second: Option<String>,
    third: Option<String>,
    pair: Option<Vec<String>>,
    blind_pair_required: bool,
    walls_applied: Vec<String>,
    quota_mode: String,
    quota_status: String,
    provider_quota_status: BTreeMap<String, String>,
    time_budget_min: Option<f64>,
    time_factor_applied: bool,
    area: String,
    role: String,
    difficulty: String,
    private: bool,
}

fn load_policy_or_fail() -> Option<AgentPickerPolicy> {
    let res = AgentPickerPolicy::default_embedded();
    assert!(res.is_ok(), "embedded policy must parse cleanly: {res:?}");
    res.ok()
}

fn build_request(inp: &ParityInput) -> AgentPickRequest {
    let quota_readings = match inp.quota_kind.as_str() {
        "missing_file" => QuotaInput::MissingFile,
        "jsonl" => QuotaInput::Jsonl(inp.quota_jsonl.clone().unwrap_or_default()),
        _ => QuotaInput::Omitted,
    };
    let ledger_stats = if inp.ledgers.is_empty() {
        LedgerInput::Empty
    } else {
        LedgerInput::Markdown(inp.ledgers.clone())
    };
    AgentPickRequest {
        area: inp.area.clone(),
        difficulty: inp.difficulty.clone(),
        role: inp.role.clone(),
        private: inp.private,
        all_at_home: false,
        files: inp.files.clone(),
        builder: inp.builder.clone(),
        owner_pick: inp.owner_pick.clone(),
        exclude: inp.exclude.clone(),
        quota_readings,
        allow_offline_policy: inp.allow_offline_policy,
        ledger_stats,
        time_budget_min: inp.time_budget_min,
        now_unix_s: inp.now_unix_s,
    }
}

fn assert_matches_expected(case_id: &str, got: &AgentPickDecision, exp: &ParityExpected) {
    assert_eq!(got.schema_version, exp.schema_version, "[{case_id}] schema_version");
    assert_eq!(got.refused, exp.refused, "[{case_id}] refused");
    assert_eq!(got.wall_violation, exp.wall_violation, "[{case_id}] wall_violation");
    assert_eq!(got.agent, exp.agent, "[{case_id}] agent");
    assert_eq!(got.chosen, exp.chosen, "[{case_id}] chosen");
    assert_eq!(got.thinking, exp.thinking, "[{case_id}] thinking");
    assert_eq!(got.provider, exp.provider, "[{case_id}] provider");
    assert_eq!(got.t3_provider, exp.t3_provider, "[{case_id}] t3_provider");
    assert_eq!(got.t3_model, exp.t3_model, "[{case_id}] t3_model");
    assert_eq!(got.reason, exp.reason, "[{case_id}] reason");
    assert_eq!(got.second, exp.second, "[{case_id}] second");
    assert_eq!(got.third, exp.third, "[{case_id}] third");
    assert_eq!(got.pair, exp.pair, "[{case_id}] pair");
    assert_eq!(
        got.blind_pair_required, exp.blind_pair_required,
        "[{case_id}] blind_pair_required"
    );
    assert_eq!(got.walls_applied, exp.walls_applied, "[{case_id}] walls_applied");
    assert_eq!(got.quota_mode, exp.quota_mode, "[{case_id}] quota_mode");
    assert_eq!(got.quota_status, exp.quota_status, "[{case_id}] quota_status");
    assert_eq!(
        got.provider_quota_status, exp.provider_quota_status,
        "[{case_id}] provider_quota_status"
    );
    assert_eq!(
        got.time_budget_min, exp.time_budget_min,
        "[{case_id}] time_budget_min"
    );
    assert_eq!(
        got.time_factor_applied, exp.time_factor_applied,
        "[{case_id}] time_factor_applied"
    );
    assert_eq!(got.area, exp.area, "[{case_id}] area");
    assert_eq!(got.role, exp.role, "[{case_id}] role");
    assert_eq!(got.difficulty, exp.difficulty, "[{case_id}] difficulty");
    assert_eq!(got.private, exp.private, "[{case_id}] private");
    assert!(!got.all_at_home, "[{case_id}] all_at_home");
    assert!(got.shadow_only, "[{case_id}] shadow_only must always be true");
}

#[test]
fn default_config_is_off_and_shadow_only() {
    let cfg = AgentPickerConfig::default();
    assert!(!cfg.enabled, "AgentPickerConfig::default().enabled must be false");
    assert!(
        cfg.shadow_only,
        "AgentPickerConfig::default().shadow_only must be true"
    );

    let picker_res = AgentPicker::default_shadow();
    assert!(picker_res.is_ok(), "default_shadow must load embedded policy");
    let Some(mut picker) = picker_res.ok() else {
        return;
    };

    let req = AgentPickRequest {
        area: "server".to_owned(),
        difficulty: "one_file".to_owned(),
        role: "build".to_owned(),
        allow_offline_policy: true,
        now_unix_s: 1_798_700_400,
        ..AgentPickRequest::default()
    };
    let mut metrics = AgentPickerShadowMetrics::default();
    assert!(
        picker.evaluate_shadow(&req, Some(&mut metrics)).is_none(),
        "disabled shadow picker must return None"
    );
    assert_eq!(metrics.picks_total, 0);

    picker.config.enabled = true;
    let out = picker.evaluate_shadow(&req, Some(&mut metrics));
    assert!(out.is_some());
    if let Some(decision) = out {
        assert!(decision.shadow_only);
        assert!(!decision.refused);
    }
    assert_eq!(metrics.picks_total, 1);
}

#[test]
fn embedded_policy_sha256_and_dynamic_loading_match_reference() {
    let sha = AgentPickerPolicy::sha256_hex(DEFAULT_AGENT_PICKER_POLICY_JSON);
    assert_eq!(sha, DEFAULT_AGENT_PICKER_POLICY_SHA256);

    let bundle_res: Result<ParityBundle, _> = serde_json::from_str(PARITY_FIXTURES_JSON);
    assert!(bundle_res.is_ok(), "parity fixture bundle must parse");
    if let Ok(bundle) = bundle_res {
        assert_eq!(bundle.schema_version, 1);
        assert_eq!(
            bundle.policy_sha256, sha,
            "embedded agent-picker-policy.json SHA-256 must match pick-agent policy.json verbatim"
        );
    }

    let dyn_res = AgentPickerPolicy::from_json_str(DEFAULT_AGENT_PICKER_POLICY_JSON);
    assert!(dyn_res.is_ok(), "dynamic from_json_str must succeed");
}

#[test]
fn zero_hardcoded_model_names_in_rust_source() {
    let lower = AGENT_PICKER_SOURCE.to_ascii_lowercase();
    let forbidden_model_tokens = [
        "qwen",
        "gguf",
        "q4_k_m",
        "gpt-",
        "gpt6",
        "claude-opus",
        "claude-sonnet",
        "gemini-4",
        "gemini-helium",
        "opus-5",
        "sonnet-5",
        "astra-6",
        "llama-",
        "deepseek",
        "mistral",
    ];
    for tok in forbidden_model_tokens {
        assert!(
            !lower.contains(tok),
            "hard-coded model name token '{tok}' must not appear in src/agent_picker.rs"
        );
    }
}

#[test]
fn golden_parity_100_percent_with_python_pick_agent_cli() {
    let Some(policy) = load_policy_or_fail() else {
        return;
    };
    let bundle_res: Result<ParityBundle, _> = serde_json::from_str(PARITY_FIXTURES_JSON);
    assert!(bundle_res.is_ok(), "parity fixture JSON must parse: {bundle_res:?}");
    let Some(bundle) = bundle_res.ok() else {
        return;
    };
    assert_eq!(bundle.case_count, bundle.cases.len());
    assert!(
        bundle.cases.len() >= 70,
        "expected comprehensive parity fixture suite, got {}",
        bundle.cases.len()
    );

    let mut matched = 0usize;
    for case in &bundle.cases {
        let req = build_request(&case.input);
        let got = pick_agent(&req, &policy);
        assert_matches_expected(&case.id, &got, &case.expected);
        matched += 1;
    }
    assert_eq!(matched, bundle.cases.len(), "must achieve 100% fixture parity");
}

#[test]
fn all_at_home_per_task_override_enforces_local_only_zero_cloud() {
    let Some(policy) = load_policy_or_fail() else {
        return;
    };
    let healthy_quota = QuotaInput::Readings(vec![
        QuotaReadingRecord {
            kind: Some("reading".to_owned()),
            provider: Some("antigravity".to_owned()),
            window: Some("7d".to_owned()),
            window_minutes: Some(10_080),
            scope: None,
            used_pct: Some(15.0),
            resets_at: Some("2027-01-04T07:00:00Z".to_owned()),
            observed_at: Some("2026-12-31T06:55:00Z".to_owned()),
            status: Some("ok".to_owned()),
            reason: None,
        },
        QuotaReadingRecord {
            kind: Some("reading".to_owned()),
            provider: Some("claude".to_owned()),
            window: Some("7d".to_owned()),
            window_minutes: Some(10_080),
            scope: None,
            used_pct: Some(20.0),
            resets_at: Some("2027-01-04T07:00:00Z".to_owned()),
            observed_at: Some("2026-12-31T06:55:00Z".to_owned()),
            status: Some("ok".to_owned()),
            reason: None,
        },
        QuotaReadingRecord {
            kind: Some("reading".to_owned()),
            provider: Some("codex".to_owned()),
            window: Some("7d".to_owned()),
            window_minutes: Some(10_080),
            scope: None,
            used_pct: Some(5.0),
            resets_at: Some("2027-01-07T07:00:00Z".to_owned()),
            observed_at: Some("2026-12-31T06:55:00Z".to_owned()),
            status: Some("ok".to_owned()),
            reason: None,
        },
    ]);

    // 1. Standard cloud-eligible task with all_at_home=true -> local only (zero cloud)
    let r_home = pick_agent(
        &AgentPickRequest {
            area: "server".to_owned(),
            difficulty: "hangs_together".to_owned(),
            role: "build".to_owned(),
            private: false,
            all_at_home: true,
            quota_readings: healthy_quota.clone(),
            time_budget_min: Some(2.0),
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(!r_home.refused);
    assert_eq!(r_home.chosen.as_deref(), Some("home"));
    assert_eq!(r_home.provider.as_deref(), Some("local"));
    assert!(r_home.second.is_none());
    assert!(r_home.third.is_none());
    assert!(!r_home.private);
    assert!(r_home.all_at_home);
    assert!(r_home.shadow_only);
    assert!(r_home.walls_applied.iter().any(|w| w == "all_at_home_only"));

    // 2. all_at_home=true blocks cloud owner_pick (fails closed)
    let r_cloud_pick = pick_agent(
        &AgentPickRequest {
            area: "server".to_owned(),
            difficulty: "one_file".to_owned(),
            role: "build".to_owned(),
            private: false,
            all_at_home: true,
            owner_pick: Some("neon".to_owned()),
            quota_readings: healthy_quota.clone(),
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(r_cloud_pick.refused);
    assert_eq!(
        r_cloud_pick.wall_violation.as_deref(),
        Some("all_at_home_wall")
    );
    assert!(r_cloud_pick.chosen.is_none());

    // 3. all_at_home=true allows local owner_pick
    let r_local_pick = pick_agent(
        &AgentPickRequest {
            area: "server".to_owned(),
            difficulty: "one_file".to_owned(),
            role: "build".to_owned(),
            private: false,
            all_at_home: true,
            owner_pick: Some("home".to_owned()),
            quota_readings: healthy_quota.clone(),
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(!r_local_pick.refused);
    assert_eq!(r_local_pick.chosen.as_deref(), Some("home"));
    assert_eq!(r_local_pick.provider.as_deref(), Some("local"));

    // 4. all_at_home=true + door_security/judge fails closed (<2 local reviewers)
    let r_door = pick_agent(
        &AgentPickRequest {
            area: "door_security".to_owned(),
            difficulty: "several".to_owned(),
            role: "judge".to_owned(),
            all_at_home: true,
            quota_readings: healthy_quota.clone(),
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(r_door.refused);
    assert_eq!(
        r_door.wall_violation.as_deref(),
        Some("door_security_insufficient_reviewers")
    );

    // 5. all_at_home=true + novie_model still refused
    let r_novie = pick_agent(
        &AgentPickRequest {
            area: "novie_model".to_owned(),
            all_at_home: true,
            quota_readings: healthy_quota,
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(r_novie.refused);
    assert_eq!(r_novie.wall_violation.as_deref(), Some("novie_model_wall"));
}

#[test]
fn structured_quota_readings_and_ledger_stats_api() {
    let Some(policy) = load_policy_or_fail() else {
        return;
    };
    let fresh_readings = QuotaInput::Readings(vec![
        QuotaReadingRecord {
            kind: Some("reading".to_owned()),
            provider: Some("antigravity".to_owned()),
            window: Some("5h".to_owned()),
            window_minutes: Some(300),
            scope: None,
            used_pct: Some(25.0),
            resets_at: Some("2026-12-31T10:00:00Z".to_owned()),
            observed_at: Some("2026-12-31T06:55:00Z".to_owned()),
            status: Some("ok".to_owned()),
            reason: None,
        },
        QuotaReadingRecord {
            kind: Some("reading".to_owned()),
            provider: Some("antigravity".to_owned()),
            window: Some("7d".to_owned()),
            window_minutes: Some(10_080),
            scope: None,
            used_pct: Some(30.0),
            resets_at: Some("2026-12-31T17:00:00Z".to_owned()),
            observed_at: Some("2026-12-31T06:55:00Z".to_owned()),
            status: Some("ok".to_owned()),
            reason: None,
        },
    ]);

    // 2 consecutive failures -> escalate helium -> neon
    let mut esc_map = BTreeMap::new();
    esc_map.insert(
        "helium".to_owned(),
        AgentPerfStats {
            total: 2,
            first_passes: 0,
            failures: 2,
            send_backs: 3,
            consecutive_failures: 2,
            consecutive_first_passes: 0,
        },
    );
    let r_esc = pick_agent(
        &AgentPickRequest {
            area: "server".to_owned(),
            difficulty: "one_file".to_owned(),
            role: "build".to_owned(),
            quota_readings: fresh_readings.clone(),
            ledger_stats: LedgerInput::Stats(LedgerStats {
                per_agent: esc_map,
                area_completed_count: 2,
            }),
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(!r_esc.refused);
    assert_eq!(r_esc.chosen.as_deref(), Some("neon"));
    assert!(r_esc.reason.contains("escalated from helium to neon"));

    // 3 consecutive first-try passes -> step down neon -> helium
    let mut step_map = BTreeMap::new();
    step_map.insert(
        "neon".to_owned(),
        AgentPerfStats {
            total: 3,
            first_passes: 3,
            failures: 0,
            send_backs: 0,
            consecutive_failures: 0,
            consecutive_first_passes: 3,
        },
    );
    let r_step = pick_agent(
        &AgentPickRequest {
            area: "server".to_owned(),
            difficulty: "hangs_together".to_owned(),
            role: "build".to_owned(),
            quota_readings: fresh_readings,
            ledger_stats: LedgerInput::Stats(LedgerStats {
                per_agent: step_map,
                area_completed_count: 3,
            }),
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(!r_step.refused);
    assert_eq!(r_step.chosen.as_deref(), Some("helium"));
    assert!(r_step.reason.contains("stepped down from neon to helium"));
}

#[test]
fn determinism_identical_inputs_yield_identical_decisions() {
    let Some(policy) = load_policy_or_fail() else {
        return;
    };
    let req = AgentPickRequest {
        area: "server".to_owned(),
        difficulty: "several".to_owned(),
        role: "build".to_owned(),
        allow_offline_policy: true,
        now_unix_s: 1_798_700_400,
        ..AgentPickRequest::default()
    };
    let first = pick_agent(&req, &policy);
    for _ in 0..25 {
        assert_eq!(pick_agent(&req, &policy), first);
    }
}

#[test]
fn telemetry_row_and_shadow_metrics_never_leak_raw_text_or_paths() {
    let Some(policy) = load_policy_or_fail() else {
        return;
    };
    let canary_path = "/var/lib/noevia-diary/entries/SECRET_CANARY_DIARY_WORDS_999.md";
    let canary_area = "PRIVATE_CHAT_LEAK_CANARY_777";
    let canary_exclude = "SECRET_EXCLUDE_CANARY_555";

    let mut metrics = AgentPickerShadowMetrics::default();

    let d1 = pick_agent(
        &AgentPickRequest {
            area: "diary_code".to_owned(),
            difficulty: "one_file".to_owned(),
            role: "build".to_owned(),
            files: vec![canary_path.to_owned()],
            allow_offline_policy: true,
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert_eq!(d1.chosen.as_deref(), Some("home"));
    assert!(d1.private);
    metrics.record(&d1);

    let d2 = pick_agent(
        &AgentPickRequest {
            area: canary_area.to_owned(),
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(d2.refused);
    metrics.record(&d2);

    let d3 = pick_agent(
        &AgentPickRequest {
            area: "server".to_owned(),
            exclude: vec![canary_exclude.to_owned()],
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(d3.refused);
    metrics.record(&d3);

    for d in [&d1, &d2, &d3] {
        let d_json = serde_json::to_string(d).unwrap_or_default();
        let row_json = serde_json::to_string(&d.to_telemetry_row(1_798_700_400)).unwrap_or_default();
        for payload in [&d_json, &row_json] {
            assert!(!payload.contains("SECRET_CANARY_DIARY_WORDS_999"));
            assert!(!payload.contains("noevia-diary"));
            assert!(!payload.contains(canary_area));
            assert!(!payload.contains(canary_exclude));
        }
    }

    let metrics_json = serde_json::to_string(&metrics).unwrap_or_default();
    assert_eq!(metrics.picks_total, 3);
    assert_eq!(metrics.refused_total, 2);
    assert_eq!(metrics.local_only_wall_total, 1);
    assert!(!metrics_json.contains("SECRET_CANARY"));
    assert!(!metrics_json.contains(canary_area));
    assert!(!metrics_json.contains(canary_exclude));
}

#[test]
fn invalid_policy_and_malformed_regex_fail_closed() {
    assert!(matches!(
        AgentPickerPolicy::from_json_str("{not json"),
        Err(AgentPickerError::Json(_))
    ));
    assert!(matches!(
        AgentPickerPolicy::from_json_str(
            r#"{"thresholds":{},"valid_areas":[],"valid_roles":[],"valid_difficulties":[],"agents":{},"table":{}}"#
        ),
        Err(AgentPickerError::InvalidPolicy(_))
    ));
    let bad_regex_policy = DEFAULT_AGENT_PICKER_POLICY_JSON.replace(
        r#"(?:^|/)models\\.ini$"#,
        r#"(?:unclosed["#,
    );
    assert!(matches!(
        AgentPickerPolicy::from_json_str(&bad_regex_policy),
        Err(AgentPickerError::InvalidPattern { .. })
    ));
}
