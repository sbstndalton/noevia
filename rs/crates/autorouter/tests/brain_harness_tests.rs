use autorouter::handover::{
    render_hydration_frame, BoundedFact, ContextArtifact, GoalsArtifact, HandoverCheckpoint,
    HandoverCoordinator, HandoverError, HandoverInput, HandoverReason, HandoverStore,
    InMemoryHandoverStore, MethodsArtifact, SessionPrivacy, DEFAULT_HYDRATION_MAX_CHARS, MAX_FACTS,
};
use autorouter::mode_switch::{
    BrainHarnessConfig, HardwareMode, ModeSwitchArbiter, ModeSwitchConfig, ModeSwitchError,
    PlaneLifecycleAdapter, TargetMode, TransitionStage,
};
use autorouter::types::{DevicePlane, ProjectContext};

struct MockPlaneAdapter {
    fail_mode: Option<TargetMode>,
    fail_all: bool,
    calls: Vec<(TargetMode, DevicePlane, Option<String>)>,
}

impl MockPlaneAdapter {
    fn ok() -> Self {
        Self {
            fail_mode: None,
            fail_all: false,
            calls: Vec::new(),
        }
    }
}

impl PlaneLifecycleAdapter for MockPlaneAdapter {
    fn apply_mode(
        &mut self,
        target: TargetMode,
        plane: DevicePlane,
        specialist_profile: Option<&str>,
    ) -> Result<(), String> {
        self.calls
            .push((target, plane, specialist_profile.map(ToOwned::to_owned)));
        if self.fail_all || self.fail_mode == Some(target) {
            return Err("simulated plane swap failure".to_owned());
        }
        Ok(())
    }
}

fn sample_handover(id: &str) -> HandoverInput {
    HandoverInput {
        handover_id: id.to_owned(),
        session_id: "sess-1".to_owned(),
        reason: HandoverReason::Mode1ToMode2,
        created_utc_ms: 1_700_000_000_000,
        context: ContextArtifact {
            facts: vec![BoundedFact {
                key: "target_host".to_owned(),
                value: "local-inference-node".to_owned(),
            }],
            file_refs: vec!["rs/crates/autorouter/src/mode_switch.rs".to_owned()],
            decisions: vec!["keep system1 cpu-only".to_owned()],
            constraints: vec!["local_only=true".to_owned()],
        },
        goals: GoalsArtifact {
            objective: "Implement Mode 1<->2 switcher and brain handover".to_owned(),
            completed: vec!["design doc reviewed".to_owned()],
            remaining: vec!["finish tests".to_owned(), "open PR".to_owned()],
            next_concrete_step: "Run cargo test -p autorouter".to_owned(),
        },
        methods: MethodsArtifact {
            approach: "Reuse autorouter v2.1 traits".to_owned(),
            conventions: vec!["no unwrap/expect/panic".to_owned()],
            method_ids: vec!["method-rust-tdd".to_owned()],
        },
    }
}

#[test]
fn privacy_classifier_fails_closed_on_all_diary_and_temp_markers() {
    let normal = ProjectContext::default();
    assert_eq!(
        SessionPrivacy::from_markers(&normal, false, Some("work"), Some("proj-1"), false, true),
        SessionPrivacy::StandardLocal
    );
    assert_eq!(
        SessionPrivacy::from_markers(&normal, false, Some("diary/2026"), None, false, true),
        SessionPrivacy::DiaryPrivate
    );
    assert_eq!(
        SessionPrivacy::from_markers(&normal, false, Some("Journal-Daily"), None, false, true),
        SessionPrivacy::DiaryPrivate
    );
    assert_eq!(
        SessionPrivacy::from_markers(
            &normal,
            false,
            None,
            Some("cowork-diary-extras"),
            false,
            true
        ),
        SessionPrivacy::DiaryPrivate
    );
    assert_eq!(
        SessionPrivacy::from_markers(&normal, true, None, None, false, true),
        SessionPrivacy::DiaryPrivate
    );
    assert_eq!(
        SessionPrivacy::from_markers(&normal, false, None, None, true, true),
        SessionPrivacy::DiaryPrivate
    );
    let tainted = ProjectContext {
        is_diary_tainted: true,
        ..ProjectContext::default()
    };
    assert_eq!(
        SessionPrivacy::from_markers(&tainted, false, None, None, false, true),
        SessionPrivacy::DiaryPrivate
    );
    assert_eq!(
        SessionPrivacy::from_markers(&normal, false, None, None, false, false),
        SessionPrivacy::TemporaryNoRecord
    );
}

