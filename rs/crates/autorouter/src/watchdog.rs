//! System 1 CPU-only watchdog & automatic failover/recovery supervisor (PR3, §6.2 & §9.2).
//!
//! Core invariants:
//! 1. **Never disables System 1 permanently:** on consecutive health failures or rolling p95
//!    latency breach, restarts primary with exponential backoff (`5s -> 15s -> 30s -> 60s` cap)
//!    and/or fails over to a healthy backup CPU/NPU endpoint, then auto-fails back on recovery.
//! 2. **CPU/NPU-only residency:** System 1 NEVER runs on `SyclMain` or `SyclCard1`. Any endpoint
//!    configured on or reporting a GPU plane is rejected and emits a counted residency violation.
//! 3. **Counts-only telemetry:** zero turn text, zero hard-coded model names, zero network/process
//!    side-effects inside the pure state machine (injected via traits for deterministic testing).

use crate::types::{
    ClassifierCallParams, DevicePlane, RouteRequest, S1Classification, S1Error, SystemOneClassifier,
};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// Default health-probe cadence in seconds (§6.2: every 10 s).
pub const DEFAULT_PROBE_INTERVAL_S: u32 = 10;
/// Default consecutive failed probes before recovery triggers (§6.2: 3).
pub const DEFAULT_UNHEALTHY_THRESHOLD: u8 = 3;
/// Default rolling p95 latency ceiling in milliseconds (§6.2: > 250 ms over 20 calls).
pub const DEFAULT_P95_THRESHOLD_MS: u32 = 250;
/// Default rolling latency sample window (§6.2: 20 calls).
pub const DEFAULT_LATENCY_WINDOW: usize = 20;
/// Default consecutive healthy probes required to fail back to primary.
pub const DEFAULT_RECOVERY_HEALTHY_PROBES: u8 = 2;
/// Default exponential restart backoff schedule in seconds (§6.2: 5, 15, 30, cap 60).
pub const DEFAULT_BACKOFF_SCHEDULE_S: [u32; 4] = [5, 15, 30, 60];

/// Role of a System 1 decision endpoint in the watchdog pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndpointRole {
    Primary,
    Backup,
}

/// Logical config entry for one System 1 decision endpoint (no hard-coded model names).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct S1EndpointConfig {
    pub endpoint_id: String,
    pub role: EndpointRole,
    pub configured_plane: DevicePlane,
}

/// Configuration for `S1Watchdog`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchdogConfig {
    pub probe_interval_s: u32,
    pub unhealthy_threshold: u8,
    pub p95_latency_threshold_ms: u32,
    pub latency_window: usize,
    pub recovery_healthy_probes: u8,
    pub restart_backoff_s: Vec<u32>,
    /// Enforces that System 1 stays strictly on CPU/NPU planes (never `SyclMain` / `SyclCard1`).
    pub cpu_only_required: bool,
    pub endpoints: Vec<S1EndpointConfig>,
}

impl Default for WatchdogConfig {
    fn default() -> Self {
        Self {
            probe_interval_s: DEFAULT_PROBE_INTERVAL_S,
            unhealthy_threshold: DEFAULT_UNHEALTHY_THRESHOLD,
            p95_latency_threshold_ms: DEFAULT_P95_THRESHOLD_MS,
            latency_window: DEFAULT_LATENCY_WINDOW,
            recovery_healthy_probes: DEFAULT_RECOVERY_HEALTHY_PROBES,
            restart_backoff_s: DEFAULT_BACKOFF_SCHEDULE_S.to_vec(),
            cpu_only_required: true,
            endpoints: vec![S1EndpointConfig {
                endpoint_id: "s1-cpu-primary".to_owned(),
                role: EndpointRole::Primary,
                configured_plane: DevicePlane::CpuFast,
            }],
        }
    }
}

/// Returns true if `plane` is allowed for System 1.
///
/// Hard invariant: `SyclMain` and `SyclCard1` are ALWAYS rejected regardless of config so
/// System 1 can never touch the main GPU slots.
#[must_use]
pub const fn is_s1_plane_allowed(plane: DevicePlane, _cpu_only_required: bool) -> bool {
    !matches!(plane, DevicePlane::SyclMain | DevicePlane::SyclCard1)
}

