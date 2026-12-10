use autorouter::decider::extract_features;
use autorouter::telemetry::RouterMetrics;
use autorouter::types::{
    Category, ClassifierCallParams, DefaultThinkingPolicy, DevicePlane, ProjectContext,
    QueueSnapshot, ReasonCode, RouteRequest, Rung, S1Classification, S1Error, StaticQueueDepth,
    ThinkingEffort,
};
use autorouter::watchdog::{
    EndpointClassifier, EndpointRestarter, EndpointRole, HealthProber, ProbeResult,
    S1EndpointConfig, S1Watchdog, VecAlertSink, WatchdogAction, WatchdogAlert, WatchdogClassifier,
    WatchdogConfig, WatchdogState,
};
use autorouter::Autorouter;
use std::collections::BTreeMap;

struct MockProber {
    results: BTreeMap<String, ProbeResult>,
}

impl MockProber {
    fn new() -> Self {
        Self {
            results: BTreeMap::new(),
        }
    }

    fn set(&mut self, id: &str, res: ProbeResult) {
        self.results.insert(id.to_owned(), res);
    }
}

impl HealthProber for MockProber {
    fn probe(&mut self, endpoint_id: &str) -> ProbeResult {
        self.results
            .get(endpoint_id)
            .copied()
            .unwrap_or(ProbeResult {
                healthy: false,
                latency_ms: None,
                reported_plane: DevicePlane::CpuFast,
            })
    }
}

struct MockRestarter {
    succeed: bool,
    calls: Vec<String>,
}

impl MockRestarter {
    fn new(succeed: bool) -> Self {
        Self {
            succeed,
            calls: Vec::new(),
        }
    }
}

impl EndpointRestarter for MockRestarter {
    fn restart(&mut self, endpoint_id: &str) -> bool {
        self.calls.push(endpoint_id.to_owned());
        self.succeed
    }
}

struct MockEndpointClient {
    responses: BTreeMap<String, S1Classification>,
}

impl EndpointClassifier for MockEndpointClient {
    fn classify_on(
        &self,
        endpoint_id: &str,
        _req: &RouteRequest,
        params: ClassifierCallParams,
    ) -> Result<S1Classification, S1Error> {
        assert!(!params.enable_thinking);
        assert_eq!(params.reasoning_effort, ThinkingEffort::None);
        self.responses
            .get(endpoint_id)
            .copied()
            .ok_or(S1Error::Unavailable)
    }
}