#[test]
fn handover_rejects_diary_and_temporary_and_keeps_audit_counts_only() {
    let mut coord = HandoverCoordinator::default();
    let mut store = InMemoryHandoverStore::default();
    let sentinel = "SECRET_PROMPT_SENTINEL_9942";

    let mut diary_input = sample_handover("ho-diary");
    diary_input.goals.objective = sentinel.to_owned();
    assert_eq!(
        coord.commit(&mut store, SessionPrivacy::DiaryPrivate, diary_input),
        Err(HandoverError::DiaryForbiddenInBrain)
    );
    assert_eq!(coord.telemetry.rejected_diary_total, 1);
    assert!(store.is_empty());

    let temp_input = sample_handover("ho-temp");
    assert_eq!(
        coord.commit(&mut store, SessionPrivacy::TemporaryNoRecord, temp_input),
        Err(HandoverError::TemporaryNotPersisted)
    );
    assert_eq!(coord.telemetry.rejected_temporary_total, 1);
    assert!(store.is_empty());

    let mut std_input = sample_handover("ho-std");
    std_input.goals.objective = sentinel.to_owned();
    let commit_res = coord.commit(&mut store, SessionPrivacy::StandardLocal, std_input);
    assert!(commit_res.is_ok());
    if let Ok((ckpt, audit)) = commit_res {
        assert!(ckpt.is_local_only());
        let audit_json = serde_json::to_string(&audit).unwrap_or_default();
        assert!(!audit_json.contains(sentinel));
        assert_eq!(audit.facts_count, 1);
        assert_eq!(audit.remaining_goals_count, 2);
    }

    let load_res = coord.load_and_hydrate(
        &store,
        SessionPrivacy::StandardLocal,
        "ho-std",
        DEFAULT_HYDRATION_MAX_CHARS,
        1_700_000_001_000,
    );
    assert!(load_res.is_ok());
    if let Ok((_ckpt, frame, audit)) = load_res {
        assert!(frame.contains("Next step: Run cargo test -p autorouter"));
        let audit_json = serde_json::to_string(&audit).unwrap_or_default();
        assert!(!audit_json.contains(sentinel));
    }
}

#[test]
fn handover_rejects_local_only_false_and_tampered_digest_on_load() {
    let mut coord = HandoverCoordinator::default();
    let mut store = InMemoryHandoverStore::default();
    let commit_res = coord.commit(
        &mut store,
        SessionPrivacy::StandardLocal,
        sample_handover("ho-1"),
    );
    assert!(commit_res.is_ok());

    if let Ok((ckpt, _)) = commit_res {
        let valid_json = serde_json::to_string(&ckpt).unwrap_or_default();

        // Tamper local_only -> false must fail deserialization.
        let bad_local = valid_json.replace("\"local_only\":true", "\"local_only\":false");
        store.insert_raw_for_test("ho-bad-local", bad_local);
        assert_eq!(
            coord.load_and_hydrate(
                &store,
                SessionPrivacy::StandardLocal,
                "ho-bad-local",
                500,
                10
            ),
            Err(HandoverError::LocalOnlyViolation)
        );

        // Tamper content without updating SHA-256 must fail verify().
        let tampered = valid_json.replace("finish tests", "skip tests!!");
        store.insert_raw_for_test("ho-tampered", tampered);
        assert_eq!(
            coord.load_and_hydrate(
                &store,
                SessionPrivacy::StandardLocal,
                "ho-tampered",
                500,
                10
            ),
            Err(HandoverError::DigestMismatch)
        );
    }
}