/// Health-probe observation returned by a `HealthProber`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeResult {
    pub healthy: bool,
    pub latency_ms: Option<u32>,
    pub reported_plane: DevicePlane,
}

/// Current operational state of the System 1 watchdog.
///
/// Notice there is intentionally NO `Disabled` variant: System 1 is never turned off permanently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchdogState {
    HealthyPrimary,
    RestartingPrimary,
    FailedOverToBackup,
    DegradedAllDown,
}

/// Discrete action taken on a watchdog tick.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchdogAction {
    NoOp,
    RestartTriggered {
        endpoint_id: String,
        backoff_s: u32,
    },
    FailoverToBackup {
        from_endpoint_id: String,
        to_endpoint_id: String,
    },
    FailbackToPrimary {
        from_endpoint_id: String,
        to_endpoint_id: String,
    },
    BackoffWait {
        endpoint_id: String,
        retry_at_s: u64,
    },
}

/// Counts-only structured alert events emitted by the watchdog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchdogAlert {
    PrimaryUnhealthy {
        endpoint_id: String,
        consecutive_failures: u8,
    },
    PrimaryLatencyBreach {
        endpoint_id: String,
        rolling_p95_ms: u32,
        threshold_ms: u32,
    },
    CpuResidencyViolation {
        endpoint_id: String,
        reported_plane: DevicePlane,
    },
    FailoverActivated {
        active_endpoint_id: String,
    },
    PrimaryRecovered {
        active_endpoint_id: String,
    },
    AllEndpointsDown,
}

/// Trait for probing a System 1 endpoint's `/health` status.
pub trait HealthProber {
    fn probe(&mut self, endpoint_id: &str) -> ProbeResult;
}

/// Trait for triggering a restart of a System 1 endpoint (e.g., systemd/container restart).
pub trait EndpointRestarter {
    fn restart(&mut self, endpoint_id: &str) -> bool;
}

/// Trait for receiving counts-only watchdog alerts (never raw turn text).
pub trait WatchdogAlertSink {
    fn emit(&mut self, alert: WatchdogAlert);
}

/// In-memory alert recorder for tests and shadow telemetry.
#[derive(Debug, Clone, Default)]
pub struct VecAlertSink {
    pub alerts: Vec<WatchdogAlert>,
}

impl WatchdogAlertSink for VecAlertSink {
    fn emit(&mut self, alert: WatchdogAlert) {
        self.alerts.push(alert);
    }
}

/// Counts-only watchdog metrics snapshot (JSON-serializable, zero turn text).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchdogMetrics {
    pub state: WatchdogState,
    pub active_endpoint_id: Option<String>,
    pub probes_total: u64,
    pub restarts_total: u64,
    pub restart_failures_total: u64,
    pub failovers_total: u64,
    pub failbacks_total: u64,
    pub cpu_residency_violations_total: u64,
    pub consecutive_primary_failures: u8,
    pub primary_rolling_p95_ms: u32,
}

/// Deterministic System 1 CPU watchdog state machine.
#[derive(Debug, Clone)]
pub struct S1Watchdog {
    config: WatchdogConfig,
    primary_id: Option<String>,
    backup_ids: Vec<String>,
    state: WatchdogState,
    active_endpoint_id: Option<String>,
    consecutive_primary_failures: u8,
    consecutive_primary_recoveries: u8,
    backoff_step: usize,
    next_restart_allowed_s: u64,
    primary_latencies_ms: VecDeque<u32>,
    probes_total: u64,
    restarts_total: u64,
    restart_failures_total: u64,
    failovers_total: u64,
    failbacks_total: u64,
    cpu_residency_violations_total: u64,
    pending_config_alerts: Vec<WatchdogAlert>,
}