#[test]
fn three_failures_trigger_exponential_backoff_and_seamlessly_fallback_to_rung2() {
    let mut wd = S1Watchdog::new(WatchdogConfig::default());
    let mut prober = MockProber::new();
    let mut restarter = MockRestarter::new(true);
    let mut alerts = VecAlertSink::default();

    prober.set(
        "s1-cpu-primary",
        ProbeResult {
            healthy: false,
            latency_ms: None,
            reported_plane: DevicePlane::CpuFast,
        },
    );

    // Failures 1 & 2: below threshold (3) -> NoOp.
    assert_eq!(
        wd.tick(10, &mut prober, &mut restarter, &mut alerts),
        WatchdogAction::NoOp
    );
    assert_eq!(
        wd.tick(20, &mut prober, &mut restarter, &mut alerts),
        WatchdogAction::NoOp
    );

    // Failure 3 at t=30: triggers restart #1 with 5s backoff.
    assert_eq!(
        wd.tick(30, &mut prober, &mut restarter, &mut alerts),
        WatchdogAction::RestartTriggered {
            endpoint_id: "s1-cpu-primary".to_owned(),
            backoff_s: 5,
        }
    );
    assert_eq!(wd.state(), WatchdogState::RestartingPrimary);
    assert!(wd.active_endpoint_id().is_none());

    // While restarting, Autorouter seamlessly falls to Rung 2 without blocking,
    // and Diary turns still fail closed to local_only=true.
    let router = Autorouter::default();
    let client = MockEndpointClient {
        responses: BTreeMap::new(),
    };
    let adapter = WatchdogClassifier {
        watchdog: &wd,
        client: &client,
    };
    let queue = StaticQueueDepth(QueueSnapshot::default());
    let policy = DefaultThinkingPolicy;
    let mut rmetrics = RouterMetrics::new();

    let code_req = RouteRequest {
        features: extract_features("Debug this panic traceback."),
        ..RouteRequest::default()
    };
    let plan = router.route(&code_req, &adapter, &queue, &policy, &mut rmetrics);
    assert_eq!(plan.audit.rung, Rung::Rung2);
    assert_eq!(plan.audit.reason_code, ReasonCode::Rung2S1Unavailable);

    let diary_req = RouteRequest {
        features: extract_features("Summarize the diary."),
        project: ProjectContext {
            is_diary: true,
            ..ProjectContext::default()
        },
        allow_cloud_fallback: true,
        ..RouteRequest::default()
    };
    let diary_plan = router.route(&diary_req, &adapter, &queue, &policy, &mut rmetrics);
    assert!(diary_plan.local_only);
    assert_eq!(diary_plan.category, Category::DiaryPrivate);

    // Backoff enforced at t=32 (< 35).
    assert_eq!(
        wd.tick(32, &mut prober, &mut restarter, &mut alerts),
        WatchdogAction::BackoffWait {
            endpoint_id: "s1-cpu-primary".to_owned(),
            retry_at_s: 35,
        }
    );

    // Exponential schedule: 15s, 30s, 60s, capped at 60s.
    assert_eq!(
        wd.tick(35, &mut prober, &mut restarter, &mut alerts),
        WatchdogAction::RestartTriggered {
            endpoint_id: "s1-cpu-primary".to_owned(),
            backoff_s: 15,
        }
    );
    assert_eq!(
        wd.tick(50, &mut prober, &mut restarter, &mut alerts),
        WatchdogAction::RestartTriggered {
            endpoint_id: "s1-cpu-primary".to_owned(),
            backoff_s: 30,
        }
    );
    assert_eq!(
        wd.tick(80, &mut prober, &mut restarter, &mut alerts),
        WatchdogAction::RestartTriggered {
            endpoint_id: "s1-cpu-primary".to_owned(),
            backoff_s: 60,
        }
    );
    assert_eq!(
        wd.tick(140, &mut prober, &mut restarter, &mut alerts),
        WatchdogAction::RestartTriggered {
            endpoint_id: "s1-cpu-primary".to_owned(),
            backoff_s: 60,
        }
    );
    assert_eq!(wd.metrics().restarts_total, 5);
}

#[test]
fn rolling_p95_latency_breach_triggers_recovery_even_when_health_ok() {
    let mut wd = S1Watchdog::new(WatchdogConfig::default());
    let mut prober = MockProber::new();
    let mut restarter = MockRestarter::new(true);
    let mut alerts = VecAlertSink::default();

    prober.set(
        "s1-cpu-primary",
        ProbeResult {
            healthy: true,
            latency_ms: Some(320),
            reported_plane: DevicePlane::CpuFast,
        },
    );

    // Seed 19 slow calls; 20th tick fills the 20-call window with p95=320ms > 250ms.
    for _ in 0..19 {
        wd.record_primary_call_latency(320);
    }
    let action = wd.tick(100, &mut prober, &mut restarter, &mut alerts);
    assert_eq!(
        action,
        WatchdogAction::RestartTriggered {
            endpoint_id: "s1-cpu-primary".to_owned(),
            backoff_s: 5,
        }
    );
    assert!(alerts.alerts.iter().any(|a| matches!(
        a,
        WatchdogAlert::PrimaryLatencyBreach {
            rolling_p95_ms: 320,
            threshold_ms: 250,
            ..
        }
    )));
}

