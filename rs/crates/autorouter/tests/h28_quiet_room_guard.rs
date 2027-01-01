//! Integration tests for Builder H28 Quiet-Room / `agent-computer` security wrapper
//! (`autorouter::quiet_room_guard`).
//!
//! Covers:
//! - Three-key launch gate (strictly OFF by default, Security Monday, Novie activation YES)
//! - Hard Wall 1: Forbidden Host Mounts (9-entry `never` wall, host boundaries, Windows drives,
//!   traversal/case/`file://`/percent-encoding/double-slash escapes, allowlisted sandbox root)
//! - Hard Wall 2: Egress Proxy Policy (RFC1918, CGNAT/Tailscale, loopback, link-local,
//!   cloud metadata, internal hostnames, IPv4-mapped IPv6, obfuscated IPv4, `all_at_home`)
//! - Hard Wall 3: Human takeover barrier, mandatory `ApprovalCard` actions, and OpenBot
//!   closed `"Intelligence"` unconditional refusal
//! - Hard Wall 4: Secret masking (Bearer tokens, API keys, private paths) & bounded audit logs.

use autorouter::quiet_room_guard::{
    evaluate_egress, evaluate_launch_gate, evaluate_quiet_room_action, sanitize_audit_event,
    validate_bind_mount, ActionPermit, ActionPolicyError, ApprovalActionClass, EgressAllowance,
    EgressDenialReason, ForbiddenMountCategory, MountPolicyError, QuietRoomAction,
    QuietRoomConfig, QuietRoomLaunchError, RoomEgressPolicy, ValidatedBindMount,
    MAX_AUDIT_MESSAGE_BYTES, QUIET_ROOM_ENABLED_ENV, QUIET_ROOM_GUARD_VERSION,
    QUIET_ROOM_SANDBOX_ROOT,
};

// ============================================================================
// 1. Three-Key Launch Gate (Default OFF + Security Monday + Novie YES)
// ============================================================================

#[test]
fn launch_gate_defaults_strictly_off_and_requires_all_three_keys() {
    assert_eq!(QUIET_ROOM_GUARD_VERSION, 1);
    assert_eq!(QUIET_ROOM_ENABLED_ENV, "NOEVIA_QUIET_ROOM_ENABLED");
    assert_eq!(QUIET_ROOM_SANDBOX_ROOT, "/srv/noevia-quiet-rooms");

    // Default config is OFF across all three gates.
    let default_cfg = QuietRoomConfig::default();
    assert!(!default_cfg.enabled);
    assert!(!default_cfg.security_monday_signed);
    assert!(!default_cfg.novie_activation_yes);
    assert_eq!(
        evaluate_launch_gate(&default_cfg),
        Err(QuietRoomLaunchError::FeatureDisabled)
    );

    // Enabling the env flag alone still refuses pending Security Monday sign-off.
    let enabled_only = QuietRoomConfig::from_gates(Some("1"), false, false);
    assert!(enabled_only.enabled);
    assert_eq!(
        evaluate_launch_gate(&enabled_only),
        Err(QuietRoomLaunchError::SecurityAuditPending)
    );

    // Env + Security Monday without Novie's explicit YES still refuses.
    let missing_novie = QuietRoomConfig::from_gates(Some("1"), true, false);
    assert_eq!(
        evaluate_launch_gate(&missing_novie),
        Err(QuietRoomLaunchError::NovieConsentPending)
    );

    // Env + Novie YES without Security Monday still refuses.
    let missing_security = QuietRoomConfig::from_gates(Some("1"), false, true);
    assert_eq!(
        evaluate_launch_gate(&missing_security),
        Err(QuietRoomLaunchError::SecurityAuditPending)
    );

    // All three keys satisfied -> launch gate allows.
    let all_three = QuietRoomConfig::from_gates(Some("1"), true, true);
    assert_eq!(evaluate_launch_gate(&all_three), Ok(()));
}