impl S1Watchdog {
    /// Construct a watchdog from config, rejecting any GPU endpoints and queuing
    /// `CpuResidencyViolation` alerts to be emitted on the first tick (or via `drain_config_alerts`).
    #[must_use]
    pub fn new(config: WatchdogConfig) -> Self {
        let mut primary_id: Option<String> = None;
        let mut backup_ids: Vec<String> = Vec::new();
        let mut violations: u64 = 0;
        let mut pending_config_alerts: Vec<WatchdogAlert> = Vec::new();

        for ep in &config.endpoints {
            if !is_s1_plane_allowed(ep.configured_plane, config.cpu_only_required) {
                violations = violations.saturating_add(1);
                pending_config_alerts.push(WatchdogAlert::CpuResidencyViolation {
                    endpoint_id: ep.endpoint_id.clone(),
                    reported_plane: ep.configured_plane,
                });
                continue;
            }
            match ep.role {
                EndpointRole::Primary if primary_id.is_none() => {
                    primary_id = Some(ep.endpoint_id.clone());
                }
                EndpointRole::Primary | EndpointRole::Backup => {
                    backup_ids.push(ep.endpoint_id.clone());
                }
            }
        }

        let (state, active_endpoint_id) = if let Some(ref pid) = primary_id {
            (WatchdogState::HealthyPrimary, Some(pid.clone()))
        } else if let Some(first_backup) = backup_ids.first() {
            (
                WatchdogState::FailedOverToBackup,
                Some(first_backup.clone()),
            )
        } else {
            (WatchdogState::DegradedAllDown, None)
        };

        Self {
            config,
            primary_id,
            backup_ids,
            state,
            active_endpoint_id,
            consecutive_primary_failures: 0,
            consecutive_primary_recoveries: 0,
            backoff_step: 0,
            next_restart_allowed_s: 0,
            primary_latencies_ms: VecDeque::new(),
            probes_total: 0,
            restarts_total: 0,
            restart_failures_total: 0,
            failovers_total: 0,
            failbacks_total: 0,
            cpu_residency_violations_total: violations,
            pending_config_alerts,
        }
    }

    /// Drain any config-time alerts (e.g. rejected GPU endpoints) before the first tick.
    pub fn drain_config_alerts(&mut self) -> Vec<WatchdogAlert> {
        std::mem::take(&mut self.pending_config_alerts)
    }

    /// Currently active endpoint ID for Rung 1 calls, or `None` while restarting/all-down.
    #[must_use]
    pub fn active_endpoint_id(&self) -> Option<&str> {
        self.active_endpoint_id.as_deref()
    }

    /// Current watchdog state.
    #[must_use]
    pub const fn state(&self) -> WatchdogState {
        self.state
    }

    /// Record an observed Rung 1 classifier call latency (ms) on the primary endpoint.
    pub fn record_primary_call_latency(&mut self, latency_ms: u32) {
        let cap = self.config.latency_window.max(1);
        if self.primary_latencies_ms.len() >= cap {
            let _ = self.primary_latencies_ms.pop_front();
        }
        self.primary_latencies_ms.push_back(latency_ms);
    }

    /// Rolling p95 latency (ms) over the primary latency window.
    #[must_use]
    pub fn primary_rolling_p95_ms(&self) -> u32 {
        if self.primary_latencies_ms.is_empty() {
            return 0;
        }
        let mut sorted: Vec<u32> = self.primary_latencies_ms.iter().copied().collect();
        sorted.sort_unstable();
        let len = sorted.len();
        let idx = ((len.saturating_mul(95)).saturating_add(99) / 100).saturating_sub(1);
        sorted.get(idx).copied().unwrap_or(0)
    }

    /// Counts-only metrics snapshot (JSON-serializable).
    #[must_use]
    pub fn metrics(&self) -> WatchdogMetrics {
        WatchdogMetrics {
            state: self.state,
            active_endpoint_id: self.active_endpoint_id.clone(),
            probes_total: self.probes_total,
            restarts_total: self.restarts_total,
            restart_failures_total: self.restart_failures_total,
            failovers_total: self.failovers_total,
            failbacks_total: self.failbacks_total,
            cpu_residency_violations_total: self.cpu_residency_violations_total,
            consecutive_primary_failures: self.consecutive_primary_failures,
            primary_rolling_p95_ms: self.primary_rolling_p95_ms(),
        }
    }

