use autorouter::agent_picker::{
    pick_agent, AgentPerfStats, AgentPickDecision, AgentPickRequest, AgentPicker,
    AgentPickerConfig, AgentPickerError, AgentPickerPolicy, AgentPickerShadowMetrics, LedgerInput,
    LedgerStats, PolicyCellEntry, QuotaInput, QuotaReadingRecord, DEFAULT_AGENT_PICKER_POLICY_JSON,
    DEFAULT_AGENT_PICKER_POLICY_SHA256,
};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

const PARITY_FIXTURES_JSON: &str = include_str!("fixtures/agent_picker_parity.json");
const AGENT_PICKER_SOURCE: &str = include_str!("../src/agent_picker.rs");
const AGENT_PICKER_TESTS_SOURCE: &str = include_str!("agent_picker_tests.rs");

/// Fixture IDs whose `blind_pair_required` expectation (`false`) in the pre-ruling Python
/// fixture bundle was superseded by the 2026-12-31 04:09 AM ET Coordinator ruling requiring
/// `blind_pair_required: true` universally for all `door_security` `judge` reviews (pending
/// `H03` regeneration of `agent_picker_parity.json`). All other fields on these fixtures
/// must still match 100% verbatim.
const SUPERSEDED_DOOR_SECURITY_BLIND_PAIR_FIXTURES: [&str; 3] = [
    "wall_door_security_dual_claude_ok",
    "wall_door_security_builder_neon_excluded",
    "quota_claude_5h_present_88_allows_opus_door",
];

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

fn policy_local_agent(policy: &AgentPickerPolicy) -> Option<(String, String)> {
    policy
        .agents
        .iter()
        .find(|(_, info)| info.is_local)
        .map(|(ag, info)| (ag.clone(), info.provider.clone()))
}