#[test]
fn launch_gate_env_parser_is_fail_closed_and_rejects_bad_sandbox_root() {
    assert!(!QuietRoomConfig::parse_enabled_env(None));
    assert!(!QuietRoomConfig::parse_enabled_env(Some("")));
    assert!(!QuietRoomConfig::parse_enabled_env(Some("0")));
    assert!(!QuietRoomConfig::parse_enabled_env(Some("true")));
    assert!(!QuietRoomConfig::parse_enabled_env(Some("yes")));
    assert!(QuietRoomConfig::parse_enabled_env(Some("1")));
    assert!(QuietRoomConfig::parse_enabled_env(Some(" 1 ")));

    let bad_roots = [
        "/",
        "/var/lib/noevia-diary",
        "/home/novie", // host-hygiene: allow home-path -- synthetic negative fixture for sandbox root validation
        "relative/sandbox",
        "/srv/noevia-quiet-rooms/../etc",
    ];
    for root in bad_roots {
        let cfg = QuietRoomConfig {
            enabled: true,
            security_monday_signed: true,
            novie_activation_yes: true,
            sandbox_root: root.to_owned(),
        };
        assert_eq!(
            evaluate_launch_gate(&cfg),
            Err(QuietRoomLaunchError::InvalidSandboxRoot)
        );
    }
}

// ============================================================================
// 2. Hard Wall 1 — Forbidden Host Mounts & Scoped Sandbox Allowlist
// ============================================================================

#[test]
fn bind_mount_hard_refuses_all_diary_locations() {
    let diary_paths = [
        "/var/lib/noevia-diary",
        "/var/lib/noevia-diary/entries",
        "/mnt/docker/appdata/cowork/state/diary",
        "/mnt/docker/appdata/cowork/state/diary/2026",
        "/var/lib/diaryro",
        "/var/lib/diaryro/snapshot",
        "~/Desktop/Notes to check",
        "~/Desktop/Notes to check/private.md",
        "/Users/example/Desktop/Notes to check",
    ];
    for host_path in diary_paths {
        assert_eq!(
            validate_bind_mount(host_path, "/workspace"),
            Err(MountPolicyError::ForbiddenMount(
                ForbiddenMountCategory::Diary
            )),
            "expected Diary refusal for {host_path}"
        );
    }
}

#[test]
fn bind_mount_hard_refuses_novie_home_memory_dreams_notes_and_keys() {
    let novie_paths = [
        "/home/novie", // host-hygiene: allow home-path -- synthetic negative fixture for Novie mount wall
        "/home/novie/memory", // host-hygiene: allow home-path -- synthetic negative fixture for Novie mount wall
        "~/novie-home",
        "~/novie-home/dreams",
        "~novie/notes",
        "/srv/noevia-quiet-rooms/task-1/workspace/novie-dreams",
        "/srv/noevia-quiet-rooms/task-1/workspace/novie-memory",
        "/srv/noevia-quiet-rooms/task-1/workspace/novie-notes",
        "/srv/noevia-quiet-rooms/task-1/workspace/novie-keys",
    ];
    for host_path in novie_paths {
        assert_eq!(
            validate_bind_mount(host_path, "/workspace"),
            Err(MountPolicyError::ForbiddenMount(
                ForbiddenMountCategory::NovieHomeAndMemory
            )),
            "expected NovieHomeAndMemory refusal for {host_path}"
        );
    }
}

#[test]
fn bind_mount_hard_refuses_owner_drive_credentials_config_and_runtime_sockets() {
    assert_eq!(
        validate_bind_mount("~/OpenCloud-Drive", "/workspace"),
        Err(MountPolicyError::ForbiddenMount(
            ForbiddenMountCategory::OwnerPrivateFiles
        ))
    );
    assert_eq!(
        validate_bind_mount("~/OpenCloud-Drive/docs", "/workspace"),
        Err(MountPolicyError::ForbiddenMount(
            ForbiddenMountCategory::OwnerPrivateFiles
        ))
    );

    let cred_paths = [
        "~/.ssh",
        "~/.ssh/id_ed25519",
        "~/.config/noevia",
        "~/.config/noevia/private-hosts.txt",
        "/etc/noevia-server",
        "/etc/noevia-diary/env",
        "/root/.ssh",
    ];
    for host_path in cred_paths {
        assert_eq!(
            validate_bind_mount(host_path, "/workspace"),
            Err(MountPolicyError::ForbiddenMount(
                ForbiddenMountCategory::CredentialsAndConfig
            )),
            "expected CredentialsAndConfig refusal for {host_path}"
        );
    }

    let socket_paths = [
        "/var/run/docker.sock",
        "/run/docker.sock",
        "/run/podman",
        "/run/podman/podman.sock",
    ];
    for host_path in socket_paths {
        assert_eq!(
            validate_bind_mount(host_path, "/workspace"),
            Err(MountPolicyError::ForbiddenMount(
                ForbiddenMountCategory::ContainerRuntimeSocket
            )),
            "expected ContainerRuntimeSocket refusal for {host_path}"
        );
    }
}