#[test]
fn failover_to_npu_backup_and_automatic_failback_on_primary_recovery() {
    let cfg = WatchdogConfig {
        endpoints: vec![
            S1EndpointConfig {
                endpoint_id: "s1-cpu-primary".to_owned(),
                role: EndpointRole::Primary,
                configured_plane: DevicePlane::CpuFast,
            },
            S1EndpointConfig {
                endpoint_id: "s1-npu-backup".to_owned(),
                role: EndpointRole::Backup,
                configured_plane: DevicePlane::Rock5bNpu,
            },
        ],
        ..WatchdogConfig::default()
    };
    let mut wd = S1Watchdog::new(cfg);
    let mut prober = MockProber::new();
    let mut restarter = MockRestarter::new(true);
    let mut alerts = VecAlertSink::default();

    prober.set(
        "s1-cpu-primary",
        ProbeResult {
            healthy: false,
            latency_ms: None,
            reported_plane: DevicePlane::CpuFast,
        },
    );
    prober.set(
        "s1-npu-backup",
        ProbeResult {
            healthy: true,
            latency_ms: Some(65),
            reported_plane: DevicePlane::Rock5bNpu,
        },
    );

    let _ = wd.tick(10, &mut prober, &mut restarter, &mut alerts);
    let _ = wd.tick(20, &mut prober, &mut restarter, &mut alerts);
    let action = wd.tick(30, &mut prober, &mut restarter, &mut alerts);
    assert_eq!(
        action,
        WatchdogAction::FailoverToBackup {
            from_endpoint_id: "s1-cpu-primary".to_owned(),
            to_endpoint_id: "s1-npu-backup".to_owned(),
        }
    );
    assert_eq!(wd.state(), WatchdogState::FailedOverToBackup);
    assert_eq!(wd.active_endpoint_id(), Some("s1-npu-backup"));

    // Verify WatchdogClassifier routes Rung 1 calls to the backup endpoint while failed over.
    let mut responses = BTreeMap::new();
    responses.insert(
        "s1-npu-backup".to_owned(),
        S1Classification {
            category: Category::Planning,
            confidence: 0.93,
            latency_ms: 65,
        },
    );
    let client = MockEndpointClient { responses };
    let adapter = WatchdogClassifier {
        watchdog: &wd,
        client: &client,
    };
    let router = Autorouter::default();
    let queue = StaticQueueDepth(QueueSnapshot::default());
    let policy = DefaultThinkingPolicy;
    let mut rmetrics = RouterMetrics::new();
    let req = RouteRequest {
        features: extract_features("Design a migration roadmap."),
        ..RouteRequest::default()
    };
    let plan = router.route(&req, &adapter, &queue, &policy, &mut rmetrics);
    assert_eq!(plan.audit.rung, Rung::Rung1);
    assert_eq!(plan.category, Category::Planning);

    // Primary recovers: needs 2 consecutive healthy probes to fail back.
    prober.set(
        "s1-cpu-primary",
        ProbeResult {
            healthy: true,
            latency_ms: Some(55),
            reported_plane: DevicePlane::CpuFast,
        },
    );
    assert_eq!(
        wd.tick(40, &mut prober, &mut restarter, &mut alerts),
        WatchdogAction::NoOp
    );
    assert_eq!(wd.active_endpoint_id(), Some("s1-npu-backup"));

    assert_eq!(
        wd.tick(50, &mut prober, &mut restarter, &mut alerts),
        WatchdogAction::FailbackToPrimary {
            from_endpoint_id: "s1-npu-backup".to_owned(),
            to_endpoint_id: "s1-cpu-primary".to_owned(),
        }
    );
    assert_eq!(wd.state(), WatchdogState::HealthyPrimary);
    assert_eq!(wd.active_endpoint_id(), Some("s1-cpu-primary"));
    assert_eq!(wd.metrics().failovers_total, 1);
    assert_eq!(wd.metrics().failbacks_total, 1);
}

#[test]
fn cpu_only_residency_rejects_gpu_endpoints_at_config_and_runtime() {
    // Config-time rejection: SyclMain primary is rejected; CpuFast backup is promoted.
    let cfg = WatchdogConfig {
        endpoints: vec![
            S1EndpointConfig {
                endpoint_id: "bad-gpu-s1".to_owned(),
                role: EndpointRole::Primary,
                configured_plane: DevicePlane::SyclMain,
            },
            S1EndpointConfig {
                endpoint_id: "safe-cpu-s1".to_owned(),
                role: EndpointRole::Backup,
                configured_plane: DevicePlane::CpuFast,
            },
        ],
        ..WatchdogConfig::default()
    };
    let wd_cfg = S1Watchdog::new(cfg);
    assert_eq!(wd_cfg.active_endpoint_id(), Some("safe-cpu-s1"));
    assert_eq!(wd_cfg.metrics().cpu_residency_violations_total, 1);

    // Runtime rejection: primary unexpectedly reports SyclMain -> immediate violation + recovery.
    let mut wd_rt = S1Watchdog::new(WatchdogConfig::default());
    let mut prober = MockProber::new();
    let mut restarter = MockRestarter::new(true);
    let mut alerts = VecAlertSink::default();

    prober.set(
        "s1-cpu-primary",
        ProbeResult {
            healthy: true,
            latency_ms: Some(40),
            reported_plane: DevicePlane::SyclMain,
        },
    );
    let action = wd_rt.tick(10, &mut prober, &mut restarter, &mut alerts);
    assert!(matches!(action, WatchdogAction::RestartTriggered { .. }));
    assert!(wd_rt.active_endpoint_id().is_none());
    assert_eq!(wd_rt.metrics().cpu_residency_violations_total, 1);
    assert!(alerts.alerts.iter().any(|a| matches!(
        a,
        WatchdogAlert::CpuResidencyViolation {
            reported_plane: DevicePlane::SyclMain,
            ..
        }
    )));

    // Metrics must serialize cleanly to JSON (counts-only).
    let json = serde_json::to_string(&wd_rt.metrics());
    assert!(json.is_ok());
}