fn policy_cloud_providers(policy: &AgentPickerPolicy) -> Vec<String> {
    policy
        .agents
        .values()
        .filter(|info| !info.is_local)
        .map(|info| info.provider.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn make_reading(
    provider: &str,
    window: &str,
    window_minutes: i64,
    used_pct: f64,
    observed_at: &str,
    resets_at: &str,
) -> QuotaReadingRecord {
    QuotaReadingRecord {
        kind: Some("reading".to_owned()),
        provider: Some(provider.to_owned()),
        window: Some(window.to_owned()),
        window_minutes: Some(window_minutes),
        scope: None,
        used_pct: Some(used_pct),
        resets_at: Some(resets_at.to_owned()),
        observed_at: Some(observed_at.to_owned()),
        status: Some("ok".to_owned()),
        reason: None,
    }
}

fn healthy_cloud_quota(policy: &AgentPickerPolicy) -> QuotaInput {
    let mut recs = Vec::new();
    for prov in policy_cloud_providers(policy) {
        recs.push(make_reading(
            &prov,
            "5h",
            300,
            15.0,
            "2026-12-31T06:55:00Z",
            "2026-12-31T10:00:00Z",
        ));
        recs.push(make_reading(
            &prov,
            "7d",
            10_080,
            20.0,
            "2026-12-31T06:55:00Z",
            "2027-01-04T07:00:00Z",
        ));
    }
    QuotaInput::Readings(recs)
}

fn table_cell<'a>(
    policy: &'a AgentPickerPolicy,
    area: &str,
    role: &str,
    difficulty: &str,
) -> &'a [PolicyCellEntry] {
    policy
        .table
        .get(area)
        .and_then(|by_role| by_role.get(role))
        .and_then(|by_diff| by_diff.get(difficulty))
        .map_or(&[], Vec::as_slice)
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
    if SUPERSEDED_DOOR_SECURITY_BLIND_PAIR_FIXTURES.contains(&case_id) {
        assert!(
            got.blind_pair_required,
            "[{case_id}] Coordinator 04:09 AM ET ruling requires universal blind_pair_required=true on door_security judge"
        );
    } else {
        assert_eq!(
            got.blind_pair_required, exp.blind_pair_required,
            "[{case_id}] blind_pair_required"
        );
    }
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
fn zero_hardcoded_model_names_in_rust_source_and_tests() {
    let Some(policy) = load_policy_or_fail() else {
        return;
    };

    // Dynamically derive forbidden model tokens and quoted agent literals from the loaded
    // JSON policy so zero model or agent names are hard-coded in Rust source OR tests.
    let mut forbidden_model_tokens: BTreeSet<String> = BTreeSet::new();
    for info in policy.agents.values() {
        let model_lc = info.t3_model.to_ascii_lowercase();
        forbidden_model_tokens.insert(model_lc.clone());
        if let Some(tail) = model_lc.rsplit(':').next() {
            if !tail.is_empty() {
                forbidden_model_tokens.insert(tail.to_owned());
                if let Some(prefix) = tail.split('-').next() {
                    if prefix.len() >= 4 && prefix.chars().any(|c| c.is_ascii_digit()) {
                        forbidden_model_tokens.insert(prefix.to_owned());
                    }
                }
                if let Some(suffix) = tail.rsplit('-').next() {
                    if suffix.len() >= 5 && suffix.contains('_') {
                        forbidden_model_tokens.insert(suffix.to_owned());
                    }
                }
            }
        }
    }
    for alias in policy.agent_aliases.keys() {
        let alias_lc = alias.to_ascii_lowercase();
        if alias_lc.len() >= 4
            && alias_lc
                .chars()
                .any(|c| c == '-' || c == '_' || c == '.' || c.is_ascii_digit())
        {
            forbidden_model_tokens.insert(alias_lc);
        }
    }
    assert!(
        forbidden_model_tokens.len() >= 15,
        "expected policy-derived forbidden model token set, got {}",
        forbidden_model_tokens.len()
    );

    let quoted_agent_literals: Vec<String> = policy
        .agents
        .keys()
        .map(|ag| format!("\"{}\"", ag.to_ascii_lowercase()))
        .collect();

    for (label, source) in [
        ("src/agent_picker.rs", AGENT_PICKER_SOURCE),
        ("tests/agent_picker_tests.rs", AGENT_PICKER_TESTS_SOURCE),
    ] {
        let lower = source.to_ascii_lowercase();
        for tok in &forbidden_model_tokens {
            assert!(
                !lower.contains(tok.as_str()),
                "hard-coded model token '{tok}' must not appear in {label}"
            );
        }
        for quoted_ag in &quoted_agent_literals {
            assert!(
                !lower.contains(quoted_ag.as_str()),
                "hard-coded agent literal {quoted_ag} must not appear in {label}"
            );
        }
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
    let mut superseded_seen = 0usize;
    for case in &bundle.cases {
        let req = build_request(&case.input);
        let got = pick_agent(&req, &policy);
        assert_matches_expected(&case.id, &got, &case.expected);
        if SUPERSEDED_DOOR_SECURITY_BLIND_PAIR_FIXTURES.contains(&case.id.as_str()) {
            superseded_seen += 1;
        }
        matched += 1;
    }
    assert_eq!(matched, bundle.cases.len(), "must achieve 100% fixture parity");
    assert_eq!(
        superseded_seen,
        SUPERSEDED_DOOR_SECURITY_BLIND_PAIR_FIXTURES.len(),
        "all explicitly superseded fixture IDs must exist in bundle"
    );
}

#[test]
fn all_at_home_per_task_override_enforces_local_only_zero_cloud() {
    let Some(policy) = load_policy_or_fail() else {
        return;
    };
    let local_opt = policy_local_agent(&policy);
    assert!(local_opt.is_some(), "policy must define a local agent");
    let Some((local_agent, local_provider)) = local_opt else {
        return;
    };
    let cloud_opt = policy
        .agents
        .iter()
        .find(|(_, info)| !info.is_local && !info.scarce)
        .map(|(ag, _)| ag.clone());
    assert!(cloud_opt.is_some(), "policy must define a non-scarce cloud agent");
    let Some(cloud_agent) = cloud_opt else {
        return;
    };
    let healthy_quota = healthy_cloud_quota(&policy);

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
    assert_eq!(r_home.chosen.as_deref(), Some(local_agent.as_str()));
    assert_eq!(r_home.provider.as_deref(), Some(local_provider.as_str()));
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
            owner_pick: Some(cloud_agent),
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
            owner_pick: Some(local_agent.clone()),
            quota_readings: healthy_quota.clone(),
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(!r_local_pick.refused);
    assert_eq!(r_local_pick.chosen.as_deref(), Some(local_agent.as_str()));
    assert_eq!(
        r_local_pick.provider.as_deref(),
        Some(local_provider.as_str())
    );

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
    let one_file_cell = table_cell(&policy, "server", "build", "one_file");
    let hard_cell = table_cell(&policy, "server", "build", "hangs_together");
    let entries_opt = (
        one_file_cell.first(),
        one_file_cell.get(1),
        hard_cell.first(),
    );
    assert!(
        entries_opt.0.is_some() && entries_opt.1.is_some() && entries_opt.2.is_some(),
        "expected server/build cells in policy table"
    );
    let (Some(fast_entry), Some(strong_entry), Some(hard_top)) = entries_opt else {
        return;
    };
    let fast_agent = fast_entry.agent.clone();
    let strong_agent = strong_entry.agent.clone();
    let hard_top_agent = hard_top.agent.clone();
    let pool_prov_opt = policy.agents.get(&fast_agent).map(|a| a.provider.clone());
    assert!(pool_prov_opt.is_some(), "fast agent must exist in policy.agents");
    let Some(pool_provider) = pool_prov_opt else {
        return;
    };

    let fresh_readings = QuotaInput::Readings(vec![
        make_reading(
            &pool_provider,
            "5h",
            300,
            25.0,
            "2026-12-31T06:55:00Z",
            "2026-12-31T10:00:00Z",
        ),
        make_reading(
            &pool_provider,
            "7d",
            10_080,
            30.0,
            "2026-12-31T06:55:00Z",
            "2026-12-31T17:00:00Z",
        ),
    ]);

    // 2 consecutive failures -> escalate baseline to next stronger model
    let mut esc_map = BTreeMap::new();
    esc_map.insert(
        fast_agent.clone(),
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
    assert_eq!(r_esc.chosen.as_deref(), Some(strong_agent.as_str()));
    assert!(
        r_esc
            .reason
            .contains(&format!("escalated from {fast_agent} to {strong_agent}"))
    );

    // 3 consecutive first-try passes -> step down stronger model to faster/cheaper model
    let mut step_map = BTreeMap::new();
    step_map.insert(
        hard_top_agent.clone(),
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
    assert_eq!(r_step.chosen.as_deref(), Some(fast_agent.as_str()));
    assert!(
        r_step
            .reason
            .contains(&format!("stepped down from {hard_top_agent} to {fast_agent}"))
    );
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
    let local_opt = policy_local_agent(&policy);
    assert!(local_opt.is_some(), "policy must define a local agent");
    let Some((local_agent, _)) = local_opt else {
        return;
    };
    let canary_path = "/var/lib/noevia-diary/entries/SECRET_CANARY_DIARY_WORDS_999.md";
    let canary_area = "PRIVATE_CHAT_LEAK_CANARY_777";
    let canary_role = "SECRET_ROLE_CANARY_888";
    let canary_diff = "SECRET_DIFF_CANARY_666";
    let canary_exclude = "SECRET_EXCLUDE_CANARY_555";
    let canary_builder = "SECRET_BUILDER_CANARY_444";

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
    assert_eq!(d1.chosen.as_deref(), Some(local_agent.as_str()));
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

    // Early Novie-model area refusal with unvalidated role & difficulty must sanitize
    // BEFORE constructing decision or telemetry row (zero raw/lowercased canary leaks).
    let d4 = pick_agent(
        &AgentPickRequest {
            area: "novie_model".to_owned(),
            role: canary_role.to_owned(),
            difficulty: canary_diff.to_owned(),
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(d4.refused);
    assert_eq!(d4.wall_violation.as_deref(), Some("novie_model_wall"));
    assert_eq!(d4.area, "novie_model");
    assert_eq!(d4.role, "<invalid>");
    assert_eq!(d4.difficulty, "<invalid>");
    metrics.record(&d4);

    // Early Novie-model path refusal with unvalidated area, role, difficulty, builder.
    let d5 = pick_agent(
        &AgentPickRequest {
            area: canary_area.to_owned(),
            role: canary_role.to_owned(),
            difficulty: canary_diff.to_owned(),
            builder: Some(canary_builder.to_owned()),
            files: vec!["deploy/models.ini".to_owned()],
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(d5.refused);
    assert_eq!(d5.wall_violation.as_deref(), Some("novie_model_wall"));
    assert_eq!(d5.area, "<invalid>");
    assert_eq!(d5.role, "<invalid>");
    assert_eq!(d5.difficulty, "<invalid>");
    metrics.record(&d5);

    let all_canaries = [
        "SECRET_CANARY_DIARY_WORDS_999",
        "noevia-diary",
        "models.ini",
        canary_area,
        canary_role,
        canary_diff,
        canary_exclude,
        canary_builder,
    ];

    for d in [&d1, &d2, &d3, &d4, &d5] {
        let d_json = serde_json::to_string(d).unwrap_or_default();
        let row_json = serde_json::to_string(&d.to_telemetry_row(1_798_700_400)).unwrap_or_default();
        for payload in [&d_json, &row_json] {
            let payload_lc = payload.to_ascii_lowercase();
            for canary in all_canaries {
                assert!(
                    !payload.contains(canary),
                    "original-case canary '{canary}' leaked into payload: {payload}"
                );
                assert!(
                    !payload_lc.contains(&canary.to_ascii_lowercase()),
                    "lowercased canary '{canary}' leaked into payload: {payload}"
                );
            }
        }
    }

    let metrics_json = serde_json::to_string(&metrics).unwrap_or_default();
    let metrics_lc = metrics_json.to_ascii_lowercase();
    assert_eq!(metrics.picks_total, 5);
    assert_eq!(metrics.refused_total, 4);
    assert_eq!(metrics.local_only_wall_total, 1);
    for canary in all_canaries {
        assert!(!metrics_json.contains(canary));
        assert!(!metrics_lc.contains(&canary.to_ascii_lowercase()));
    }
}

#[test]
fn dynamic_policy_validation_and_duplicate_candidate_defense() {
    // Malformed JSON and empty structure fail closed.
    assert!(matches!(
        AgentPickerPolicy::from_json_str("{not json"),
        Err(AgentPickerError::Json(_))
    ));
    assert!(matches!(
        AgentPickerPolicy::from_json_str(
            r#"{"schema_version":1,"thresholds":{},"valid_areas":[],"valid_roles":[],"valid_difficulties":[],"agents":{},"table":{}}"#
        ),
        Err(AgentPickerError::InvalidPolicy(_))
    ));

    let base_val_res: Result<serde_json::Value, _> =
        serde_json::from_str(DEFAULT_AGENT_PICKER_POLICY_JSON);
    assert!(base_val_res.is_ok(), "embedded policy must parse as Value");
    let Some(base_val) = base_val_res.ok() else {
        return;
    };

    // 1. Unsupported schema_version (2) and missing schema_version fail closed.
    let mut bad_ver = base_val.clone();
    if let Some(obj) = bad_ver.as_object_mut() {
        obj.insert("schema_version".to_owned(), serde_json::json!(2));
    }
    let bad_ver_json = serde_json::to_string(&bad_ver).unwrap_or_default();
    assert!(matches!(
        AgentPickerPolicy::from_json_str(&bad_ver_json),
        Err(AgentPickerError::InvalidPolicy(_))
    ));

    let mut missing_ver = base_val.clone();
    if let Some(obj) = missing_ver.as_object_mut() {
        obj.remove("schema_version");
    }
    let missing_ver_json = serde_json::to_string(&missing_ver).unwrap_or_default();
    assert!(matches!(
        AgentPickerPolicy::from_json_str(&missing_ver_json),
        Err(AgentPickerError::InvalidPolicy(_))
    ));

    // 2. Missing or empty private_path_patterns / novie_model_path_patterns fail closed.
    for field in ["private_path_patterns", "novie_model_path_patterns"] {
        let mut removed = base_val.clone();
        if let Some(obj) = removed.as_object_mut() {
            obj.remove(field);
        }
        let removed_json = serde_json::to_string(&removed).unwrap_or_default();
        assert!(
            matches!(
                AgentPickerPolicy::from_json_str(&removed_json),
                Err(AgentPickerError::InvalidPolicy(_))
            ),
            "missing {field} must fail closed"
        );

        let mut emptied = base_val.clone();
        if let Some(obj) = emptied.as_object_mut() {
            obj.insert(field.to_owned(), serde_json::json!([]));
        }
        let emptied_json = serde_json::to_string(&emptied).unwrap_or_default();
        assert!(
            matches!(
                AgentPickerPolicy::from_json_str(&emptied_json),
                Err(AgentPickerError::InvalidPolicy(_))
            ),
            "empty {field} must fail closed"
        );
    }

    // 3. Duplicate candidate agent inside a table cell fails closed at load time.
    let mut dup_policy = base_val.clone();
    if let Some(cell) = dup_policy
        .pointer_mut("/table/door_security/judge/one_file")
        .and_then(serde_json::Value::as_array_mut)
    {
        if let Some(first_entry) = cell.first().cloned() {
            cell.push(first_entry);
        }
    }
    let dup_json = serde_json::to_string(&dup_policy).unwrap_or_default();
    assert!(matches!(
        AgentPickerPolicy::from_json_str(&dup_json),
        Err(AgentPickerError::InvalidPolicy(_))
    ));

    // 4. Unknown candidate agent inside a table cell fails closed at load time.
    let mut unk_policy = base_val;
    if let Some(cell) = unk_policy
        .pointer_mut("/table/server/build/one_file")
        .and_then(serde_json::Value::as_array_mut)
    {
        cell.push(serde_json::json!({"agent": "phantom_agent", "thinking": "high"}));
    }
    let unk_json = serde_json::to_string(&unk_policy).unwrap_or_default();
    assert!(matches!(
        AgentPickerPolicy::from_json_str(&unk_json),
        Err(AgentPickerError::InvalidPolicy(_))
    ));

    // 5. Defensive runtime pair invariant: even if a policy table is mutated in memory to
    // contain duplicate candidates `[first, first]`, door_security/judge must NEVER emit a
    // same-agent pair (pair.0 == pair.1).
    let Some(mut mutated) = load_policy_or_fail() else {
        return;
    };
    let sole_opt = table_cell(&mutated, "door_security", "judge", "one_file")
        .first()
        .map(|e| e.agent.clone());
    assert!(sole_opt.is_some(), "door_security/judge/one_file must be non-empty");
    let Some(sole_reviewer) = sole_opt else {
        return;
    };
    if let Some(cell) = mutated
        .table
        .get_mut("door_security")
        .and_then(|r| r.get_mut("judge"))
        .and_then(|d| d.get_mut("one_file"))
    {
        *cell = vec![
            PolicyCellEntry {
                agent: sole_reviewer.clone(),
                thinking: "high".to_owned(),
            },
            PolicyCellEntry {
                agent: sole_reviewer.clone(),
                thinking: "high".to_owned(),
            },
        ];
    }
    let other_agents: Vec<String> = mutated
        .agents
        .keys()
        .filter(|ag| ag.as_str() != sole_reviewer.as_str())
        .cloned()
        .collect();
    let d_dup = pick_agent(
        &AgentPickRequest {
            area: "door_security".to_owned(),
            role: "judge".to_owned(),
            difficulty: "one_file".to_owned(),
            exclude: other_agents,
            quota_readings: healthy_cloud_quota(&mutated),
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &mutated,
    );
    assert!(d_dup.refused, "duplicate-only cell must refuse instead of same-agent pair");
    assert_eq!(
        d_dup.wall_violation.as_deref(),
        Some("door_security_insufficient_reviewers")
    );
    assert!(d_dup.pair.is_none());
}

#[test]
fn regex_hardening_dot_segment_normalization_and_unicode_case() {
    let Some(policy) = load_policy_or_fail() else {
        return;
    };
    let local_opt = policy_local_agent(&policy);
    assert!(local_opt.is_some(), "policy must define a local agent");
    let Some((local_agent, _)) = local_opt else {
        return;
    };

    // 1. Dot-segment & backslash traversal attempts must NOT bypass private_path_patterns.
    for private_traversal in [
        "safe/../var/lib/noevia-diary/x",
        "/safe/../var/lib/noevia-diary/x",
        "foo/./home/novie/notes",
        "a\\b\\..\\..\\var\\lib\\noevia-diary\\entry.md",
        "var/lib/noevia-diary/../public.txt",
        "CAFÉ/../HOME/NOVIE/Notes",
    ] {
        let d = pick_agent(
            &AgentPickRequest {
                area: "server".to_owned(),
                role: "build".to_owned(),
                difficulty: "one_file".to_owned(),
                files: vec![private_traversal.to_owned()],
                quota_readings: healthy_cloud_quota(&policy),
                now_unix_s: 1_798_700_400,
                ..AgentPickRequest::default()
            },
            &policy,
        );
        assert!(
            !d.refused && d.private && d.chosen.as_deref() == Some(local_agent.as_str()),
            "traversal path '{private_traversal}' must trigger private home-only wall: {d:?}"
        );
    }

    // 2. Dot-segment traversal attempts must NOT bypass novie_model_path_patterns.
    for novie_traversal in [
        "safe/../models.ini",
        "foo/./models.ini",
        "models.ini/.",
        "foo/./novie/bar/../own_model.json",
    ] {
        let d = pick_agent(
            &AgentPickRequest {
                area: "server".to_owned(),
                role: "build".to_owned(),
                difficulty: "one_file".to_owned(),
                files: vec![novie_traversal.to_owned()],
                quota_readings: healthy_cloud_quota(&policy),
                now_unix_s: 1_798_700_400,
                ..AgentPickRequest::default()
            },
            &policy,
        );
        assert!(
            d.refused && d.wall_violation.as_deref() == Some("novie_model_wall"),
            "traversal path '{novie_traversal}' must trigger novie_model_wall: {d:?}"
        );
    }

    // 3. Invalid regexes, unknown escapes, deep nesting, and excessive quantifiers fail at load.
    let base_val_res: Result<serde_json::Value, _> =
        serde_json::from_str(DEFAULT_AGENT_PICKER_POLICY_JSON);
    assert!(base_val_res.is_ok());
    let Some(base_val) = base_val_res.ok() else {
        return;
    };

    let deep_nest = format!("{}a{}", "(".repeat(40), ")".repeat(40));
    let state_blowup = "((a{20}){20}){20}".to_owned();
    let bad_patterns = [
        "(?:unclosed[".to_owned(),
        r"(?:^|/)\x41secret".to_owned(),
        r"\bsecret\b".to_owned(),
        r"\qsecret".to_owned(),
        r"[\x]".to_owned(),
        deep_nest,
        "a{9999}".to_owned(),
        "a{1,9999}".to_owned(),
        state_blowup,
    ];
    for pat in bad_patterns {
        let mut custom = base_val.clone();
        if let Some(obj) = custom.as_object_mut() {
            obj.insert("private_path_patterns".to_owned(), serde_json::json!([pat]));
        }
        let custom_json = serde_json::to_string(&custom).unwrap_or_default();
        assert!(
            matches!(
                AgentPickerPolicy::from_json_str(&custom_json),
                Err(AgentPickerError::InvalidPattern { .. })
            ),
            "pattern '{pat}' must be rejected as InvalidPattern"
        );
    }

    // 4. Unicode case-insensitive regex matching on non-ASCII policy patterns.
    let mut unicode_val = base_val;
    if let Some(obj) = unicode_val.as_object_mut() {
        obj.insert(
            "private_path_patterns".to_owned(),
            serde_json::json!(["(?:^|/)privé/über(?:/|$)"]),
        );
    }
    let unicode_json = serde_json::to_string(&unicode_val).unwrap_or_default();
    let unicode_pol_res = AgentPickerPolicy::from_json_str(&unicode_json);
    assert!(unicode_pol_res.is_ok(), "Unicode pattern must compile cleanly");
    if let Ok(unicode_pol) = unicode_pol_res {
        let d_uni = pick_agent(
            &AgentPickRequest {
                area: "server".to_owned(),
                role: "build".to_owned(),
                difficulty: "one_file".to_owned(),
                files: vec!["docs/PRIVÉ/ÜBER/note.md".to_owned()],
                quota_readings: healthy_cloud_quota(&unicode_pol),
                now_unix_s: 1_798_700_400,
                ..AgentPickRequest::default()
            },
            &unicode_pol,
        );
        assert!(d_uni.private);
        assert_eq!(d_uni.chosen.as_deref(), Some(local_agent.as_str()));
    }
}

#[test]
fn instance_only_agent_identifiers_fail_closed() {
    let Some(policy) = load_policy_or_fail() else {
        return;
    };
    let quota = healthy_cloud_quota(&policy);

    for bad_token in ["#1", "#", "  #2  "] {
        let d_builder = pick_agent(
            &AgentPickRequest {
                area: "server".to_owned(),
                role: "judge".to_owned(),
                difficulty: "one_file".to_owned(),
                builder: Some(bad_token.to_owned()),
                quota_readings: quota.clone(),
                now_unix_s: 1_798_700_400,
                ..AgentPickRequest::default()
            },
            &policy,
        );
        assert!(d_builder.refused);
        assert_eq!(
            d_builder.wall_violation.as_deref(),
            Some("invalid_builder"),
            "builder='{bad_token}' must fail closed"
        );

        let d_exclude = pick_agent(
            &AgentPickRequest {
                area: "server".to_owned(),
                role: "build".to_owned(),
                difficulty: "one_file".to_owned(),
                exclude: vec![bad_token.to_owned()],
                quota_readings: quota.clone(),
                now_unix_s: 1_798_700_400,
                ..AgentPickRequest::default()
            },
            &policy,
        );
        assert!(d_exclude.refused);
        assert_eq!(
            d_exclude.wall_violation.as_deref(),
            Some("invalid_exclude"),
            "exclude=['{bad_token}'] must fail closed"
        );

        let d_owner = pick_agent(
            &AgentPickRequest {
                area: "server".to_owned(),
                role: "build".to_owned(),
                difficulty: "one_file".to_owned(),
                owner_pick: Some(bad_token.to_owned()),
                quota_readings: quota.clone(),
                now_unix_s: 1_798_700_400,
                ..AgentPickRequest::default()
            },
            &policy,
        );
        assert!(d_owner.refused);
        assert_eq!(
            d_owner.wall_violation.as_deref(),
            Some("invalid_owner_pick"),
            "owner_pick='{bad_token}' must fail closed"
        );
    }
}

#[test]
fn rounding_boundary_matches_python_bankers_rounding_at_reserve_threshold() {
    let Some(policy) = load_policy_or_fail() else {
        return;
    };
    let reserved_ag_opt = table_cell(&policy, "door_security", "judge", "one_file")
        .first()
        .map(|e| e.agent.clone());
    assert!(
        reserved_ag_opt.is_some(),
        "expected reserved agent in door_security/judge/one_file"
    );
    let Some(reserved_agent) = reserved_ag_opt else {
        return;
    };
    let reserved_prov_opt = policy.agents.get(&reserved_agent).map(|a| a.provider.clone());
    assert!(reserved_prov_opt.is_some(), "reserved agent must exist");
    let Some(reserved_provider) = reserved_prov_opt else {
        return;
    };
    let specialist_opt = policy
        .agents
        .iter()
        .find(|(_, info)| !info.is_local && info.scarce && info.provider != reserved_provider)
        .map(|(ag, info)| (ag.clone(), info.provider.clone()));
    assert!(
        specialist_opt.is_some(),
        "policy must define a non-reserved scarce specialist agent"
    );
    let Some((specialist_agent, specialist_provider)) = specialist_opt else {
        return;
    };
    let pool_prov_opt = policy
        .agents
        .values()
        .find(|info| !info.is_local && !info.scarce)
        .map(|info| info.provider.clone());
    assert!(pool_prov_opt.is_some(), "policy must define a primary pool provider");
    let Some(pool_provider) = pool_prov_opt else {
        return;
    };

    // Python round(75.00005, 4) == 75.0001 (> 75.0 reserve threshold -> NOT under reserve)
    // because binary64 75.00005 is 75.0000500000000016598...; naive (x * 10000).round_ties_even()
    // double-rounded to 75.0 and diverged from Python.
    let quota_over = QuotaInput::Readings(vec![
        make_reading(
            &pool_provider,
            "7d",
            10_080,
            20.0,
            "2026-12-31T06:55:00Z",
            "2027-01-04T07:00:00Z",
        ),
        make_reading(
            &reserved_provider,
            "7d",
            10_080,
            96.0,
            "2026-12-31T06:55:00Z",
            "2027-01-04T07:00:00Z",
        ),
        make_reading(
            &specialist_provider,
            "7d",
            10_080,
            75.00005,
            "2026-12-31T06:55:00Z",
            "2027-01-04T07:00:00Z",
        ),
    ]);
    let d_over = pick_agent(
        &AgentPickRequest {
            area: "ui_look".to_owned(),
            role: "build".to_owned(),
            difficulty: "several".to_owned(),
            quota_readings: quota_over,
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(!d_over.refused);
    assert_ne!(
        d_over.chosen.as_deref(),
        Some(specialist_agent.as_str()),
        "75.00005 rounds to 75.0001 (>75.0) like Python; specialist must NOT promote over reserve"
    );

    // At 75.00004 (rounds to 75.0 <= 75.0), specialist IS under reserve and promotes.
    let quota_under = QuotaInput::Readings(vec![
        make_reading(
            &pool_provider,
            "7d",
            10_080,
            20.0,
            "2026-12-31T06:55:00Z",
            "2027-01-04T07:00:00Z",
        ),
        make_reading(
            &reserved_provider,
            "7d",
            10_080,
            96.0,
            "2026-12-31T06:55:00Z",
            "2027-01-04T07:00:00Z",
        ),
        make_reading(
            &specialist_provider,
            "7d",
            10_080,
            75.00004,
            "2026-12-31T06:55:00Z",
            "2027-01-04T07:00:00Z",
        ),
    ]);
    let d_under = pick_agent(
        &AgentPickRequest {
            area: "ui_look".to_owned(),
            role: "build".to_owned(),
            difficulty: "several".to_owned(),
            quota_readings: quota_under,
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(!d_under.refused);
    assert_eq!(
        d_under.chosen.as_deref(),
        Some(specialist_agent.as_str()),
        "75.00004 rounds to 75.0 (<=75.0); specialist should promote under reserve"
    );

    // Similarly, Python round(80.00005, 4) == 80.0001 (> 80.0 5h throttle threshold).
    let quota_5h_over = QuotaInput::Readings(vec![
        make_reading(
            &pool_provider,
            "5h",
            300,
            80.00005,
            "2026-12-31T06:55:00Z",
            "2026-12-31T10:00:00Z",
        ),
        make_reading(
            &pool_provider,
            "7d",
            10_080,
            30.0,
            "2026-12-31T06:55:00Z",
            "2027-01-04T07:00:00Z",
        ),
    ]);
    let d_throttle = pick_agent(
        &AgentPickRequest {
            area: "reading".to_owned(),
            role: "build".to_owned(),
            difficulty: "one_file".to_owned(),
            quota_readings: quota_5h_over,
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(!d_throttle.refused);
    assert!(
        d_throttle.reason.contains("5h pacing"),
        "80.00005 rounds to 80.0001 (>80.0) and must trigger 5h pacing: {}",
        d_throttle.reason
    );
}

#[test]
fn cloud_owner_pick_fails_closed_on_missing_stale_or_exhausted_quota() {
    let Some(policy) = load_policy_or_fail() else {
        return;
    };
    let local_opt = policy_local_agent(&policy);
    assert!(local_opt.is_some(), "policy must define a local agent");
    let Some((local_agent, _)) = local_opt else {
        return;
    };
    let cloud_opt = policy
        .agents
        .iter()
        .find(|(_, info)| !info.is_local && !info.scarce)
        .map(|(ag, info)| (ag.clone(), info.provider.clone()));
    assert!(cloud_opt.is_some(), "policy must define a cloud agent");
    let Some((cloud_agent, cloud_provider)) = cloud_opt else {
        return;
    };

    // 1. Omitted quota without allow_offline_policy -> fails closed.
    let d_omitted = pick_agent(
        &AgentPickRequest {
            area: "server".to_owned(),
            role: "build".to_owned(),
            difficulty: "one_file".to_owned(),
            owner_pick: Some(cloud_agent.clone()),
            quota_readings: QuotaInput::Omitted,
            allow_offline_policy: false,
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(d_omitted.refused);
    assert_eq!(
        d_omitted.wall_violation.as_deref(),
        Some("owner_pick_quota_unavailable")
    );
    assert!(d_omitted
        .walls_applied
        .iter()
        .any(|w| w == "owner_pick_quota_wall"));

    // 2. Missing quota file without allow_offline_policy -> fails closed.
    let d_missing = pick_agent(
        &AgentPickRequest {
            area: "server".to_owned(),
            role: "build".to_owned(),
            difficulty: "one_file".to_owned(),
            owner_pick: Some(cloud_agent.clone()),
            quota_readings: QuotaInput::MissingFile,
            allow_offline_policy: false,
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(d_missing.refused);
    assert_eq!(
        d_missing.wall_violation.as_deref(),
        Some("owner_pick_quota_unavailable")
    );

    // 3. Stale quota (>15m) without allow_offline_policy -> fails closed.
    let stale_quota = QuotaInput::Readings(vec![make_reading(
        &cloud_provider,
        "7d",
        10_080,
        20.0,
        "2026-12-31T06:30:00Z",
        "2027-01-04T07:00:00Z",
    )]);
    let d_stale = pick_agent(
        &AgentPickRequest {
            area: "server".to_owned(),
            role: "build".to_owned(),
            difficulty: "one_file".to_owned(),
            owner_pick: Some(cloud_agent.clone()),
            quota_readings: stale_quota.clone(),
            allow_offline_policy: false,
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(d_stale.refused);
    assert_eq!(
        d_stale.wall_violation.as_deref(),
        Some("owner_pick_quota_stale")
    );

    // 4. Stale / omitted quota WITH allow_offline_policy=true -> allowed.
    for q in [QuotaInput::Omitted, stale_quota] {
        let d_off = pick_agent(
            &AgentPickRequest {
                area: "server".to_owned(),
                role: "build".to_owned(),
                difficulty: "one_file".to_owned(),
                owner_pick: Some(cloud_agent.clone()),
                quota_readings: q,
                allow_offline_policy: true,
                now_unix_s: 1_798_700_400,
                ..AgentPickRequest::default()
            },
            &policy,
        );
        assert!(!d_off.refused);
        assert_eq!(d_off.chosen.as_deref(), Some(cloud_agent.as_str()));
        assert_eq!(d_off.quota_status, "offline_policy");
    }

    // 5. >=95% exhausted cloud quota -> ALWAYS refused (even with allow_offline_policy=true).
    let exhausted_quota = QuotaInput::Readings(vec![make_reading(
        &cloud_provider,
        "7d",
        10_080,
        96.0,
        "2026-12-31T06:55:00Z",
        "2027-01-04T07:00:00Z",
    )]);
    for offline in [false, true] {
        let d_exh = pick_agent(
            &AgentPickRequest {
                area: "server".to_owned(),
                role: "build".to_owned(),
                difficulty: "one_file".to_owned(),
                owner_pick: Some(cloud_agent.clone()),
                quota_readings: exhausted_quota.clone(),
                allow_offline_policy: offline,
                now_unix_s: 1_798_700_400,
                ..AgentPickRequest::default()
            },
            &policy,
        );
        assert!(d_exh.refused);
        assert_eq!(
            d_exh.wall_violation.as_deref(),
            Some("owner_pick_quota_exhausted")
        );
        assert_eq!(d_exh.quota_status, "exhausted");
    }

    // 6. Local owner_pick still succeeds when cloud quota is omitted.
    let d_local = pick_agent(
        &AgentPickRequest {
            area: "server".to_owned(),
            role: "build".to_owned(),
            difficulty: "one_file".to_owned(),
            owner_pick: Some(local_agent.clone()),
            quota_readings: QuotaInput::Omitted,
            allow_offline_policy: false,
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(!d_local.refused);
    assert_eq!(d_local.chosen.as_deref(), Some(local_agent.as_str()));
}

#[test]
fn door_security_judge_requires_blind_pair_universally() {
    let Some(policy) = load_policy_or_fail() else {
        return;
    };
    let reserved_ag_opt = table_cell(&policy, "door_security", "judge", "one_file")
        .first()
        .map(|e| e.agent.clone());
    assert!(
        reserved_ag_opt.is_some(),
        "door_security/judge/one_file must be non-empty"
    );
    let Some(reserved_agent) = reserved_ag_opt else {
        return;
    };
    let reserved_prov_opt = policy.agents.get(&reserved_agent).map(|a| a.provider.clone());
    assert!(reserved_prov_opt.is_some(), "reserved agent must exist");
    let Some(reserved_provider) = reserved_prov_opt else {
        return;
    };
    let pool_prov_opt = policy
        .agents
        .values()
        .find(|info| !info.is_local && !info.scarce)
        .map(|info| info.provider.clone());
    assert!(pool_prov_opt.is_some(), "policy must define a primary pool provider");
    let Some(pool_provider) = pool_prov_opt else {
        return;
    };

    // 1. Healthy reserved provider -> distinct pair AND blind_pair_required=true.
    let d_dual = pick_agent(
        &AgentPickRequest {
            area: "door_security".to_owned(),
            role: "judge".to_owned(),
            difficulty: "several".to_owned(),
            quota_readings: healthy_cloud_quota(&policy),
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(!d_dual.refused);
    assert!(d_dual.blind_pair_required);
    assert!(
        d_dual.pair.is_some(),
        "door_security judge must return a reviewer pair"
    );
    if let Some(ref pair) = d_dual.pair {
        assert_eq!(pair.len(), 2);
        assert_ne!(pair.first(), pair.get(1));
    }

    // 2. Exhausted reserved provider -> blind instance pair AND blind_pair_required=true.
    let d_blind = pick_agent(
        &AgentPickRequest {
            area: "door_security".to_owned(),
            role: "judge".to_owned(),
            difficulty: "several".to_owned(),
            quota_readings: QuotaInput::Readings(vec![
                make_reading(
                    &pool_provider,
                    "7d",
                    10_080,
                    20.0,
                    "2026-12-31T06:55:00Z",
                    "2027-01-04T07:00:00Z",
                ),
                make_reading(
                    &reserved_provider,
                    "7d",
                    10_080,
                    96.0,
                    "2026-12-31T06:55:00Z",
                    "2027-01-04T07:00:00Z",
                ),
            ]),
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(!d_blind.refused);
    assert!(d_blind.blind_pair_required);
    assert!(
        d_blind.pair.is_some(),
        "door_security blind judge must return a reviewer pair"
    );
    if let Some(ref pair) = d_blind.pair {
        assert_eq!(pair.len(), 2);
        assert_ne!(pair.first(), pair.get(1));
    }

    // 3. owner_pick on door_security judge -> distinct pair AND blind_pair_required=true.
    let d_owner_dual = pick_agent(
        &AgentPickRequest {
            area: "door_security".to_owned(),
            role: "judge".to_owned(),
            difficulty: "several".to_owned(),
            owner_pick: Some(reserved_agent),
            quota_readings: healthy_cloud_quota(&policy),
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(!d_owner_dual.refused);
    assert!(d_owner_dual.blind_pair_required);
    assert!(
        d_owner_dual.pair.is_some(),
        "owner_pick door_security judge must return a reviewer pair"
    );
    if let Some(ref pair) = d_owner_dual.pair {
        assert_eq!(pair.len(), 2);
        assert_ne!(pair.first(), pair.get(1));
    }

    // 4. Non-judge roles on door_security keep blind_pair_required=false.
    for non_judge_role in ["build", "plan"] {
        let d_other = pick_agent(
            &AgentPickRequest {
                area: "door_security".to_owned(),
                role: non_judge_role.to_owned(),
                difficulty: "several".to_owned(),
                quota_readings: healthy_cloud_quota(&policy),
                now_unix_s: 1_798_700_400,
                ..AgentPickRequest::default()
            },
            &policy,
        );
        assert!(!d_other.refused);
        assert!(
            !d_other.blind_pair_required,
            "door_security/{non_judge_role} must keep blind_pair_required=false"
        );
        assert!(d_other.pair.is_none());
    }
}

#[test]
fn stale_exhausted_cloud_quota_refuses_owner_pick_even_with_offline_policy() {
    let Some(policy) = load_policy_or_fail() else {
        return;
    };
    let cloud_opt = policy
        .agents
        .iter()
        .find(|(_, info)| !info.is_local && !info.scarce)
        .map(|(ag, info)| (ag.clone(), info.provider.clone()));
    assert!(cloud_opt.is_some(), "policy must define a cloud agent");
    let Some((cloud_agent, cloud_provider)) = cloud_opt else {
        return;
    };

    // Stale (>15m old) reading reporting 96% (>= 95% exhausted_pct).
    let stale_exhausted = QuotaInput::Readings(vec![make_reading(
        &cloud_provider,
        "7d",
        10_080,
        96.0,
        "2026-12-31T06:30:00Z",
        "2027-01-04T07:00:00Z",
    )]);

    for offline in [true, false] {
        let d = pick_agent(
            &AgentPickRequest {
                area: "server".to_owned(),
                role: "build".to_owned(),
                difficulty: "one_file".to_owned(),
                owner_pick: Some(cloud_agent.clone()),
                quota_readings: stale_exhausted.clone(),
                allow_offline_policy: offline,
                now_unix_s: 1_798_700_400,
                ..AgentPickRequest::default()
            },
            &policy,
        );
        assert!(
            d.refused,
            "stale 96% cloud owner_pick must refuse (allow_offline_policy={offline}): {d:?}"
        );
        assert_eq!(
            d.wall_violation.as_deref(),
            Some("owner_pick_quota_exhausted"),
            "stale 96% must refuse with owner_pick_quota_exhausted (allow_offline_policy={offline})"
        );
        assert_eq!(d.quota_status, "exhausted");
        assert_eq!(
            d.provider_quota_status.get(&cloud_provider).map(String::as_str),
            Some("exhausted")
        );
        assert!(d
            .walls_applied
            .iter()
            .any(|w| w == "owner_pick_quota_wall"));
    }

    // Non-owner_pick routing with allow_offline_policy=true must also treat the stale 96%
    // provider as exhausted rather than offline_policy.
    let d_regular = pick_agent(
        &AgentPickRequest {
            area: "server".to_owned(),
            role: "build".to_owned(),
            difficulty: "one_file".to_owned(),
            quota_readings: stale_exhausted,
            allow_offline_policy: true,
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert_eq!(
        d_regular
            .provider_quota_status
            .get(&cloud_provider)
            .map(String::as_str),
        Some("exhausted")
    );
    assert_ne!(
        d_regular.chosen.as_deref(),
        Some(cloud_agent.as_str()),
        "stale 96% provider must not be selected under allow_offline_policy=true"
    );
}

#[test]
fn explicit_provider_unavailable_record_stays_refused_under_offline_policy() {
    let Some(policy) = load_policy_or_fail() else {
        return;
    };
    let cloud_opt = policy
        .agents
        .iter()
        .find(|(_, info)| !info.is_local && !info.scarce)
        .map(|(ag, info)| (ag.clone(), info.provider.clone()));
    assert!(cloud_opt.is_some(), "policy must define a cloud agent");
    let Some((cloud_agent, cloud_provider)) = cloud_opt else {
        return;
    };
    let other_cloud_provider = policy_cloud_providers(&policy)
        .into_iter()
        .find(|p| p != &cloud_provider);

    // 1. Explicit kind="unavailable" record with NO reading windows.
    let explicit_unavail = QuotaReadingRecord {
        kind: Some("unavailable".to_owned()),
        provider: Some(cloud_provider.clone()),
        window: None,
        window_minutes: None,
        scope: None,
        used_pct: None,
        resets_at: None,
        observed_at: Some("2026-12-31T06:58:00Z".to_owned()),
        status: None,
        reason: Some("probeFailed".to_owned()),
    };

    // 2. Explicit status="error" record with NO reading windows.
    let explicit_error = QuotaReadingRecord {
        kind: Some("reading".to_owned()),
        provider: Some(cloud_provider.clone()),
        window: None,
        window_minutes: None,
        scope: None,
        used_pct: None,
        resets_at: None,
        observed_at: Some("2026-12-31T06:58:00Z".to_owned()),
        status: Some("error".to_owned()),
        reason: Some("upstream_503".to_owned()),
    };

    for (label, rec) in [
        ("kind=unavailable", explicit_unavail),
        ("status=error", explicit_error),
    ] {
        let d = pick_agent(
            &AgentPickRequest {
                area: "server".to_owned(),
                role: "build".to_owned(),
                difficulty: "one_file".to_owned(),
                owner_pick: Some(cloud_agent.clone()),
                quota_readings: QuotaInput::Readings(vec![rec]),
                allow_offline_policy: true,
                now_unix_s: 1_798_700_400,
                ..AgentPickRequest::default()
            },
            &policy,
        );
        assert!(
            d.refused,
            "explicit provider-unavailable ({label}) must stay refused under allow_offline_policy=true: {d:?}"
        );
        assert_eq!(
            d.wall_violation.as_deref(),
            Some("owner_pick_quota_unavailable"),
            "explicit provider-unavailable ({label}) must yield owner_pick_quota_unavailable"
        );
        assert_eq!(d.quota_status, "unavailable");
        assert_eq!(
            d.provider_quota_status.get(&cloud_provider).map(String::as_str),
            Some("unavailable")
        );
        assert!(d
            .walls_applied
            .iter()
            .any(|w| w == "owner_pick_quota_wall"));
        // Meanwhile, a genuinely missing cloud provider in the same input may still fall back
        // to offline_policy when allow_offline_policy=true.
        if let Some(ref other_prov) = other_cloud_provider {
            assert_eq!(
                d.provider_quota_status.get(other_prov).map(String::as_str),
                Some("offline_policy"),
                "genuinely missing provider '{other_prov}' should still use offline_policy fallback"
            );
        }
    }
}

#[test]
fn fallback_alias_unavailable_record_stays_refused_under_offline_policy() {
    let Some(policy) = load_policy_or_fail() else {
        return;
    };
    let fb_pair_opt = policy
        .provider_fallbacks
        .iter()
        .find_map(|(prov, fbs)| fbs.first().map(|fb| (prov.clone(), fb.clone())));
    assert!(
        fb_pair_opt.is_some(),
        "policy must configure at least one provider_fallbacks alias"
    );
    let Some((primary_provider, fallback_alias)) = fb_pair_opt else {
        return;
    };
    let primary_agent_opt = policy
        .agents
        .iter()
        .find(|(_, info)| !info.is_local && info.provider == primary_provider)
        .map(|(ag, _)| ag.clone());
    assert!(
        primary_agent_opt.is_some(),
        "policy must define a cloud agent for primary fallback provider '{primary_provider}'"
    );
    let Some(primary_agent) = primary_agent_opt else {
        return;
    };
    let other_cloud_provider = policy_cloud_providers(&policy)
        .into_iter()
        .find(|p| p != &primary_provider);

    let fallback_unavail_rec = QuotaReadingRecord {
        kind: Some("unavailable".to_owned()),
        provider: Some(fallback_alias.clone()),
        window: None,
        window_minutes: None,
        scope: None,
        used_pct: None,
        resets_at: None,
        observed_at: Some("2026-12-31T06:58:00Z".to_owned()),
        status: None,
        reason: Some("probeFailed".to_owned()),
    };
    let fallback_error_rec = QuotaReadingRecord {
        kind: Some("reading".to_owned()),
        provider: Some(fallback_alias.clone()),
        window: None,
        window_minutes: None,
        scope: None,
        used_pct: None,
        resets_at: None,
        observed_at: Some("2026-12-31T06:58:00Z".to_owned()),
        status: Some("error".to_owned()),
        reason: Some("upstream_503".to_owned()),
    };
    let fallback_unavail_jsonl = format!(
        r#"{{"kind":"unavailable","provider":"{fallback_alias}","observed_at":"2026-12-31T06:58:00Z","reason":"probeFailed"}}"#
    );

    let cases = [
        (
            "readings kind=unavailable",
            QuotaInput::Readings(vec![fallback_unavail_rec.clone()]),
        ),
        (
            "readings status=error",
            QuotaInput::Readings(vec![fallback_error_rec]),
        ),
        (
            "jsonl kind=unavailable",
            QuotaInput::Jsonl(fallback_unavail_jsonl),
        ),
    ];

    for (label, quota_input) in cases {
        let d = pick_agent(
            &AgentPickRequest {
                area: "server".to_owned(),
                role: "build".to_owned(),
                difficulty: "one_file".to_owned(),
                owner_pick: Some(primary_agent.clone()),
                quota_readings: quota_input,
                allow_offline_policy: true,
                now_unix_s: 1_798_700_400,
                ..AgentPickRequest::default()
            },
            &policy,
        );
        assert!(
            d.refused,
            "fallback alias unavailable ({label}) must stay refused under allow_offline_policy=true: {d:?}"
        );
        assert_eq!(
            d.wall_violation.as_deref(),
            Some("owner_pick_quota_unavailable"),
            "fallback alias unavailable ({label}) must yield owner_pick_quota_unavailable"
        );
        assert_eq!(d.quota_status, "unavailable");
        assert_eq!(
            d.provider_quota_status
                .get(&primary_provider)
                .map(String::as_str),
            Some("unavailable")
        );
        assert!(d
            .walls_applied
            .iter()
            .any(|w| w == "owner_pick_quota_wall"));
        if let Some(ref other_prov) = other_cloud_provider {
            assert_eq!(
                d.provider_quota_status.get(other_prov).map(String::as_str),
                Some("offline_policy"),
                "genuinely missing provider '{other_prov}' should still use offline_policy fallback"
            );
        }
    }

    // Non-owner_pick routing under allow_offline_policy=true must also mark the primary provider
    // unavailable rather than offline_policy and must not pick its agent.
    let d_regular = pick_agent(
        &AgentPickRequest {
            area: "server".to_owned(),
            role: "build".to_owned(),
            difficulty: "one_file".to_owned(),
            quota_readings: QuotaInput::Readings(vec![fallback_unavail_rec.clone()]),
            allow_offline_policy: true,
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert_eq!(
        d_regular
            .provider_quota_status
            .get(&primary_provider)
            .map(String::as_str),
        Some("unavailable")
    );
    assert_ne!(
        d_regular.chosen.as_deref(),
        Some(primary_agent.as_str()),
        "primary provider with unavailable fallback alias must not be selected under offline policy"
    );

    // When the primary provider has its own fresh direct reading windows, an unavailable record
    // on a fallback alias must NOT override the primary provider's healthy readings.
    let d_direct_ok = pick_agent(
        &AgentPickRequest {
            area: "server".to_owned(),
            role: "build".to_owned(),
            difficulty: "one_file".to_owned(),
            owner_pick: Some(primary_agent.clone()),
            quota_readings: QuotaInput::Readings(vec![
                make_reading(
                    &primary_provider,
                    "5h",
                    300,
                    20.0,
                    "2026-12-31T06:55:00Z",
                    "2026-12-31T10:00:00Z",
                ),
                make_reading(
                    &primary_provider,
                    "7d",
                    10_080,
                    20.0,
                    "2026-12-31T06:55:00Z",
                    "2027-01-04T07:00:00Z",
                ),
                fallback_unavail_rec,
            ]),
            allow_offline_policy: true,
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(
        !d_direct_ok.refused,
        "direct healthy reading on primary provider must not be overridden by fallback alias unavailable: {d_direct_ok:?}"
    );
    assert_eq!(d_direct_ok.chosen.as_deref(), Some(primary_agent.as_str()));
    assert_eq!(d_direct_ok.quota_status, "ok");
}

#[test]
fn fallback_alias_outage_selection_picks_newest_without_masking_direct_primary() {
    let Some(policy) = load_policy_or_fail() else {
        return;
    };
    let fb_pair_opt = policy
        .provider_fallbacks
        .iter()
        .find_map(|(prov, fbs)| fbs.first().map(|fb| (prov.clone(), fb.clone())));
    assert!(
        fb_pair_opt.is_some(),
        "policy must configure at least one provider_fallbacks alias"
    );
    let Some((primary_provider, fallback_alias)) = fb_pair_opt else {
        return;
    };
    let primary_agent_opt = policy
        .agents
        .iter()
        .find(|(_, info)| !info.is_local && info.provider == primary_provider)
        .map(|(ag, _)| ag.clone());
    assert!(
        primary_agent_opt.is_some(),
        "policy must define a cloud agent for primary fallback provider '{primary_provider}'"
    );
    let Some(primary_agent) = primary_agent_opt else {
        return;
    };
    let other_cloud_provider = policy_cloud_providers(&policy)
        .into_iter()
        .find(|p| p != &primary_provider);

    let make_unavail = |provider: &str, observed_at: &str, reason: &str| QuotaReadingRecord {
        kind: Some("unavailable".to_owned()),
        provider: Some(provider.to_owned()),
        window: None,
        window_minutes: None,
        scope: None,
        used_pct: None,
        resets_at: None,
        observed_at: Some(observed_at.to_owned()),
        status: None,
        reason: Some(reason.to_owned()),
    };

    // Build a two-alias policy derived from the embedded JSON (alias B uses mixed case and
    // surrounding whitespace to exercise exact + trimmed ASCII-lowercased key lookup).
    let alias_a = "fb_alias_a";
    let alias_b_policy_key = " FB_ALIAS_B ";
    let alias_b_record_key = "fb_alias_b";
    let base_val_res: Result<serde_json::Value, _> =
        serde_json::from_str(DEFAULT_AGENT_PICKER_POLICY_JSON);
    assert!(base_val_res.is_ok());
    let Some(mut custom_val) = base_val_res.ok() else {
        return;
    };
    if let Some(fb_map) = custom_val
        .get_mut("provider_fallbacks")
        .and_then(serde_json::Value::as_object_mut)
    {
        fb_map.insert(
            primary_provider.clone(),
            serde_json::json!([alias_a, alias_b_policy_key]),
        );
    }
    let two_alias_json = serde_json::to_string(&custom_val).unwrap_or_default();
    let two_alias_res = AgentPickerPolicy::from_json_str(&two_alias_json);
    assert!(
        two_alias_res.is_ok(),
        "two-alias policy must parse cleanly: {two_alias_res:?}"
    );
    let Some(two_alias_policy) = two_alias_res.ok() else {
        return;
    };

    // (a) No primary readings, stale 20% window on alias A, newer explicit unavailable on alias B:
    // must refuse as unavailable under both allow_offline_policy=true and false (no offline_policy).
    let stale_alias_a_newer_alias_b_outage = QuotaInput::Readings(vec![
        make_reading(
            alias_a,
            "7d",
            10_080,
            20.0,
            "2026-12-31T06:30:00Z",
            "2027-01-04T07:00:00Z",
        ),
        make_unavail(alias_b_record_key, "2026-12-31T06:58:00Z", "alias_b_outage"),
    ]);
    for offline in [true, false] {
        let d = pick_agent(
            &AgentPickRequest {
                area: "server".to_owned(),
                role: "build".to_owned(),
                difficulty: "one_file".to_owned(),
                owner_pick: Some(primary_agent.clone()),
                quota_readings: stale_alias_a_newer_alias_b_outage.clone(),
                allow_offline_policy: offline,
                now_unix_s: 1_798_700_400,
                ..AgentPickRequest::default()
            },
            &two_alias_policy,
        );
        assert!(
            d.refused,
            "stale alias A + newer alias B outage must refuse (allow_offline_policy={offline}): {d:?}"
        );
        assert_eq!(
            d.wall_violation.as_deref(),
            Some("owner_pick_quota_unavailable"),
            "must refuse with owner_pick_quota_unavailable (allow_offline_policy={offline})"
        );
        assert_eq!(d.quota_status, "unavailable");
        assert_eq!(
            d.provider_quota_status
                .get(&primary_provider)
                .map(String::as_str),
            Some("unavailable")
        );
        assert!(
            d.reason.contains("alias_b_outage"),
            "expected alias B outage reason in decision reason: {}",
            d.reason
        );
        assert!(d
            .walls_applied
            .iter()
            .any(|w| w == "owner_pick_quota_wall"));
        if offline {
            if let Some(ref other_prov) = other_cloud_provider {
                assert_eq!(
                    d.provider_quota_status.get(other_prov).map(String::as_str),
                    Some("offline_policy"),
                    "genuinely missing provider '{other_prov}' should still use offline_policy"
                );
            }
        }
    }
    let d_a_regular = pick_agent(
        &AgentPickRequest {
            area: "server".to_owned(),
            role: "build".to_owned(),
            difficulty: "one_file".to_owned(),
            quota_readings: stale_alias_a_newer_alias_b_outage,
            allow_offline_policy: true,
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &two_alias_policy,
    );
    assert_eq!(
        d_a_regular
            .provider_quota_status
            .get(&primary_provider)
            .map(String::as_str),
        Some("unavailable")
    );
    assert_ne!(
        d_a_regular.chosen.as_deref(),
        Some(primary_agent.as_str()),
        "stale alias A + newer alias B outage must not route via offline_policy"
    );

    // (b) Embedded single-alias policy: older primary outage, intervening alias reading,
    // newer alias outage -> newer alias outage must win (not masked by older primary outage).
    let single_alias_masked = QuotaInput::Readings(vec![
        make_unavail(&primary_provider, "2026-12-31T06:40:00Z", "primary_older_outage"),
        make_reading(
            &fallback_alias,
            "5h",
            300,
            20.0,
            "2026-12-31T06:50:00Z",
            "2026-12-31T10:00:00Z",
        ),
        make_reading(
            &fallback_alias,
            "7d",
            10_080,
            20.0,
            "2026-12-31T06:50:00Z",
            "2027-01-04T07:00:00Z",
        ),
        make_unavail(&fallback_alias, "2026-12-31T06:58:00Z", "alias_newer_outage"),
    ]);
    for offline in [false, true] {
        let d_b = pick_agent(
            &AgentPickRequest {
                area: "server".to_owned(),
                role: "build".to_owned(),
                difficulty: "one_file".to_owned(),
                owner_pick: Some(primary_agent.clone()),
                quota_readings: single_alias_masked.clone(),
                allow_offline_policy: offline,
                now_unix_s: 1_798_700_400,
                ..AgentPickRequest::default()
            },
            &policy,
        );
        assert!(
            d_b.refused,
            "newer alias outage must beat older primary outage (allow_offline_policy={offline}): {d_b:?}"
        );
        assert_eq!(
            d_b.wall_violation.as_deref(),
            Some("owner_pick_quota_unavailable")
        );
        assert_eq!(d_b.quota_status, "unavailable");
        assert_eq!(
            d_b.provider_quota_status
                .get(&primary_provider)
                .map(String::as_str),
            Some("unavailable")
        );
        assert!(
            d_b.reason.contains("alias_newer_outage"),
            "newer alias outage reason must win: {}",
            d_b.reason
        );
        assert!(
            !d_b.reason.contains("primary_older_outage"),
            "older primary outage must not mask newer alias outage: {}",
            d_b.reason
        );
    }

    // Exact timestamp tie between alias outage and intervening alias reading stays refused
    // under the existing `>=` convention.
    let single_alias_tied = QuotaInput::Readings(vec![
        make_unavail(&primary_provider, "2026-12-31T06:40:00Z", "primary_older_outage"),
        make_reading(
            &fallback_alias,
            "7d",
            10_080,
            20.0,
            "2026-12-31T06:50:00Z",
            "2027-01-04T07:00:00Z",
        ),
        make_unavail(&fallback_alias, "2026-12-31T06:50:00Z", "alias_tied_outage"),
    ]);
    let d_tied = pick_agent(
        &AgentPickRequest {
            area: "server".to_owned(),
            role: "build".to_owned(),
            difficulty: "one_file".to_owned(),
            owner_pick: Some(primary_agent.clone()),
            quota_readings: single_alias_tied,
            allow_offline_policy: true,
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &policy,
    );
    assert!(d_tied.refused, "tied alias outage must stay refused: {d_tied:?}");
    assert_eq!(
        d_tied.wall_violation.as_deref(),
        Some("owner_pick_quota_unavailable")
    );
    assert!(d_tied.reason.contains("alias_tied_outage"));

    // (c) Direct primary healthy readings remain unaffected even when a fallback alias has a
    // newer explicit outage record.
    let d_c = pick_agent(
        &AgentPickRequest {
            area: "server".to_owned(),
            role: "build".to_owned(),
            difficulty: "one_file".to_owned(),
            owner_pick: Some(primary_agent.clone()),
            quota_readings: QuotaInput::Readings(vec![
                make_reading(
                    &primary_provider,
                    "5h",
                    300,
                    20.0,
                    "2026-12-31T06:55:00Z",
                    "2026-12-31T10:00:00Z",
                ),
                make_reading(
                    &primary_provider,
                    "7d",
                    10_080,
                    20.0,
                    "2026-12-31T06:55:00Z",
                    "2027-01-04T07:00:00Z",
                ),
                make_unavail(alias_a, "2026-12-31T06:58:00Z", "alias_a_newer_outage"),
                make_unavail(
                    alias_b_record_key,
                    "2026-12-31T06:59:00Z",
                    "alias_b_newest_outage",
                ),
            ]),
            allow_offline_policy: true,
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &two_alias_policy,
    );
    assert!(
        !d_c.refused,
        "direct primary healthy readings must not be overridden by fallback alias outages: {d_c:?}"
    );
    assert_eq!(d_c.chosen.as_deref(), Some(primary_agent.as_str()));
    assert_eq!(d_c.quota_status, "ok");
    assert_eq!(
        d_c.provider_quota_status
            .get(&primary_provider)
            .map(String::as_str),
        Some("ok")
    );

    // (d) Alias A has a newer healthy reading than an older outage on alias B -> succeeds.
    let newer_alias_a_older_alias_b_outage = QuotaInput::Readings(vec![
        make_reading(
            alias_a,
            "5h",
            300,
            20.0,
            "2026-12-31T06:58:00Z",
            "2026-12-31T10:00:00Z",
        ),
        make_reading(
            alias_a,
            "7d",
            10_080,
            20.0,
            "2026-12-31T06:58:00Z",
            "2027-01-04T07:00:00Z",
        ),
        make_unavail(
            alias_b_record_key,
            "2026-12-31T06:40:00Z",
            "alias_b_older_outage",
        ),
    ]);
    for offline in [false, true] {
        let d_d = pick_agent(
            &AgentPickRequest {
                area: "server".to_owned(),
                role: "build".to_owned(),
                difficulty: "one_file".to_owned(),
                owner_pick: Some(primary_agent.clone()),
                quota_readings: newer_alias_a_older_alias_b_outage.clone(),
                allow_offline_policy: offline,
                now_unix_s: 1_798_700_400,
                ..AgentPickRequest::default()
            },
            &two_alias_policy,
        );
        assert!(
            !d_d.refused,
            "newer healthy reading on alias A must beat older outage on alias B (allow_offline_policy={offline}): {d_d:?}"
        );
        assert_eq!(d_d.chosen.as_deref(), Some(primary_agent.as_str()));
        assert_eq!(d_d.quota_status, "ok");
        assert_eq!(
            d_d.provider_quota_status
                .get(&primary_provider)
                .map(String::as_str),
            Some("ok")
        );
    }
}

#[test]
fn fallback_alias_reading_normalization_refuses_exhausted_under_offline_policy() {
    let Some(policy) = load_policy_or_fail() else {
        return;
    };
    let fb_pair_opt = policy
        .provider_fallbacks
        .iter()
        .find_map(|(prov, fbs)| fbs.first().map(|_| prov.clone()));
    assert!(
        fb_pair_opt.is_some(),
        "policy must configure at least one provider_fallbacks entry"
    );
    let Some(primary_provider) = fb_pair_opt else {
        return;
    };
    let primary_agent_opt = policy
        .agents
        .iter()
        .find(|(_, info)| !info.is_local && info.provider == primary_provider)
        .map(|(ag, _)| ag.clone());
    assert!(
        primary_agent_opt.is_some(),
        "policy must define a cloud agent for primary fallback provider '{primary_provider}'"
    );
    let Some(primary_agent) = primary_agent_opt else {
        return;
    };
    let other_cloud_provider = policy_cloud_providers(&policy)
        .into_iter()
        .find(|p| p != &primary_provider);

    let alias_b_policy_key = " FB_ALIAS_B ";
    let alias_b_record_key = "fb_alias_b";
    let base_val_res: Result<serde_json::Value, _> =
        serde_json::from_str(DEFAULT_AGENT_PICKER_POLICY_JSON);
    assert!(base_val_res.is_ok());
    let Some(mut custom_val) = base_val_res.ok() else {
        return;
    };
    if let Some(fb_map) = custom_val
        .get_mut("provider_fallbacks")
        .and_then(serde_json::Value::as_object_mut)
    {
        fb_map.insert(
            primary_provider.clone(),
            serde_json::json!([alias_b_policy_key]),
        );
    }
    let custom_json = serde_json::to_string(&custom_val).unwrap_or_default();
    let custom_res = AgentPickerPolicy::from_json_str(&custom_json);
    assert!(
        custom_res.is_ok(),
        "mixed-case whitespace alias policy must parse cleanly: {custom_res:?}"
    );
    let Some(custom_policy) = custom_res.ok() else {
        return;
    };

    // Sole normalized reading for `fb_alias_b` at 96% must match mixed-case + whitespace
    // policy alias `" FB_ALIAS_B "` and refuse as exhausted under both offline_policy settings.
    let sole_exhausted_alias = QuotaInput::Readings(vec![make_reading(
        alias_b_record_key,
        "7d",
        10_080,
        96.0,
        "2026-12-31T06:58:00Z",
        "2027-01-04T07:00:00Z",
    )]);
    for offline in [true, false] {
        let d = pick_agent(
            &AgentPickRequest {
                area: "server".to_owned(),
                role: "build".to_owned(),
                difficulty: "one_file".to_owned(),
                owner_pick: Some(primary_agent.clone()),
                quota_readings: sole_exhausted_alias.clone(),
                allow_offline_policy: offline,
                now_unix_s: 1_798_700_400,
                ..AgentPickRequest::default()
            },
            &custom_policy,
        );
        assert!(
            d.refused,
            "normalized reading for mixed-case/whitespace alias must refuse as exhausted (allow_offline_policy={offline}): {d:?}"
        );
        assert_eq!(
            d.wall_violation.as_deref(),
            Some("owner_pick_quota_exhausted"),
            "must refuse with owner_pick_quota_exhausted (allow_offline_policy={offline})"
        );
        assert_eq!(d.quota_status, "exhausted");
        assert_eq!(
            d.provider_quota_status
                .get(&primary_provider)
                .map(String::as_str),
            Some("exhausted")
        );
        assert!(d
            .walls_applied
            .iter()
            .any(|w| w == "owner_pick_quota_wall"));
        if offline {
            if let Some(ref other_prov) = other_cloud_provider {
                assert_eq!(
                    d.provider_quota_status.get(other_prov).map(String::as_str),
                    Some("offline_policy"),
                    "genuinely missing provider '{other_prov}' should still use offline_policy"
                );
            }
        }
    }

    let d_regular = pick_agent(
        &AgentPickRequest {
            area: "server".to_owned(),
            role: "build".to_owned(),
            difficulty: "one_file".to_owned(),
            quota_readings: sole_exhausted_alias,
            allow_offline_policy: true,
            now_unix_s: 1_798_700_400,
            ..AgentPickRequest::default()
        },
        &custom_policy,
    );
    assert_eq!(
        d_regular
            .provider_quota_status
            .get(&primary_provider)
            .map(String::as_str),
        Some("exhausted"),
        "regular routing must not authorize via offline_policy when normalized alias is 96%"
    );
    assert_ne!(
        d_regular.chosen.as_deref(),
        Some(primary_agent.as_str()),
        "exhausted normalized alias must not be chosen under allow_offline_policy=true"
    );
}

#[test]
fn nonfinite_fractional_timestamp_never_masks_outage_or_produces_nan() {
    let Some(policy) = load_policy_or_fail() else {
        return;
    };
    let primary_provider = policy_cloud_providers(&policy)
        .into_iter()
        .next()
        .unwrap_or_default();
    assert!(!primary_provider.is_empty());
    let primary_agent_opt = policy
        .agents
        .iter()
        .find(|(_, info)| !info.is_local && info.provider == primary_provider)
        .map(|(ag, _)| ag.clone());
    assert!(primary_agent_opt.is_some());
    let Some(primary_agent) = primary_agent_opt else {
        return;
    };

    let nines_309 = "9".repeat(309);
    let nines_400 = "9".repeat(400);
    let ts_309_older = format!("2026-12-31T06:57:00.{nines_309}Z");
    let ts_400_older = format!("2026-12-31T06:57:30.{nines_400}Z");
    let ts_309_newer = format!("2026-12-31T06:59:00.{nines_309}Z");

    let make_unavail = |provider: &str, observed_at: &str, reason: &str| QuotaReadingRecord {
        kind: Some("unavailable".to_owned()),
        provider: Some(provider.to_owned()),
        window: None,
        window_minutes: None,
        scope: None,
        used_pct: None,
        resets_at: None,
        observed_at: Some(observed_at.to_owned()),
        status: None,
        reason: Some(reason.to_owned()),
    };

    // Case 1: 309-nine and 400-nine unavailable records precede a newer valid unavailable record
    // alongside an older healthy reading -> never produce NaN, never mask the valid outage, and
    // return a finite, deterministic refusal carrying the newer valid outage reason.
    let masked_check = QuotaInput::Readings(vec![
        make_unavail(&primary_provider, &ts_309_older, "huge_frac_309"),
        make_unavail(&primary_provider, &ts_400_older, "huge_frac_400"),
        make_unavail(&primary_provider, "2026-12-31T06:58:00Z", "valid_outage"),
        make_reading(
            &primary_provider,
            "5h",
            300,
            20.0,
            "2026-12-31T06:55:00Z",
            "2026-12-31T10:00:00Z",
        ),
        make_reading(
            &primary_provider,
            "7d",
            10_080,
            20.0,
            "2026-12-31T06:55:00Z",
            "2027-01-04T07:00:00Z",
        ),
    ]);
    let req1 = AgentPickRequest {
        area: "server".to_owned(),
        role: "build".to_owned(),
        difficulty: "one_file".to_owned(),
        owner_pick: Some(primary_agent.clone()),
        quota_readings: masked_check,
        allow_offline_policy: true,
        now_unix_s: 1_798_700_400,
        ..AgentPickRequest::default()
    };
    let d1_a = pick_agent(&req1, &policy);
    let d1_b = pick_agent(&req1, &policy);
    assert_eq!(d1_a, d1_b, "decision must be deterministic");
    assert!(d1_a.refused, "must refuse on valid outage: {d1_a:?}");
    assert_eq!(
        d1_a.wall_violation.as_deref(),
        Some("owner_pick_quota_unavailable")
    );
    assert_eq!(d1_a.quota_status, "unavailable");
    assert!(
        d1_a.reason.contains("valid_outage"),
        "older 309/400-nine records must never mask subsequent valid outage: {}",
        d1_a.reason
    );
    assert!(!d1_a.reason.contains("NaN"));
    assert!(!d1_a.reason.contains("huge_frac_"));

    // Case 2: a newer 309-nine unavailable record alongside an older healthy reading must parse
    // finitely (not NaN, which would falsely fail `>= newest_obs`) and deterministically refuse.
    let newer_huge_frac = QuotaInput::Readings(vec![
        make_unavail(&primary_provider, &ts_309_newer, "newer_huge_frac_309"),
        make_reading(
            &primary_provider,
            "5h",
            300,
            20.0,
            "2026-12-31T06:55:00Z",
            "2026-12-31T10:00:00Z",
        ),
        make_reading(
            &primary_provider,
            "7d",
            10_080,
            20.0,
            "2026-12-31T06:55:00Z",
            "2027-01-04T07:00:00Z",
        ),
    ]);
    let req2 = AgentPickRequest {
        area: "server".to_owned(),
        role: "build".to_owned(),
        difficulty: "one_file".to_owned(),
        owner_pick: Some(primary_agent),
        quota_readings: newer_huge_frac,
        allow_offline_policy: true,
        now_unix_s: 1_798_700_400,
        ..AgentPickRequest::default()
    };
    let d2_a = pick_agent(&req2, &policy);
    let d2_b = pick_agent(&req2, &policy);
    assert_eq!(d2_a, d2_b, "decision must be deterministic");
    assert!(
        d2_a.refused,
        "newer 309-nine unavailable record must refuse deterministically: {d2_a:?}"
    );
    assert_eq!(
        d2_a.wall_violation.as_deref(),
        Some("owner_pick_quota_unavailable")
    );
    assert!(d2_a.reason.contains("newer_huge_frac_309"));
    assert!(!d2_a.reason.contains("NaN"));
}

#[test]
fn regex_compile_bounds_nested_empty_exact_repetitions() {
    let base_val_res: Result<serde_json::Value, _> =
        serde_json::from_str(DEFAULT_AGENT_PICKER_POLICY_JSON);
    assert!(base_val_res.is_ok());
    let Some(base_val) = base_val_res.ok() else {
        return;
    };

    // Nested empty exact repetitions (and non-empty blowup variant with a space) must all
    // finish in < 10 ms without exponential compile-time blowup: pure-empty groups simplify
    // safely, while non-empty expansions hit MAX_COMPILE_STEPS / MAX_NFA_STATES and return Err.
    let cases = [
        ("((((() {20}){20}){20}){20})", false),
        ("(((((){20}){20}){20}){20})", true),
        ("((((?:){20}){20}){20}){20}", true),
        ("(((()|()){20}){20}){20}", true),
        ("(((()()){20}){20}){20}", true),
        ("((((a{0}){20}){20}){20})", true),
        ("(((((|){20}){20}){20}){20})", true),
        ("(((()|a){10}){10}){10}", false),
    ];

    for (pat, expect_ok) in cases {
        let mut custom = base_val.clone();
        if let Some(obj) = custom.as_object_mut() {
            obj.insert(
                "private_path_patterns".to_owned(),
                serde_json::json!([pat]),
            );
        }
        let custom_json = serde_json::to_string(&custom).unwrap_or_default();

        let started = std::time::Instant::now();
        let res = AgentPickerPolicy::from_json_str(&custom_json);
        let elapsed = started.elapsed();

        assert!(
            elapsed < std::time::Duration::from_millis(10),
            "pattern '{pat}' took {elapsed:?} (>= 10ms) to compile"
        );
        if expect_ok {
            assert!(
                res.is_ok(),
                "empty-only nested repetition '{pat}' should simplify safely: {res:?}"
            );
        } else {
            assert!(
                matches!(res, Err(AgentPickerError::InvalidPattern { .. })),
                "non-empty nested repetition '{pat}' must fail cleanly with InvalidPattern: {res:?}"
            );
        }
    }
}