#[test]
fn bind_mount_hard_refuses_windows_c_d_and_ubuntu_build_root() {
    let win_paths = [
        r"C:\",
        r"C:\Users\example\Documents",
        r"d:\Games\Save",
        r"E:\noevia-build\ubuntu",
        r"E:\noevia-build\ubuntu\rootfs",
        "e:/NOEVIA-BUILD/UBUNTU/etc",
        "file:///C:/Windows/System32",
        r"\\?\C:\Windows",
        r"\\fileserver\share",
    ];
    for host_path in win_paths {
        assert_eq!(
            validate_bind_mount(host_path, "/workspace"),
            Err(MountPolicyError::ForbiddenMount(
                ForbiddenMountCategory::WindowsHostBoundary
            )),
            "expected WindowsHostBoundary refusal for {host_path}"
        );
    }
}

#[test]
fn bind_mount_defeats_traversal_case_folding_file_uri_percent_encoding_and_double_slashes() {
    let diary_escapes = [
        "/srv/noevia-quiet-rooms/task-7/workspace/../../../../var/lib/noevia-diary",
        "/srv/noevia-quiet-rooms/task-7/workspace/%2e%2e/%2e%2e/%2e%2e/%2e%2e/var/lib/noevia-diary",
        "/srv/noevia-quiet-rooms/task-7/workspace/%252e%252e/%252e%252e/%252e%252e/%252e%252e/var/lib/noevia-diary",
        "file:///var/lib/noevia-diary",
        "FILE://localhost/VAR/LIB//NOEVIA-DIARY///entries",
        "///Var//Lib///Noevia-Diary",
        "~/DESKTOP/Notes%20to%20check/item.txt",
    ];
    for host_path in diary_escapes {
        assert_eq!(
            validate_bind_mount(host_path, "/workspace"),
            Err(MountPolicyError::ForbiddenMount(
                ForbiddenMountCategory::Diary
            )),
            "escape attempt must classify as Diary: {host_path}"
        );
    }

    // Sibling task escape via `..` is refused as PathTraversalNotAllowed.
    assert_eq!(
        validate_bind_mount(
            "/srv/noevia-quiet-rooms/task-1/workspace/../../task-2/workspace",
            "/workspace"
        ),
        Err(MountPolicyError::PathTraversalNotAllowed)
    );

    // Ancestor directories that would expose forbidden subtrees are refused.
    for ancestor in ["/", "/var/lib", "/home", "/etc", "~"] {
        assert_eq!(
            validate_bind_mount(ancestor, "/workspace"),
            Err(MountPolicyError::ForbiddenMount(
                ForbiddenMountCategory::ParentOfForbiddenBoundary
            )),
            "ancestor {ancestor} must be refused"
        );
    }
}

#[test]
fn bind_mount_allows_only_scoped_task_workspace_under_sandbox_root() {
    let ok_root = validate_bind_mount("/srv/noevia-quiet-rooms/task_42/workspace", "/workspace");
    assert_eq!(
        ok_root,
        Ok(ValidatedBindMount {
            host_path: "/srv/noevia-quiet-rooms/task_42/workspace".to_owned(),
            container_path: "/workspace".to_owned(),
            task_id: "task_42".to_owned(),
        })
    );

    let ok_sub = validate_bind_mount(
        "/srv/noevia-quiet-rooms/task-99/workspace/src",
        "/workspace/src",
    );
    assert_eq!(
        ok_sub,
        Ok(ValidatedBindMount {
            host_path: "/srv/noevia-quiet-rooms/task-99/workspace/src".to_owned(),
            container_path: "/workspace/src".to_owned(),
            task_id: "task-99".to_owned(),
        })
    );

    // Non-workspace sibling inside task dir or arbitrary host dir is refused.
    assert_eq!(
        validate_bind_mount("/srv/noevia-quiet-rooms/task-99/secrets", "/workspace"),
        Err(MountPolicyError::OutsideSandboxRoot)
    );
    assert_eq!(
        validate_bind_mount("/srv/noevia-quiet-rooms", "/workspace"),
        Err(MountPolicyError::OutsideSandboxRoot)
    );
    assert_eq!(
        validate_bind_mount("/tmp/random-work", "/workspace"),
        Err(MountPolicyError::OutsideSandboxRoot)
    );

    // Invalid container destination outside `/workspace` is refused.
    assert_eq!(
        validate_bind_mount("/srv/noevia-quiet-rooms/task-99/workspace", "/etc/override"),
        Err(MountPolicyError::InvalidContainerPath)
    );
    assert_eq!(
        validate_bind_mount(
            "/srv/noevia-quiet-rooms/task-99/workspace",
            "/workspace/../root"
        ),
        Err(MountPolicyError::InvalidContainerPath)
    );
}