    /// Run one deterministic watchdog supervision tick at monotonic timestamp `now_s`.
    pub fn tick<P, R, A>(
        &mut self,
        now_s: u64,
        prober: &mut P,
        restarter: &mut R,
        alerts: &mut A,
    ) -> WatchdogAction
    where
        P: HealthProber,
        R: EndpointRestarter,
        A: WatchdogAlertSink,
    {
        for alert in self.drain_config_alerts() {
            alerts.emit(alert);
        }

        let Some(primary_id) = self.primary_id.clone() else {
            // No valid primary configured; keep any healthy backup active.
            return self.ensure_backup_or_degraded(prober, alerts, "none");
        };

        // Always re-probe the active backup while failed over so a dead or GPU-violating
        // backup is dropped immediately even if primary is mid-recovery or sub-threshold.
        if self.state == WatchdogState::FailedOverToBackup {
            self.verify_active_backup(prober, alerts);
        }

        self.probes_total = self.probes_total.saturating_add(1);
        let probe = prober.probe(&primary_id);

        // Enforce CPU/NPU-only residency at runtime too.
        let plane_ok = is_s1_plane_allowed(probe.reported_plane, self.config.cpu_only_required);
        if !plane_ok {
            self.cpu_residency_violations_total =
                self.cpu_residency_violations_total.saturating_add(1);
            alerts.emit(WatchdogAlert::CpuResidencyViolation {
                endpoint_id: primary_id.clone(),
                reported_plane: probe.reported_plane,
            });
        }

        if probe.healthy && plane_ok {
            if let Some(ms) = probe.latency_ms {
                self.record_primary_call_latency(ms);
            }
            let p95 = self.primary_rolling_p95_ms();
            let window_full = self.primary_latencies_ms.len() >= self.config.latency_window.max(1);
            let latency_breached = window_full && p95 > self.config.p95_latency_threshold_ms;

            if latency_breached {
                alerts.emit(WatchdogAlert::PrimaryLatencyBreach {
                    endpoint_id: primary_id.clone(),
                    rolling_p95_ms: p95,
                    threshold_ms: self.config.p95_latency_threshold_ms,
                });
                self.consecutive_primary_recoveries = 0;
                return self.handle_primary_degraded(now_s, &primary_id, prober, restarter, alerts);
            }

            // Primary is healthy and within latency budget.
            self.consecutive_primary_failures = 0;
            if self.state == WatchdogState::HealthyPrimary {
                self.backoff_step = 0;
                return WatchdogAction::NoOp;
            }

            self.consecutive_primary_recoveries =
                self.consecutive_primary_recoveries.saturating_add(1);
            let needed = self.config.recovery_healthy_probes.max(1);
            if self.consecutive_primary_recoveries >= needed {
                let prev = self
                    .active_endpoint_id
                    .clone()
                    .unwrap_or_else(|| "none".to_owned());
                self.state = WatchdogState::HealthyPrimary;
                self.active_endpoint_id = Some(primary_id.clone());
                self.backoff_step = 0;
                self.consecutive_primary_recoveries = 0;
                self.failbacks_total = self.failbacks_total.saturating_add(1);
                alerts.emit(WatchdogAlert::PrimaryRecovered {
                    active_endpoint_id: primary_id.clone(),
                });
                return WatchdogAction::FailbackToPrimary {
                    from_endpoint_id: prev,
                    to_endpoint_id: primary_id,
                };
            }
            return WatchdogAction::NoOp;
        }

        // Primary probe failed or violated CPU residency.
        self.consecutive_primary_recoveries = 0;
        self.consecutive_primary_failures = self.consecutive_primary_failures.saturating_add(1);
        let threshold = self.config.unhealthy_threshold.max(1);

        if self.consecutive_primary_failures < threshold && plane_ok {
            return WatchdogAction::NoOp;
        }

        alerts.emit(WatchdogAlert::PrimaryUnhealthy {
            endpoint_id: primary_id.clone(),
            consecutive_failures: self.consecutive_primary_failures,
        });

        self.handle_primary_degraded(now_s, &primary_id, prober, restarter, alerts)
    }