#[test]
fn config_time_gpu_rejection_emits_alert_even_when_flag_false_and_gpu_only_fails_closed() {
    // Even if cpu_only_required is set to false, GPU planes are STILL rejected unconditionally.
    let cfg = WatchdogConfig {
        cpu_only_required: false,
        endpoints: vec![
            S1EndpointConfig {
                endpoint_id: "gpu-main".to_owned(),
                role: EndpointRole::Primary,
                configured_plane: DevicePlane::SyclMain,
            },
            S1EndpointConfig {
                endpoint_id: "gpu-card1".to_owned(),
                role: EndpointRole::Backup,
                configured_plane: DevicePlane::SyclCard1,
            },
        ],
        ..WatchdogConfig::default()
    };
    let mut wd = S1Watchdog::new(cfg);
    assert_eq!(wd.state(), WatchdogState::DegradedAllDown);
    assert!(wd.active_endpoint_id().is_none());
    assert_eq!(wd.metrics().cpu_residency_violations_total, 2);

    let mut prober = MockProber::new();
    let mut restarter = MockRestarter::new(true);
    let mut alerts = VecAlertSink::default();
    let _ = wd.tick(10, &mut prober, &mut restarter, &mut alerts);

    let violations = alerts
        .alerts
        .iter()
        .filter(|a| matches!(a, WatchdogAlert::CpuResidencyViolation { .. }))
        .count();
    assert_eq!(violations, 2);
}

#[test]
fn active_backup_is_reprobed_every_tick_while_primary_recovers() {
    let cfg = WatchdogConfig {
        endpoints: vec![
            S1EndpointConfig {
                endpoint_id: "s1-cpu-primary".to_owned(),
                role: EndpointRole::Primary,
                configured_plane: DevicePlane::CpuFast,
            },
            S1EndpointConfig {
                endpoint_id: "s1-npu-backup".to_owned(),
                role: EndpointRole::Backup,
                configured_plane: DevicePlane::Rock5bNpu,
            },
        ],
        ..WatchdogConfig::default()
    };
    let mut wd = S1Watchdog::new(cfg);
    let mut prober = MockProber::new();
    let mut restarter = MockRestarter::new(true);
    let mut alerts = VecAlertSink::default();

    // Fail over to backup.
    prober.set(
        "s1-cpu-primary",
        ProbeResult {
            healthy: false,
            latency_ms: None,
            reported_plane: DevicePlane::CpuFast,
        },
    );
    prober.set(
        "s1-npu-backup",
        ProbeResult {
            healthy: true,
            latency_ms: Some(60),
            reported_plane: DevicePlane::Rock5bNpu,
        },
    );
    let _ = wd.tick(10, &mut prober, &mut restarter, &mut alerts);
    let _ = wd.tick(20, &mut prober, &mut restarter, &mut alerts);
    let _ = wd.tick(30, &mut prober, &mut restarter, &mut alerts);
    assert_eq!(wd.state(), WatchdogState::FailedOverToBackup);
    assert_eq!(wd.active_endpoint_id(), Some("s1-npu-backup"));

    // Now primary passes its FIRST healthy probe, while backup violates GPU residency!
    prober.set(
        "s1-cpu-primary",
        ProbeResult {
            healthy: true,
            latency_ms: Some(50),
            reported_plane: DevicePlane::CpuFast,
        },
    );
    prober.set(
        "s1-npu-backup",
        ProbeResult {
            healthy: true,
            latency_ms: Some(40),
            reported_plane: DevicePlane::SyclMain,
        },
    );
    let _ = wd.tick(40, &mut prober, &mut restarter, &mut alerts);
    // Backup MUST be dropped immediately on tick 40 (never kept active during primary recovery).
    assert!(wd.active_endpoint_id().is_none());
    assert!(alerts.alerts.iter().any(|a| matches!(
        a,
        WatchdogAlert::CpuResidencyViolation {
            endpoint_id,
            reported_plane: DevicePlane::SyclMain,
        } if endpoint_id == "s1-npu-backup"
    )));
}
