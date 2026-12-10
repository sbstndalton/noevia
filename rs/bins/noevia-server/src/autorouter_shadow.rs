//! Fire-and-forget Autorouter v2.1 shadow-mode hook for `noevia-server` (PR4).
//!
//! L2-agreed invariants:
//! 1. Strictly fire-and-forget: bounded `mpsc` channel (`try_send`, drops when full),
//!    background `tokio::spawn` worker, zero `.await` on the turn path.
//! 2. Default-OFF `NOEVIA_AUTOROUTER_V2_SHADOW` parsed as a strict `Config` bool.
//! 3. Counts-only telemetry, and skips the hook ENTIRELY for Diary-tainted chats,
//!    Diary/journal chats, and temporary (`record: false`) chats.
//! 4. Never mutates the served v1 turn plan or `&frame`.

use autorouter::decider::extract_features;
use autorouter::shadow::{evaluate_shadow_turn, ShadowDeps, ShadowMetrics, V1ServedDecision};
use autorouter::telemetry::RouterMetrics;
use autorouter::types::{
    Attachments, CallerClass, DevicePlane, HistorySummary, ProjectContext, QueueSnapshot, Role,
    RouteRequest, RuntimeState, StaticQueueDepth, ThinkingEffort, ThinkingPolicyOverlay,
    ThinkingPolicyProvider, UserSavedRoles,
};
use autorouter::{Autorouter, UnavailableSystemOne};
use js_json::JValue;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use tokio::sync::mpsc;

/// Strict environment flag enabling shadow mode (`"1"` = on, absent/`"0"` = off).
pub const SWITCH: &str = "NOEVIA_AUTOROUTER_V2_SHADOW";

/// Bounded shadow queue capacity; excess turns are dropped immediately without blocking.
const CHANNEL_CAPACITY: usize = 64;

/// Counts-only shadow work item — NEVER carries raw prompt text.
#[derive(Debug, Clone)]
pub struct ShadowWorkItem {
    pub req: RouteRequest,
    pub v1_served: V1ServedDecision,
    pub thinking_off_roles: Vec<Role>,
}

struct ServerThinkingPolicy {
    force_off_roles: Vec<Role>,
}

impl ThinkingPolicyProvider for ServerThinkingPolicy {
    fn overlay_for(
        &self,
        role: Role,
        _category: autorouter::types::Category,
    ) -> ThinkingPolicyOverlay {
        if self.force_off_roles.contains(&role) {
            ThinkingPolicyOverlay {
                force_off_roles: self.force_off_roles.clone(),
                max_effort_override: Some(ThinkingEffort::None),
            }
        } else {
            ThinkingPolicyOverlay::default()
        }
    }
}

struct ShadowState {
    router_metrics: Mutex<RouterMetrics>,
    shadow_metrics: Mutex<ShadowMetrics>,
    dropped_full_total: AtomicU64,
}

impl ShadowState {
    fn new() -> Self {
        Self {
            router_metrics: Mutex::new(RouterMetrics::new()),
            shadow_metrics: Mutex::new(ShadowMetrics::new()),
            dropped_full_total: AtomicU64::new(0),
        }
    }

    fn process(&self, item: ShadowWorkItem) {
        let router = Autorouter::default();
        let queue = StaticQueueDepth(QueueSnapshot::default());
        let policy = ServerThinkingPolicy {
            force_off_roles: item.thinking_off_roles,
        };
        if let (Ok(mut rm), Ok(mut sm)) = (self.router_metrics.lock(), self.shadow_metrics.lock()) {
            let _ = evaluate_shadow_turn(
                &router,
                &item.req,
                &item.v1_served,
                ShadowDeps {
                    s1: &UnavailableSystemOne,
                    queue_provider: &queue,
                    thinking_policy: &policy,
                    router_telemetry: &mut *rm,
                },
                &mut *sm,
            );
        }
    }
}

fn global_state() -> &'static ShadowState {
    static STATE: OnceLock<ShadowState> = OnceLock::new();
    STATE.get_or_init(ShadowState::new)
}

fn global_sender() -> &'static mpsc::Sender<ShadowWorkItem> {
    static TX: OnceLock<mpsc::Sender<ShadowWorkItem>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, mut rx) = mpsc::channel::<ShadowWorkItem>(CHANNEL_CAPACITY);
        let state = global_state();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                while let Some(item) = rx.recv().await {
                    state.process(item);
                }
            });
        }
        tx
    })
}

