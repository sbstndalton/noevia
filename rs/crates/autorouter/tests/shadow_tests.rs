use autorouter::decider::extract_features;
use autorouter::shadow::{evaluate_shadow_turn, ShadowDeps, ShadowMetrics, V1ServedDecision};
use autorouter::telemetry::RouterMetrics;
use autorouter::types::{
    CallerClass, Category, DefaultThinkingPolicy, DevicePlane, ProjectContext, QueueSnapshot, Role,
    RouteRequest, StaticQueueDepth,
};
use autorouter::{Autorouter, UnavailableSystemOne};

#[test]
fn shadow_mode_logs_agreement_swap_delta_and_diary_cloud_gap_counts_only() {
    let router = Autorouter::default();
    let queue = StaticQueueDepth(QueueSnapshot::default());
    let policy = DefaultThinkingPolicy;
    let mut router_metrics = RouterMetrics::new();
    let mut shadow_metrics = ShadowMetrics::new();

    // Turn 1: Diary turn where v1 failed open to cloud (local_only=false), while v2 locks local_only=true.
    let sentinel = "SHADOW_PRIVATE_SENTINEL_12345";
    let diary_req = RouteRequest {
        features: extract_features(&format!("Summarize my diary entry: {sentinel}")),
        project: ProjectContext {
            is_diary: true,
            ..ProjectContext::default()
        },
        allow_cloud_fallback: true,
        ..RouteRequest::default()
    };
    let v1_diary = V1ServedDecision {
        role: Role::Fast,
        thinking_enabled: false,
        tools_enabled: false,
        local_only: false,
        device_plane: DevicePlane::SyclMain,
        swap_triggered: false,
        latency_us: 120,
    };
    let (v2_diary, cmp1) = evaluate_shadow_turn(
        &router,
        &diary_req,
        &v1_diary,
        ShadowDeps {
            s1: &UnavailableSystemOne,
            queue_provider: &queue,
            thinking_policy: &policy,
            router_telemetry: &mut router_metrics,
        },
        &mut shadow_metrics,
    );
    assert_eq!(v2_diary.category, Category::DiaryPrivate);
    assert!(v2_diary.local_only);
    assert!(cmp1.diary_v1_cloud_gap);
    assert!(!cmp1.local_only_agreed);

    // Turn 2: Background job where v1 triggered a swap on SyclMain, while v2 isolates to CpuFast (0s swap).
    let bg_req = RouteRequest {
        features: extract_features("Summarize recent repo changes."),
        caller_class: CallerClass::BackgroundJob,
        ..RouteRequest::default()
    };
    let v1_bg = V1ServedDecision {
        role: Role::Smart,
        thinking_enabled: true,
        tools_enabled: false,
        local_only: true,
        device_plane: DevicePlane::SyclMain,
        swap_triggered: true,
        latency_us: 150,
    };
    let (_v2_bg, cmp2) = evaluate_shadow_turn(
        &router,
        &bg_req,
        &v1_bg,
        ShadowDeps {
            s1: &UnavailableSystemOne,
            queue_provider: &queue,
            thinking_policy: &policy,
            router_telemetry: &mut router_metrics,
        },
        &mut shadow_metrics,
    );
    assert!(cmp2.v2_avoided_v1_swap);
    assert!(!cmp2.v2_extra_swap);

    let summary = shadow_metrics.summary();
    assert_eq!(summary.turns_total, 2);
    assert_eq!(summary.diary_v1_cloud_gap_total, 1);
    assert_eq!(summary.net_swaps_saved, 1);

    // Verify JSON serialization succeeds and NEVER leaks raw turn text sentinel.
    let json_res = serde_json::to_string(&shadow_metrics);
    assert!(json_res.is_ok(), "ShadowMetrics must serialize cleanly");
    let json = json_res.unwrap_or_default();
    assert!(!json.is_empty());
    assert!(!json.contains(sentinel));
}