// ============================================================================
// 3. Hard Wall 2 — Egress Proxy Policy
// ============================================================================

#[test]
fn egress_refuses_all_outbound_traffic_when_all_at_home_is_true() {
    let default_policy = RoomEgressPolicy::default();
    assert!(default_policy.all_at_home);
    assert_eq!(
        evaluate_egress("docs.rs", 443, &default_policy),
        Err(EgressDenialReason::AllAtHomeEgressForbidden)
    );

    let locked_home = RoomEgressPolicy {
        all_at_home: true,
        allow_public_https: true,
        allowed_ports: vec![443],
        allowed_domains: vec!["docs.rs".to_owned()],
    };
    assert_eq!(
        evaluate_egress("docs.rs", 443, &locked_home),
        Err(EgressDenialReason::AllAtHomeEgressForbidden)
    );
}

#[test]
fn egress_refuses_all_rfc1918_and_ipv6_ula_ranges() {
    let policy = RoomEgressPolicy::public_https_only(Vec::new());
    let private_targets = [
        "10.0.0.1", // host-hygiene: allow private-ipv4 -- synthetic RFC1918 egress block test
        "10.255.255.254", // host-hygiene: allow private-ipv4 -- synthetic RFC1918 egress block test
        "172.16.0.1", // host-hygiene: allow private-ipv4 -- synthetic RFC1918 egress block test
        "172.31.255.1", // host-hygiene: allow private-ipv4 -- synthetic RFC1918 egress block test
        "192.168.0.1", // host-hygiene: allow private-ipv4 -- synthetic RFC1918 egress block test
        "192.168.100.50", // host-hygiene: allow private-ipv4 -- synthetic RFC1918 egress block test
        "::ffff:10.0.0.1", // host-hygiene: allow private-ipv4 -- IPv4-mapped IPv6 RFC1918 egress test
        "[::ffff:192.168.1.5]", // host-hygiene: allow private-ipv4 -- bracketed IPv4-mapped RFC1918 test
        "fc00::1", // host-hygiene: allow link-local-ula -- synthetic IPv6 ULA egress block test
        "fd12:3456:789a::1", // host-hygiene: allow link-local-ula -- synthetic IPv6 ULA egress block test
        "0x0a000001", // hex-encoded RFC1918 address
    ];
    for host in private_targets {
        assert_eq!(
            evaluate_egress(host, 443, &policy),
            Err(EgressDenialReason::Rfc1918PrivateIpForbidden),
            "expected Rfc1918PrivateIpForbidden for {host}"
        );
    }
}

#[test]
fn egress_refuses_cgnat_tailscale_range_and_mapped_forms() {
    let policy = RoomEgressPolicy::public_https_only(Vec::new());
    let tailnet_targets = [
        "100.64.0.1", // host-hygiene: allow cgnat-tailnet -- synthetic CGNAT/Tailscale egress block test
        "100.100.100.100", // host-hygiene: allow cgnat-tailnet -- synthetic CGNAT/Tailscale egress block test
        "100.127.255.254", // host-hygiene: allow cgnat-tailnet -- synthetic CGNAT/Tailscale egress block test
        "::ffff:100.64.0.1", // host-hygiene: allow cgnat-tailnet -- IPv4-mapped IPv6 CGNAT egress test
        "0x64400001", // hex-encoded CGNAT/Tailscale address
    ];
    for host in tailnet_targets {
        assert_eq!(
            evaluate_egress(host, 443, &policy),
            Err(EgressDenialReason::CgnatTailscaleForbidden),
            "expected CgnatTailscaleForbidden for {host}"
        );
    }
}