    fn handle_primary_degraded<P, R, A>(
        &mut self,
        now_s: u64,
        primary_id: &str,
        prober: &mut P,
        restarter: &mut R,
        alerts: &mut A,
    ) -> WatchdogAction
    where
        P: HealthProber,
        R: EndpointRestarter,
        A: WatchdogAlertSink,
    {
        // Step 1: Try to fail over to a healthy backup CPU/NPU endpoint immediately so traffic stays up.
        if let Some(backup_id) = self.find_healthy_backup(prober, alerts) {
            let already_on_backup = self.active_endpoint_id.as_deref() == Some(backup_id.as_str());
            if !already_on_backup {
                let from_id = self
                    .active_endpoint_id
                    .clone()
                    .unwrap_or_else(|| primary_id.to_owned());
                self.active_endpoint_id = Some(backup_id.clone());
                self.state = WatchdogState::FailedOverToBackup;
                self.failovers_total = self.failovers_total.saturating_add(1);
                alerts.emit(WatchdogAlert::FailoverActivated {
                    active_endpoint_id: backup_id.clone(),
                });
                // Best-effort background restart of primary while serving traffic on backup;
                // the primary FailoverToBackup action takes precedence as this tick's return value.
                let _ = self.maybe_restart_primary(now_s, primary_id, restarter);
                return WatchdogAction::FailoverToBackup {
                    from_endpoint_id: from_id,
                    to_endpoint_id: backup_id,
                };
            }
            // Already serving on healthy backup; keep nudging primary restart on backoff schedule.
            return self.maybe_restart_primary(now_s, primary_id, restarter);
        }

        // Step 2: No healthy backup available -> restart primary on exponential backoff,
        // clearing active_endpoint_id so Autorouter immediately uses Rung 2 (< 2 ms) instead of blocking.
        self.active_endpoint_id = None;
        let action = self.maybe_restart_primary(now_s, primary_id, restarter);
        if matches!(action, WatchdogAction::RestartTriggered { .. }) {
            self.state = WatchdogState::RestartingPrimary;
        } else {
            self.state = WatchdogState::DegradedAllDown;
            alerts.emit(WatchdogAlert::AllEndpointsDown);
        }
        action
    }

    fn verify_active_backup<P, A>(&mut self, prober: &mut P, alerts: &mut A)
    where
        P: HealthProber,
        A: WatchdogAlertSink,
    {
        let Some(active_id) = self.active_endpoint_id.clone() else {
            return;
        };
        let res = prober.probe(&active_id);
        let plane_ok = is_s1_plane_allowed(res.reported_plane, self.config.cpu_only_required);
        if !plane_ok {
            self.cpu_residency_violations_total =
                self.cpu_residency_violations_total.saturating_add(1);
            alerts.emit(WatchdogAlert::CpuResidencyViolation {
                endpoint_id: active_id,
                reported_plane: res.reported_plane,
            });
            self.active_endpoint_id = None;
            self.state = WatchdogState::DegradedAllDown;
            return;
        }
        if !res.healthy {
            self.active_endpoint_id = None;
            self.state = WatchdogState::DegradedAllDown;
        }
    }

    fn ensure_backup_or_degraded<P, A>(
        &mut self,
        prober: &mut P,
        alerts: &mut A,
        from_id: &str,
    ) -> WatchdogAction
    where
        P: HealthProber,
        A: WatchdogAlertSink,
    {
        // Prefer keeping the currently active backup sticky if it is still healthy and allowed.
        if let Some(cur_id) = self.active_endpoint_id.clone() {
            if self.backup_ids.contains(&cur_id) {
                let res = prober.probe(&cur_id);
                let plane_ok =
                    is_s1_plane_allowed(res.reported_plane, self.config.cpu_only_required);
                if !plane_ok {
                    self.cpu_residency_violations_total =
                        self.cpu_residency_violations_total.saturating_add(1);
                    alerts.emit(WatchdogAlert::CpuResidencyViolation {
                        endpoint_id: cur_id,
                        reported_plane: res.reported_plane,
                    });
                    self.active_endpoint_id = None;
                } else if res.healthy {
                    self.state = WatchdogState::FailedOverToBackup;
                    return WatchdogAction::NoOp;
                } else {
                    self.active_endpoint_id = None;
                }
            }
        }

        if let Some(backup_id) = self.find_healthy_backup(prober, alerts) {
            self.active_endpoint_id = Some(backup_id.clone());
            self.state = WatchdogState::FailedOverToBackup;
            self.failovers_total = self.failovers_total.saturating_add(1);
            alerts.emit(WatchdogAlert::FailoverActivated {
                active_endpoint_id: backup_id.clone(),
            });
            return WatchdogAction::FailoverToBackup {
                from_endpoint_id: from_id.to_owned(),
                to_endpoint_id: backup_id,
            };
        }
        self.active_endpoint_id = None;
        self.state = WatchdogState::DegradedAllDown;
        alerts.emit(WatchdogAlert::AllEndpointsDown);
        WatchdogAction::NoOp
    }