#[test]
fn hydration_frame_is_utf8_safe_and_strictly_bounded_for_tiny_and_zero_budgets() {
    let mut input = sample_handover("ho-utf8");
    input.goals.objective = "🔥🚀 日本語テスト — keep handover strictly bounded! ✨".to_owned();
    let ckpt = HandoverCheckpoint::seal(input);
    assert!(ckpt.is_ok());
    if let Ok(c) = ckpt {
        assert_eq!(render_hydration_frame(&c, 0), "");
        for budget in [1usize, 2, 3, 5, 10, 25, 40] {
            let rendered = render_hydration_frame(&c, budget);
            assert!(
                rendered.chars().count() <= budget,
                "budget {budget} exceeded: {}",
                rendered.chars().count()
            );
        }
    }

    // Bounds enforcement on excessive facts.
    let mut big = sample_handover("ho-big");
    for i in 0..=MAX_FACTS {
        big.context.facts.push(BoundedFact {
            key: format!("k{i}"),
            value: "v".to_owned(),
        });
    }
    assert_eq!(
        HandoverCheckpoint::seal(big),
        Err(HandoverError::BoundsExceeded("context.facts"))
    );
}

#[test]
fn mode_switch_default_off_s1_guard_lossless_abort_and_degraded_fallback() {
    // Default config is OFF.
    let mut off_arbiter = ModeSwitchArbiter::default();
    assert!(!off_arbiter.config.enabled);
    assert_eq!(
        off_arbiter.request_mode2(DevicePlane::SyclCard1, None, "ho-0".to_owned(), false, 100),
        Err(ModeSwitchError::Disabled)
    );

    let cfg = BrainHarnessConfig {
        enabled: true,
        mode_switch: ModeSwitchConfig {
            min_dwell_ms: 10_000,
            urgent_min_dwell_ms: 1_000,
            scale_back_cooldown_ms: 60_000,
            quiesce_timeout_ms: 5_000,
        },
    };
    let mut arbiter = ModeSwitchArbiter::new(cfg);
    let mut coord = HandoverCoordinator::default();
    let mut store = InMemoryHandoverStore::default();
    let mut adapter = MockPlaneAdapter::ok();

    // System 1 CPU-only guard rejects non-GPU planes.
    assert_eq!(
        arbiter.request_mode2(DevicePlane::CpuFast, None, "ho-s1".to_owned(), false, 100),
        Err(ModeSwitchError::InvalidTargetPlane(DevicePlane::CpuFast))
    );
    assert_eq!(arbiter.telemetry.s1_guard_rejections, 1);

    // Mode 1 -> Mode 2 transition succeeds cleanly; first transition not blocked by min_dwell_ms.
    assert!(arbiter
        .request_mode2(
            DevicePlane::SyclCard1,
            Some("vision_spec".to_owned()),
            "ho-m2".to_owned(),
            false,
            1_000,
        )
        .is_ok());
    assert!(arbiter.swap_in_progress());
    assert!(!arbiter.card1_free_for_specialist());

    // Quiesce waits while in-flight turn > 0, advances when 0.
    assert_eq!(
        arbiter.advance_quiesce(1, 2_000),
        Ok(TransitionStage::QuiescingTurn)
    );
    assert_eq!(
        arbiter.advance_quiesce(0, 2_500),
        Ok(TransitionStage::SavingHandover)
    );

    // Save + swap enters Mode 2 immediately and sets pending_handover_id orthogonally.
    assert!(arbiter
        .advance_save_and_swap(
            &mut coord,
            &mut store,
            &mut adapter,
            SessionPrivacy::StandardLocal,
            Some(sample_handover("ho-m2")),
            3_000,
        )
        .is_ok());
    assert!(arbiter.card1_free_for_specialist());
    assert!(!arbiter.swap_in_progress());
    assert_eq!(arbiter.pending_handover_id(), Some("ho-m2"));
    assert_eq!(arbiter.take_pending_handover_id().as_deref(), Some("ho-m2"));
    assert_eq!(arbiter.pending_handover_id(), None);

    // Active specialist job blocks Mode 2 -> Mode 1 scale-back.
    assert!(arbiter.begin_specialist_job(Some("vision_spec".to_owned()), 10_000));
    assert_eq!(
        arbiter.request_scale_back_mode1("ho-m1".to_owned(), 100_000),
        Err(ModeSwitchError::SpecialistJobsActive(1))
    );
    assert!(arbiter.end_specialist_job(12_000));

    // Cooldown enforced after job ends.
    assert_eq!(
        arbiter.request_scale_back_mode1("ho-m1".to_owned(), 50_000),
        Err(ModeSwitchError::CooldownNotElapsed)
    );

    // Start Mode 2 -> Mode 1, then simulate handover save failure -> lossless restore of Mode2State!
    assert!(arbiter
        .request_scale_back_mode1("ho-m1-fail".to_owned(), 80_000)
        .is_ok());
    assert_eq!(
        arbiter.advance_quiesce(0, 80_100),
        Ok(TransitionStage::SavingHandover)
    );
    store.fail_next_save = true;
    let save_err = arbiter.advance_save_and_swap(
        &mut coord,
        &mut store,
        &mut adapter,
        SessionPrivacy::StandardLocal,
        Some(sample_handover("ho-m1-fail")),
        80_200,
    );
    assert!(matches!(save_err, Err(ModeSwitchError::HandoverFailed(_))));
    assert!(arbiter.card1_free_for_specialist());
    if let HardwareMode::Mode2SplitMultitask(st) = arbiter.mode() {
        assert_eq!(st.active_specialist_profile.as_deref(), Some("vision_spec"));
        assert_eq!(st.last_specialist_activity_ms, 12_000);
    } else {
        assert!(matches!(
            arbiter.mode(),
            HardwareMode::Mode2SplitMultitask(_)
        ));
    }

    // Double failure (swap + rollback fail) -> explicit DegradedFallback, then recovery.
    assert!(arbiter
        .request_scale_back_mode1("ho-m1-deg".to_owned(), 81_000)
        .is_ok());
    assert_eq!(
        arbiter.advance_quiesce(0, 81_100),
        Ok(TransitionStage::SavingHandover)
    );
    adapter.fail_all = true;
    let deg_err = arbiter.advance_save_and_swap(
        &mut coord,
        &mut store,
        &mut adapter,
        SessionPrivacy::StandardLocal,
        Some(sample_handover("ho-m1-deg")),
        81_200,
    );
    assert!(matches!(
        deg_err,
        Err(ModeSwitchError::SwapAndRollbackFailed { .. })
    ));
    assert_eq!(*arbiter.mode(), HardwareMode::DegradedFallback);
    assert!(!arbiter.card1_free_for_specialist());

    adapter.fail_all = false;
    assert!(arbiter
        .recover_from_degraded(&mut adapter, TargetMode::Mode1FullMachine, 85_000)
        .is_ok());
    assert_eq!(*arbiter.mode(), HardwareMode::Mode1FullMachine);
}