/// Returns `true` when the frame MUST be skipped entirely by shadow mode:
/// - Temporary chats (`record: false` on frame or `turn`)
/// - Diary / journal / Diary-tainted chats (by space, project flags, or message mention)
#[must_use]
pub fn should_skip_frame(frame: &JValue) -> bool {
    if frame.get("record") == &JValue::Bool(false)
        || frame.get("turn").get("record") == &JValue::Bool(false)
        || frame.get("temporary") == &JValue::Bool(true)
    {
        return true;
    }

    if frame.get("diary") == &JValue::Bool(true)
        || frame.get("isDiary") == &JValue::Bool(true)
        || frame.get("diaryTainted") == &JValue::Bool(true)
        || frame.get("project").get("isDiary") == &JValue::Bool(true)
        || frame.get("project").get("diaryTainted") == &JValue::Bool(true)
    {
        return true;
    }

    let space_is_private = |val: &JValue| {
        val.as_str().is_some_and(|s| {
            let low = s.to_lowercase();
            low.starts_with("diary") || low.starts_with("journal")
        })
    };
    if space_is_private(frame.get("space"))
        || space_is_private(frame.get("chat").get("space"))
        || space_is_private(frame.get("project").get("space"))
        || space_is_private(frame.get("project").get("kind"))
    {
        return true;
    }

    let text = frame.get("turn").get("message").as_str().unwrap_or("");
    if !text.is_empty() && extract_features(text).has_diary_mention {
        return true;
    }

    false
}

/// Extract a counts-only `ShadowWorkItem` from `&frame`, returning `None` if the frame
/// must be skipped (Diary, Diary-tainted, journal, or temporary `record: false`).
#[must_use]
pub fn build_work_item(
    frame: &JValue,
    thinking_off_role_names: &[String],
) -> Option<ShadowWorkItem> {
    if should_skip_frame(frame) {
        return None;
    }

    let text = frame.get("turn").get("message").as_str().unwrap_or("");
    let features = extract_features(text);

    let has_images = match frame.get("messages") {
        JValue::Arr(list) => list.iter().any(|m| match m.get("content") {
            JValue::Arr(parts) => parts
                .iter()
                .any(|p| p.get("type").as_str().is_some_and(|t| t.contains("image"))),
            _ => false,
        }),
        _ => false,
    };

    let v1_role = parse_role(frame.get("role").as_str()).unwrap_or(Role::Fast);
    let local_engine = frame.get("provider").get("localEngine") == &JValue::Bool(true);
    let needs_tools = frame.get("gate").get("tool").as_str().is_some();

    let req = RouteRequest {
        features,
        attachments: Attachments {
            images: u8::from(has_images),
            audio: 0,
            docs: 0,
            total_doc_tokens_est: 0,
        },
        history: HistorySummary::default(),
        project: ProjectContext {
            is_diary: false,
            is_diary_tainted: false,
            local_only_policy: local_engine,
            has_rag_sources: false,
            has_custom_tools: needs_tools,
        },
        runtime: RuntimeState::default(),
        user_saved_roles: UserSavedRoles::default(),
        caller_class: CallerClass::UserInteractive,
        allow_cloud_fallback: !local_engine,
    };

    let v1_served = V1ServedDecision {
        role: v1_role,
        thinking_enabled: !thinking_off_role_names
            .iter()
            .any(|r| r.eq_ignore_ascii_case(v1_role.as_str())),
        tools_enabled: needs_tools,
        local_only: local_engine,
        device_plane: DevicePlane::SyclMain,
        swap_triggered: false,
        latency_us: 0,
    };

    let thinking_off_roles = thinking_off_role_names
        .iter()
        .filter_map(|name| parse_role(Some(name.as_str())))
        .collect();

    Some(ShadowWorkItem {
        req,
        v1_served,
        thinking_off_roles,
    })
}