    fn find_healthy_backup<P, A>(&mut self, prober: &mut P, alerts: &mut A) -> Option<String>
    where
        P: HealthProber,
        A: WatchdogAlertSink,
    {
        let backups = self.backup_ids.clone();
        for bid in backups {
            let res = prober.probe(&bid);
            let plane_ok = is_s1_plane_allowed(res.reported_plane, self.config.cpu_only_required);
            if !plane_ok {
                self.cpu_residency_violations_total =
                    self.cpu_residency_violations_total.saturating_add(1);
                alerts.emit(WatchdogAlert::CpuResidencyViolation {
                    endpoint_id: bid,
                    reported_plane: res.reported_plane,
                });
                continue;
            }
            if res.healthy {
                return Some(bid);
            }
        }
        None
    }

    fn maybe_restart_primary<R: EndpointRestarter>(
        &mut self,
        now_s: u64,
        primary_id: &str,
        restarter: &mut R,
    ) -> WatchdogAction {
        if now_s < self.next_restart_allowed_s {
            return WatchdogAction::BackoffWait {
                endpoint_id: primary_id.to_owned(),
                retry_at_s: self.next_restart_allowed_s,
            };
        }

        let backoff_s = self.current_backoff_s();
        self.next_restart_allowed_s = now_s.saturating_add(u64::from(backoff_s));
        let max_step = self.config.restart_backoff_s.len().saturating_sub(1);
        if self.backoff_step < max_step {
            self.backoff_step = self.backoff_step.saturating_add(1);
        }

        self.primary_latencies_ms.clear();
        if restarter.restart(primary_id) {
            self.restarts_total = self.restarts_total.saturating_add(1);
            WatchdogAction::RestartTriggered {
                endpoint_id: primary_id.to_owned(),
                backoff_s,
            }
        } else {
            self.restart_failures_total = self.restart_failures_total.saturating_add(1);
            WatchdogAction::BackoffWait {
                endpoint_id: primary_id.to_owned(),
                retry_at_s: self.next_restart_allowed_s,
            }
        }
    }

    fn current_backoff_s(&self) -> u32 {
        self.config
            .restart_backoff_s
            .get(self.backoff_step)
            .or_else(|| self.config.restart_backoff_s.last())
            .copied()
            .unwrap_or(60)
            .max(1)
    }
}

/// Trait dispatching a Rung 1 classification call to a specific endpoint ID.
pub trait EndpointClassifier {
    fn classify_on(
        &self,
        endpoint_id: &str,
        req: &RouteRequest,
        params: ClassifierCallParams,
    ) -> Result<S1Classification, S1Error>;
}

/// Adapter connecting `S1Watchdog`'s active endpoint selection to `Autorouter::route`.
pub struct WatchdogClassifier<'a, E> {
    pub watchdog: &'a S1Watchdog,
    pub client: &'a E,
}

impl<E: EndpointClassifier> SystemOneClassifier for WatchdogClassifier<'_, E> {
    fn classify(
        &self,
        req: &RouteRequest,
        params: ClassifierCallParams,
    ) -> Result<S1Classification, S1Error> {
        let Some(endpoint_id) = self.watchdog.active_endpoint_id() else {
            return Err(S1Error::Unavailable);
        };
        // Defense in depth: always enforce thinking OFF on classifier calls.
        let safe_params = ClassifierCallParams::thinking_off(params.deadline_ms);
        self.client.classify_on(endpoint_id, req, safe_params)
    }
}
