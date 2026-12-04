//! noevia-rs#690: the toolbox catalogue a project create, configuration, instruction skills and
//! uploads read is the front's own composition (project_catalogue.rs: the chat facts plus its MCP
//! discovery); core's `project-catalogue.json` is not read. A test that builds its own front installs
//! it here before the front serves: a fixed discovery that has answered with no MCP box, and a fresh
//! chat facts file naming the built-in boxes. Synthetic only.
#![allow(dead_code, clippy::unwrap_used)]
use noevia_server::mcp_discovery_actor::{Snapshot, Unavailable};
use noevia_server::mcp_discovery_backend::{Handle, Source};
use noevia_server::App;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

struct Answered(Arc<Snapshot>);

impl Source for Answered {
    fn discover<'a>(
        &'a self,
        _force: bool,
    ) -> Pin<Box<dyn Future<Output = Result<Arc<Snapshot>, Unavailable>> + Send + 'a>> {
        Box::pin(async move { Ok(self.current()) })
    }
    fn current(&self) -> Arc<Snapshot> {
        Arc::clone(&self.0)
    }
}

/// The catalogue: `selectable` built-in boxes a project may select, `connectors` known but not
/// selectable (core's connector boxes), `defaults` a create without a selection takes.
pub fn install(
    app: &Arc<App>,
    data: &std::path::Path,
    selectable: &[&str],
    connectors: &[&str],
    defaults: &[&str],
) {
    let snap = Snapshot {
        generation: 1,
        enabled: true,
        ..Snapshot::default()
    };
    let source: Arc<dyn Source> = Arc::new(Answered(Arc::new(snap)));
    let _ = app
        .mcp_discovery
        .set(Some(Arc::new(Handle::configured(&app.config.mcp, source))));
    let builtin: Vec<serde_json::Value> = selectable
        .iter()
        .chain(connectors)
        .map(|id| serde_json::json!({"id": id, "label": id, "description": "d", "source": "builtin", "reads": [], "tools": []}))
        .collect();
    let facts = serde_json::json!({
        "version": 1, "kind": "toolbox-chat-facts", "writtenAt": noevia_server::identity::now_ms(),
        "everyMs": 600_000, "builtin": builtin, "defaults": defaults, "connectorBoxes": connectors,
        "harnessEnabled": false, "hasRepositories": false, "prefill": {"targetMs": 1250, "models": {}},
    });
    std::fs::write(data.join("toolbox-chat-facts.json"), facts.to_string()).unwrap();
}