/// Non-blocking, fire-and-forget shadow hook called from `chat_native.rs`.
///
/// Does nothing when `NOEVIA_AUTOROUTER_V2_SHADOW` is off, when the frame is Diary/journal/
/// temporary (`record: false`), or when the bounded shadow channel is full.
pub fn spawn(app: &crate::App, frame: &JValue) {
    if !app.config.autorouter_v2_shadow {
        return;
    }
    let Some(item) = build_work_item(frame, &app.config.thinking_off_roles) else {
        return;
    };
    if global_sender().try_send(item).is_err() {
        global_state()
            .dropped_full_total
            .fetch_add(1, Ordering::Relaxed);
    }
}

fn parse_role(raw: Option<&str>) -> Option<Role> {
    match raw {
        Some("fast") => Some(Role::Fast),
        Some("smart") => Some(Role::Smart),
        Some("code") => Some(Role::Code),
        Some("creative") => Some(Role::Creative),
        Some("vision") => Some(Role::Vision),
        Some("background_cpu") => Some(Role::BackgroundCpu),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_frame(extra: Vec<(&str, JValue)>, message: &str) -> JValue {
        let mut fields = vec![
            ("role", JValue::from("fast")),
            ("turn", JValue::obj([("message", JValue::from(message))])),
            (
                "provider",
                JValue::obj([("localEngine", JValue::Bool(true))]),
            ),
        ];
        fields.extend(extra);
        JValue::obj(fields)
    }

    #[test]
    fn diary_and_temporary_frames_emit_nothing() {
        let state = ShadowState::new();
        let off_roles = vec!["fast".to_owned()];

        let skipped_frames = vec![
            // Temporary chat: record=false on top-level frame
            mk_frame(vec![("record", JValue::Bool(false))], "Hello world"),
            // Temporary chat: record=false inside turn
            JValue::obj([
                ("role", JValue::from("fast")),
                (
                    "turn",
                    JValue::obj([
                        ("message", JValue::from("Hello world")),
                        ("record", JValue::Bool(false)),
                    ]),
                ),
            ]),
            // Diary space
            mk_frame(
                vec![("space", JValue::from("diary/2026"))],
                "Today was quiet",
            ),
            // Journal space
            mk_frame(
                vec![("space", JValue::from("journal"))],
                "Evening reflection",
            ),
            // Diary-tainted flag
            mk_frame(
                vec![("diaryTainted", JValue::Bool(true))],
                "Summarize notes",
            ),
            // Project isDiary flag
            mk_frame(
                vec![("project", JValue::obj([("isDiary", JValue::Bool(true))]))],
                "Draft reflection",
            ),
            // Explicit diary mention in message
            mk_frame(vec![("record", JValue::Bool(true))], "Summarize the diary"),
        ];

        for frame in &skipped_frames {
            assert!(should_skip_frame(frame));
            let item = build_work_item(frame, &off_roles);
            assert!(item.is_none(), "skipped frame must produce no work item");
            if let Some(w) = item {
                state.process(w);
            }
        }

        let turns = state
            .shadow_metrics
            .lock()
            .map(|m| m.turns_total)
            .unwrap_or(u64::MAX);
        assert_eq!(turns, 0, "Diary and temporary frames must emit nothing");
    }

    #[test]
    fn normal_frame_records_counts_only_and_bounded_channel_drops_when_full() {
        let state = ShadowState::new();
        let off_roles = vec!["fast".to_owned()];
        let sentinel = "PRIVATE_TEXT_SENTINEL_776655";
        let frame = mk_frame(
            vec![("record", JValue::Bool(true))],
            &format!("What is the capital of Norway? {sentinel}"),
        );

        assert!(!should_skip_frame(&frame));
        let item = build_work_item(&frame, &off_roles);
        assert!(item.is_some());
        if let Some(w) = item {
            state.process(w.clone());

            // Verify bounded channel drops cleanly when full without blocking.
            let (tx, _rx) = mpsc::channel::<ShadowWorkItem>(1);
            assert!(tx.try_send(w.clone()).is_ok());
            assert!(tx.try_send(w).is_err());
        }

        let (turns, json_ok, leaked) = state
            .shadow_metrics
            .lock()
            .map(|m| {
                let s = serde_json::to_string(&*m);
                let ok = s.is_ok();
                let leak = s.unwrap_or_default().contains(sentinel);
                (m.turns_total, ok, leak)
            })
            .unwrap_or((0, false, true));
        assert_eq!(turns, 1);
        assert!(json_ok);
        assert!(!leaked);
    }
}