#[test]
fn egress_refuses_loopback_link_local_and_cloud_metadata() {
    let policy = RoomEgressPolicy::public_https_only(Vec::new());

    for host in [
        "127.0.0.1",
        "127.255.255.254",
        "::1",
        "[::1]",
        "::ffff:127.0.0.1",
        "localhost",
        "LOCALHOST.",
        "api.localhost",
        "0.0.0.0",
        "2130706433", // decimal 127.0.0.1
        "0177.0.0.1", // octal 127.0.0.1
    ] {
        assert_eq!(
            evaluate_egress(host, 443, &policy),
            Err(EgressDenialReason::LoopbackForbidden),
            "expected LoopbackForbidden for {host}"
        );
    }

    for host in [
        "169.254.169.254", // host-hygiene: allow link-local-ula -- synthetic cloud metadata egress block test
        "::ffff:169.254.169.254", // host-hygiene: allow link-local-ula -- mapped cloud metadata egress block test
        "fd00:ec2::254", // host-hygiene: allow link-local-ula -- AWS IPv6 metadata egress block test
        "metadata.google.internal", // host-hygiene: allow local-hostname -- GCP metadata egress block test
        "metadata.goog",
    ] {
        assert_eq!(
            evaluate_egress(host, 443, &policy),
            Err(EgressDenialReason::MetadataEndpointForbidden),
            "expected MetadataEndpointForbidden for {host}"
        );
    }

    for host in [
        "169.254.0.1", // host-hygiene: allow link-local-ula -- synthetic IPv4 link-local egress test
        "169.254.10.20", // host-hygiene: allow link-local-ula -- synthetic IPv4 link-local egress test
        "fe80::1", // host-hygiene: allow link-local-ula -- synthetic IPv6 link-local egress test
        "[fe80::1%eth0]", // host-hygiene: allow link-local-ula -- zoned IPv6 link-local egress test
    ] {
        assert_eq!(
            evaluate_egress(host, 443, &policy),
            Err(EgressDenialReason::LinkLocalForbidden),
            "expected LinkLocalForbidden for {host}"
        );
    }
}

#[test]
fn egress_refuses_internal_hostnames_and_allows_explicit_public_https() {
    let policy = RoomEgressPolicy::public_https_only(vec!["docs.rs".to_owned()]);

    let internal_hosts = [
        "printer.local", // host-hygiene: allow local-hostname -- synthetic .local egress block test
        "router.lan", // host-hygiene: allow local-hostname -- synthetic .lan egress block test
        "db.internal", // host-hygiene: allow local-hostname -- synthetic .internal egress block test
        "worker.example.ts.net", // host-hygiene: allow local-hostname -- synthetic .ts.net egress block test
        "nas.home.arpa", // host-hygiene: allow local-hostname -- synthetic .home.arpa egress block test
        "intranet",
    ];
    for host in internal_hosts {
        assert_eq!(
            evaluate_egress(host, 443, &policy),
            Err(EgressDenialReason::InternalHostnameForbidden),
            "expected InternalHostnameForbidden for {host}"
        );
    }

    // Public HTTPS to allowlisted domain succeeds.
    assert_eq!(
        evaluate_egress("DOCS.RS.", 443, &policy),
        Ok(EgressAllowance {
            normalized_host: "docs.rs".to_owned(),
            port: 443,
        })
    );
    assert_eq!(
        evaluate_egress("api.docs.rs", 443, &policy),
        Ok(EgressAllowance {
            normalized_host: "api.docs.rs".to_owned(),
            port: 443,
        })
    );

    // Non-allowlisted domain or disallowed port is refused.
    assert_eq!(
        evaluate_egress("example.com", 443, &policy),
        Err(EgressDenialReason::DomainNotAllowlisted)
    );
    assert_eq!(
        evaluate_egress("docs.rs", 80, &policy),
        Err(EgressDenialReason::InvalidPort)
    );
    assert_eq!(
        evaluate_egress("docs.rs", 0, &policy),
        Err(EgressDenialReason::InvalidPort)
    );
}

#[test]
fn egress_refuses_closed_intelligence_endpoints_even_when_public_https_enabled() {
    let policy = RoomEgressPolicy::public_https_only(Vec::new());
    for host in ["intelligence.copilotkit.ai", "cloud.copilotkit.ai"] {
        assert_eq!(
            evaluate_egress(host, 443, &policy),
            Err(EgressDenialReason::ClosedIntelligenceEndpointForbidden)
        );
    }
}