#[test]
fn t2_round2_regressions_pending_id_corrupt_json_and_sycl_card1() {
    // 1. Corrupt/truncated JSON returns CorruptPayload (not LocalOnlyViolation).
    let mut coord = HandoverCoordinator::default();
    let mut store = InMemoryHandoverStore::default();
    store.insert_raw_for_test("ho-corrupt", "{not valid json".to_owned());
    assert_eq!(
        coord.load_and_hydrate(&store, SessionPrivacy::StandardLocal, "ho-corrupt", 500, 10),
        Err(HandoverError::CorruptPayload)
    );

    // 2. DiaryPrivate / TemporaryNoRecord mode switch leaves pending_handover_id() == None.
    let cfg = BrainHarnessConfig {
        enabled: true,
        mode_switch: ModeSwitchConfig::default(),
    };
    let mut arbiter = ModeSwitchArbiter::new(cfg);
    let mut adapter = MockPlaneAdapter::ok();
    // SyclMain rejected by request_mode2 (requires SyclCard1).
    assert_eq!(
        arbiter.request_mode2(DevicePlane::SyclMain, None, "ho-bad".to_owned(), false, 100),
        Err(ModeSwitchError::InvalidTargetPlane(DevicePlane::SyclMain))
    );
    assert!(arbiter
        .request_mode2(
            DevicePlane::SyclCard1,
            None,
            "ho-diary-sw".to_owned(),
            false,
            100
        )
        .is_ok());
    assert_eq!(
        arbiter.advance_quiesce(0, 150),
        Ok(TransitionStage::SavingHandover)
    );
    assert!(arbiter
        .advance_save_and_swap(
            &mut coord,
            &mut store,
            &mut adapter,
            SessionPrivacy::DiaryPrivate,
            Some(sample_handover("ho-diary-sw")),
            200,
        )
        .is_ok());
    assert_eq!(arbiter.pending_handover_id(), None);
    assert!(store.load_json("ho-diary-sw").unwrap_or(None).is_none());
}