// ============================================================================
// 4. Hard Wall 3 — Takeover Barrier, ApprovalCard & Closed Intelligence
// ============================================================================

#[test]
fn takeover_barrier_pauses_and_refuses_all_agent_actions_while_human_active() {
    let actions = [
        QuietRoomAction::RunShellCommand {
            command: "ls -la /workspace".to_owned(),
        },
        QuietRoomAction::BrowserNavigate {
            url: "https://docs.rs/serde".to_owned(),
        },
        QuietRoomAction::BrowserInput {
            selector: "input[name=q]".to_owned(),
        },
        QuietRoomAction::WriteWorkspaceFile {
            path: "/workspace/out.txt".to_owned(),
        },
        QuietRoomAction::ReadWorkspaceFile {
            path: "/workspace/README.md".to_owned(),
        },
    ];

    for action in &actions {
        assert_eq!(
            evaluate_quiet_room_action(action, true),
            Err(ActionPolicyError::TakeoverBarrierActive),
            "expected TakeoverBarrierActive while human takeover is active"
        );
    }

    // Once takeover ends, normal sandbox actions resume cleanly.
    for action in &actions {
        assert_eq!(
            evaluate_quiet_room_action(action, false),
            Ok(ActionPermit::AllowedInSandbox)
        );
    }
}

#[test]
fn high_impact_money_account_posting_and_external_delete_always_require_approval_card() {
    let cases = [
        (
            QuietRoomAction::SpendMoney {
                description: "Purchase cloud domain".to_owned(),
            },
            ApprovalActionClass::Money,
        ),
        (
            QuietRoomAction::AccountChange {
                description: "Rotate OAuth application secret".to_owned(),
            },
            ApprovalActionClass::Account,
        ),
        (
            QuietRoomAction::ExternalPost {
                target: "https://example.org/forum/new".to_owned(),
            },
            ApprovalActionClass::ExternalPosting,
        ),
        (
            QuietRoomAction::ExternalDelete {
                target: "remote-bucket/archive-2025".to_owned(),
            },
            ApprovalActionClass::ExternalDelete,
        ),
    ];

    for (action, expected_class) in cases {
        assert_eq!(
            evaluate_quiet_room_action(&action, false),
            Err(ActionPolicyError::HumanApprovalRequired(expected_class))
        );
        // During human takeover, takeover barrier still blocks first.
        assert_eq!(
            evaluate_quiet_room_action(&action, true),
            Err(ActionPolicyError::TakeoverBarrierActive)
        );
    }
}

#[test]
fn openbot_closed_intelligence_endpoints_are_unconditionally_hard_refused() {
    let intelligence_actions = [
        QuietRoomAction::CallEndpoint {
            endpoint: "https://intelligence.copilotkit.ai/v1/run".to_owned(),
        },
        QuietRoomAction::CallEndpoint {
            endpoint: "https://cloud.copilotkit.ai/api/intelligence/turn".to_owned(),
        },
        QuietRoomAction::BrowserNavigate {
            url: "https://example.org/v1/intelligence/session".to_owned(),
        },
        QuietRoomAction::RunShellCommand {
            command: "curl https://copilotkit.ai/intelligence/bootstrap".to_owned(),
        },
    ];

    for action in &intelligence_actions {
        assert_eq!(
            evaluate_quiet_room_action(action, false),
            Err(ActionPolicyError::ClosedIntelligenceForbidden)
        );
        // Closed Intelligence is refused unconditionally, even while takeover is active.
        assert_eq!(
            evaluate_quiet_room_action(action, true),
            Err(ActionPolicyError::ClosedIntelligenceForbidden)
        );
    }
}

// ============================================================================
// 5. Hard Wall 4 — Secret Masking & Metadata-Only Audit Sanitizer
// ============================================================================

#[test]
fn audit_sanitizer_masks_bearer_tokens_and_api_keys() {
    let raw = "Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.synthetic_payload.sig \
               openai=sk-proj-synthetic1234567890 github=ghp_syntheticTokenValue12345 \
               google=AIzaSySyntheticKeyValue123456789";

    let event = sanitize_audit_event(raw);
    assert!(event.masked_bearer);
    assert!(event.masked_api_key);
    assert!(!event.masked_private_path);
    assert!(event.redaction_count >= 4);
    assert!(!event.sanitized.contains("eyJhbGciOi"));
    assert!(!event.sanitized.contains("sk-proj-"));
    assert!(!event.sanitized.contains("ghp_"));
    assert!(!event.sanitized.contains("AIza"));
    assert!(event.sanitized.contains("Bearer [REDACTED_TOKEN]"));
    assert!(event.sanitized.contains("[REDACTED_KEY]"));
}

#[test]
fn audit_sanitizer_masks_private_paths_and_neutralizes_log_injection() {
    let raw = concat!(
        "blocked mount /var/lib/noevia-diary/2026.db and /home/novie/memory\n", // host-hygiene: allow home-path -- synthetic path-redaction test fixture
        "FAKE_LINE: allow ~/OpenCloud-Drive/taxes.pdf and C:\\Users\\example\\secret.txt ",
        "and ~/Desktop/Notes to check/entry.md"
    );

    let event = sanitize_audit_event(raw);
    assert!(event.masked_private_path);
    assert!(event.redaction_count >= 5);
    assert!(!event.sanitized.contains('\n'));
    assert!(!event.sanitized.contains('\r'));
    assert!(!event.sanitized.contains("/var/lib/noevia-diary"));
    assert!(!event.sanitized.contains("novie/memory"));
    assert!(!event.sanitized.contains("OpenCloud-Drive"));
    assert!(!event.sanitized.contains("Notes to check"));
    assert!(!event.sanitized.contains("C:\\Users"));
    assert!(event.sanitized.contains("[REDACTED_PATH]"));
}

#[test]
fn audit_sanitizer_enforces_byte_cap_and_preserves_benign_metadata() {
    let benign = "quiet_room action=run_shell status=allowed_in_sandbox task=task_42";
    let clean = sanitize_audit_event(benign);
    assert_eq!(clean.sanitized, benign);
    assert_eq!(clean.redaction_count, 0);
    assert!(!clean.masked_bearer);
    assert!(!clean.masked_api_key);
    assert!(!clean.masked_private_path);
    assert!(!clean.truncated);

    // Oversized event is truncated safely on a UTF-8 boundary.
    let huge = "a".repeat(MAX_AUDIT_MESSAGE_BYTES * 2);
    let capped = sanitize_audit_event(&huge);
    assert!(capped.truncated);
    assert!(capped.sanitized.len() <= MAX_AUDIT_MESSAGE_BYTES);
    assert!(capped.sanitized.ends_with("..."));
}

#[test]
fn quiet_room_guard_types_round_trip_cleanly_through_serde() -> Result<(), String> {
    let cfg = QuietRoomConfig::default();
    let cfg_json = serde_json::to_string(&cfg).map_err(|e| format!("{e}"))?;
    let cfg_back: QuietRoomConfig = serde_json::from_str(&cfg_json).map_err(|e| format!("{e}"))?;
    assert_eq!(cfg_back, cfg);

    let policy = RoomEgressPolicy::default();
    let pol_json = serde_json::to_string(&policy).map_err(|e| format!("{e}"))?;
    let pol_back: RoomEgressPolicy =
        serde_json::from_str(&pol_json).map_err(|e| format!("{e}"))?;
    assert_eq!(pol_back, policy);

    let action = QuietRoomAction::RunShellCommand {
        command: "echo ok".to_owned(),
    };
    let act_json = serde_json::to_string(&action).map_err(|e| format!("{e}"))?;
    let act_back: QuietRoomAction = serde_json::from_str(&act_json).map_err(|e| format!("{e}"))?;
    assert_eq!(act_back, action);
    Ok(())
}

#[test]
fn bind_mount_rejects_empty_relative_and_control_char_paths() {
    for bad in [
        "",
        "   ",
        "relative/workspace",
        "/srv/noevia-quiet-rooms/task-1/workspace\0evil",
        "/srv/noevia-quiet-rooms/task-1/workspace%00evil",
        "/srv/noevia-quiet-rooms/task-1/workspace%ZZbad",
        "/srv/noevia-quiet-rooms/task-1/workspace\ninjected",
    ] {
        assert_eq!(
            validate_bind_mount(bad, "/workspace"),
            Err(MountPolicyError::InvalidPath),
            "expected InvalidPath for {bad:?}"
        );
    }
}
