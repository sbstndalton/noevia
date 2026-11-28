//! Native reranker settings ownership and its authenticated consumer snapshot.
use crate::model_maint::v8_json::{self, W};
use crate::{
    identity, reply,
    reranker_settings::{self, quote, units, Environment, Input, InstalledModel, Settings},
    App,
};
use axum::{
    body::Body,
    http::{Method, Request, Response, StatusCode},
    response::IntoResponse,
};
use serde_json::{json, Value};
use server_store::{Reader, RustRerankerSettings, StoreError};
use sha2::Digest;
use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};
pub const PATH: &str = "/api/models/reranker";
fn unavailable() -> Response<Body> {
    reply::error(
        StatusCode::SERVICE_UNAVAILABLE,
        "Reranker settings are unavailable.",
        true,
    )
}
fn answer(code: u16, body: Value) -> Response<Body> {
    reply::json_text(
        StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        body.to_string(),
        true,
    )
}
fn setting(reader: &Reader<'_>, key: &str) -> Result<Option<String>, StoreError> {
    Ok(reader
        .row(
            "SELECT CAST(value AS BLOB) FROM settings WHERE key=?1",
            [key],
            |r| r.get::<_, Option<Vec<u8>>>(0),
        )?
        .flatten()
        .map(|s| String::from_utf8_lossy(&s).into_owned()))
}
fn machine(raw: Option<&str>) -> Option<(Vec<u16>, String)> {
    let state = v8_json::parse(&units(raw?)).ok()?;
    if !matches!(state.get("version"),W::Num(n) if *n==1.0) {
        return None;
    }
    let W::Arr(machines) = state.get("machines") else {
        return None;
    };
    let a = state.get("assignments").get("reranker");
    let W::Str(id) = a.get("machine") else {
        return None;
    };
    if id == &units("local") {
        return None;
    }
    let W::Num(port) = a.get("port") else {
        return None;
    };
    if !port.is_finite() || port.fract() != 0.0 {
        return None;
    }
    let m = machines.iter().find(|m| {
        matches!(m.get("id"),W::Str(value) if value==id)
            && matches!(m.get("name"), W::Str(_))
            && matches!(m.get("address"), W::Str(_))
    })?;
    let W::Str(address) = m.get("address") else {
        return None;
    };
    let mut url = address.clone();
    url.extend(units(&format!(":{}", js_json::number_to_string(*port))));
    let protocol = if matches!(a.get("protocol"),W::Str(s) if *s==units("llamacpp")) {
        "llamacpp"
    } else {
        "tei"
    };
    Some((url, protocol.into()))
}
fn load(reader: &Reader<'_>, env: Environment) -> Result<Settings, StoreError> {
    let stored = setting(reader, reranker_settings::KEY)?;
    let machines = setting(reader, "inference:machines")?;
    Ok(Settings::new(
        env,
        machine(machines.as_deref()),
        stored.as_deref(),
    ))
}
/// The reranker's effective environment, as `/v1/reranker/settings` gives it to Node, for this
/// process's own retrieval (`native_retrieval`). Blocking: run it on the blocking pool.
pub fn effective_env(app: &App) -> Result<std::collections::HashMap<String, String>, StoreError> {
    app.identity.store_blocking()?.read(|r| {
        Ok(load(r, app.config.reranker.0.clone())?
            .effective_env()
            .into_iter()
            .map(|(k, v)| (k, String::from_utf16_lossy(&v)))
            .collect())
    })
}
/// `NOEVIA_RUST_RERANK_READ=1`, read once. Unset, a caller keeps its Node round trip.
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| enabled_from(std::env::var("NOEVIA_RUST_RERANK_READ").ok().as_deref()))
}
fn enabled_from(value: Option<&str>) -> bool {
    value == Some("1")
}
/// The reranker configuration `/v1/reranker/settings` gives Node, read in process: the same revision,
/// effective environment and view, without the HTTP round trip.
#[derive(Clone)]
pub struct Snapshot {
    pub revision: String,
    pub env: reranker_settings::EffectiveEnvironment,
    pub view: reranker_settings::View,
}
impl Snapshot {
    /// The effective environment serialized losslessly as JavaScript JSON (identical to `/v1/reranker/settings`).
    pub fn effective_env_json(&self) -> String {
        reranker_settings::effective_env_json(&self.env)
    }
    /// The `/v1/reranker/settings` JSON payload for this snapshot (`env`, `view`, `revision`).
    pub fn internal_json(&self) -> String {
        format!(
            "{{\"env\":{},\"view\":{},\"revision\":{}}}",
            self.effective_env_json(),
            self.view.json(),
            quote(&units(&self.revision))
        )
    }
    /// SHA-256 change-detection fingerprint over `[revision, env, view.choice, view.source]`.
    ///
    /// `env` is serialized via [`Self::effective_env_json`] in sorted `BTreeMap` key order
    /// (including `RERANK_API_KEY` and preserving lone UTF-16 surrogates via `v8_json::quote`).
    /// Because `/v1/reranker/settings` emits that same `env` JSON via [`Self::internal_json`],
    /// this hash is byte-equal to Node `rerank-settings.cjs`'s `JSON.stringify([revision, env,
    /// view.choice, view.source])` fingerprint for standard string env keys (including across a
    /// `NOEVIA_RUST_RERANK_READ` flip).
    pub fn fingerprint(&self) -> String {
        let choice = self
            .view
            .choice
            .as_deref()
            .map(quote)
            .unwrap_or_else(|| "null".into());
        let json = format!(
            "[{},{},{choice},{}]",
            quote(&units(&self.revision)),
            self.effective_env_json(),
            quote(&units(self.view.source))
        );
        sha2::Sha256::digest(json)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
    /// rerankTarget(effectiveEnv()) over this read.
    pub fn rerank_target(&self) -> reranker_settings::RerankTarget {
        reranker_settings::rerank_target_effective(&self.env)
    }
}
/// The reranker configuration, read in process. Blocking: run it on the blocking pool.
pub fn read(app: &App, installed: Option<&[InstalledModel]>) -> Result<Snapshot, StoreError> {
    app.identity.store_blocking()?.read(|r| {
        let settings = load(r, app.config.reranker.0.clone())?;
        // The reader transaction pins configuration and generation to one SQLite snapshot.
        let generation = setting(r, "rerank:revision")?.unwrap_or_else(|| "0".into());
        let generation = generation
            .parse::<u64>()
            .map_err(|_| StoreError::NotOwned("invalid reranker revision".into()))?;
        // Retain the private client protocol shape; the generation is shared, never App-local.
        Ok(Snapshot {
            revision: format!("00000000000000000000000000000000:{generation}"),
            env: settings.effective_env(),
            view: settings.view(installed),
        })
    })
}
/// [`read`] when `NOEVIA_RUST_RERANK_READ=1`; `None` keeps the caller's Node path.
pub fn read_if_enabled(
    app: &App,
    installed: Option<&[InstalledModel]>,
) -> Option<Result<Snapshot, StoreError>> {
    enabled().then(|| read(app, installed))
}

pub async fn internal(app: Arc<App>, installed: Option<Vec<InstalledModel>>) -> Response<Body> {
    let result = tokio::task::spawn_blocking(move || {
        read(&app, installed.as_deref()).map(|snapshot| snapshot.internal_json())
    })
    .await;
    match result {
        Ok(Ok(body)) => reply::json_text(StatusCode::OK, body, true),
        _ => unavailable(),
    }
}
pub async fn serve(
    app: &Arc<App>,
    conn: crate::serve::Conn,
    req: Request<Body>,
    path: String,
) -> Response<Body> {
    if path != PATH {
        return app.proxy.forward(conn.peer, req).await;
    }
    let (parts, body) = req.into_parts();
    let creds = identity::creds_of(&parts);
    let layer = app.identity.clone();
    let now = identity::now_ms();
    let id = match tokio::task::spawn_blocking(move || layer.gate_blocking(&creds, PATH, now)).await
    {
        Ok(Ok(id)) => id,
        Ok(Err(r)) => return r.into_response(),
        _ => return unavailable(),
    };
    if id.user.role != server_auth::Role::Admin {
        return reply::error(StatusCode::FORBIDDEN, "administrator required", true);
    }
    let method = parts.method;
    if !matches!(method, Method::GET | Method::PUT | Method::DELETE) {
        return reply::error(StatusCode::METHOD_NOT_ALLOWED, "method not allowed", true);
    }
    // Node obtained its best-effort catalogue before reading a PUT body.
    let response = crate::model_state_routes::serve(app, "/api/models/installed", true).await;
    let installed = if response.status() == StatusCode::OK {
        axum::body::to_bytes(response.into_body(), 8 * 1024 * 1024)
            .await
            .ok()
            .and_then(|b| reranker_settings::parse_installed(&b))
    } else {
        None
    };
    let input = if method == Method::PUT {
        let bytes = match tokio::time::timeout(
            Duration::from_secs(10),
            axum::body::to_bytes(body, 1024 * 1024),
        )
        .await
        {
            Ok(Ok(b)) => b,
            _ => {
                return answer(
                    400,
                    json!({"error":"invalid JSON","errorId":"invalidInput"}),
                )
            }
        };
        match reranker_settings::parse_input(&bytes) {
            Some(v) => v,
            None => {
                return answer(
                    400,
                    json!({"error":"invalid JSON","errorId":"invalidInput"}),
                )
            }
        }
    } else {
        Input::default()
    };
    let app = app.clone();
    let actor = id.user.id;
    let result = tokio::task::spawn_blocking(move || -> Result<Result<String, reranker_settings::Refusal>, StoreError> {
        if method == Method::GET {
            return app.identity.store_blocking()?.read(|r| {
                Ok(Ok(load(r, app.config.reranker.0.clone())?.view_json(installed.as_deref())))
            });
        }
        let written = app.writes.writer()?.write(|tx| {
            let mut settings = load(&tx.reader(), app.config.reranker.0.clone())?;
            let (action, detail) = if method == Method::DELETE || input.reset {
                let had = settings.saved.is_some();
                tx.set_reranker_configuration(RustRerankerSettings::owned(), None)?;
                settings.saved = None;
                ("rerank.reset", json!({"hadSaved": had}).to_string())
            } else {
                let next = match settings.validate(&input, installed.as_deref()) {
                    Ok(next) => next,
                    Err(r) => return Ok(Err(r)),
                };
                let picked = settings.options(installed.as_deref()).into_iter()
                    .find(|o| Some(&o.id) == next.choice.as_ref());
                let backend = picked.as_ref().map(|p| quote(&units(p.backend))).unwrap_or_else(|| "null".into());
                let model = picked.as_ref().map(|p| quote(&p.model)).unwrap_or_else(|| "null".into());
                let detail = format!("{{\"enabled\":{},\"backend\":{},\"model\":{}}}", next.enabled, backend, model);
                tx.set_reranker_configuration(RustRerankerSettings::owned(), Some(&next.json()))?;
                settings.saved = Some(next);
                ("rerank.configure", detail)
            };
            tx.execute(
                "INSERT INTO audit_events(actor_user_id,target_user_id,action,detail,created_at) VALUES(?1,?1,?2,?3,?4)",
                server_store::rusqlite::params![actor, action, detail, identity::now_ms()],
            )?;
            Ok(Ok(settings.view_json(installed.as_deref())))
        })?;
        Ok(written)
    }).await;
    match result {
        Ok(Ok(Ok(body))) => reply::json_text(StatusCode::OK, body, true),
        Ok(Ok(Err(r))) => answer(r.status, r.body),
        _ => unavailable(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_switch_is_exactly_one() {
        assert!(!enabled_from(None));
        assert!(!enabled_from(Some("true")));
        assert!(!enabled_from(Some(" 1")));
        assert!(enabled_from(Some("1")));
    }

    #[test]
    fn public_json_field_order() {
        let settings = Settings::new(
            [("RERANK_BACKEND".into(), "tei".into())]
                .into_iter()
                .collect(),
            None,
            None,
        );
        assert_eq!(
            settings.view_json(None),
            r#"{"enabled":false,"choice":"tei","source":"deployment","options":[{"id":"tei","backend":"tei","model":"gte-multilingual-reranker-base"}]}"#
        );
    }
    #[test]
    fn input_accepts_json_parse_overflow_deep_and_surrogate_fields(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use reranker_settings::{parse_input, ChoiceInput};
        for bytes in [
            br#"{"enabled":false,"unused":1e999}"#.as_slice(),
            br#"{"enabled":false,"unused":"\ud800"}"#.as_slice(),
        ] {
            assert_eq!(parse_input(bytes).ok_or("input")?.enabled, Some(false));
        }
        assert_eq!(
            parse_input(br#"{"enabled":false,"choice":"\ud800"}"#)
                .ok_or("input")?
                .choice,
            ChoiceInput::Text(vec![0xd800])
        );
        assert!(parse_input(b"{").is_none());
        let deep = format!(
            "{{\"enabled\":false,\"unused\":{}0{}}}",
            "[".repeat(256),
            "]".repeat(256)
        );
        assert_eq!(
            parse_input(deep.as_bytes()).ok_or("input")?.enabled,
            Some(false)
        );
        Ok(())
    }
    #[test]
    fn machine_row_accepts_legacy_utf16_names_and_javascript_numbers() {
        let parsed = machine(Some(
            r#"{"version":1.0,"machines":[{"id":"synthetic","name":"\ud800","address":"http://synthetic-host"}],"assignments":{"reranker":{"machine":"synthetic","port":9000.0,"protocol":"llamacpp"}},"unused":1e999}"#,
        ));
        assert_eq!(
            parsed,
            Some((units("http://synthetic-host:9000"), "llamacpp".into()))
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn snapshot_preserves_lone_surrogate_model_name_and_matches_http_response(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let db = server_store::rusqlite::Connection::open(server_store::db_path(dir.path()))?;
        db.execute_batch(include_str!(
            "../../../crates/server-store/tests/fixtures/node-schema.sql"
        ))?;
        db.execute(
            "INSERT INTO settings(key,value) VALUES(?1,?2)",
            [
                reranker_settings::KEY,
                r#"{"enabled":true,"choice":"llamacpp:\ud800","unused":1e999}"#,
            ],
        )?;
        let data = dir.path().to_string_lossy().into_owned();
        let config = crate::config::Config::from_lookup(|k| match k {
            "NOEVIA_LEGACY_UPSTREAM" => Some("http://127.0.0.1:9".into()),
            "UI_DATA_DIR" => Some(data.clone()),
            "RERANK_BACKEND" => Some("llamacpp".into()),
            "RERANK_BASE_URL" => Some("http://synthetic-engine".into()),
            _ => None,
        })?;
        let app = App::new(config);

        // HTTP /v1/reranker/settings response
        let resp = internal(Arc::clone(&app), None).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let http_bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024).await?;
        let http_text = String::from_utf8(http_bytes.to_vec())?;
        assert!(
            http_text.contains(r#""RERANK_MODEL":"\ud800""#),
            "HTTP env must preserve lone surrogate: {http_text}"
        );
        let http_doc = v8_json::parse(&units(&http_text)).map_err(|_| "parse http")?;
        let http_model = match http_doc.get("env").get("RERANK_MODEL") {
            W::Str(u) => u.clone(),
            _ => return Err("missing HTTP RERANK_MODEL".into()),
        };
        assert_eq!(http_model, vec![0xd800]);

        // In-process snapshot read
        let app_read = Arc::clone(&app);
        let snap = tokio::task::spawn_blocking(move || read(&app_read, None)).await??;
        assert_eq!(snap.env.get("RERANK_MODEL"), Some(&http_model));
        assert!(
            snap.effective_env_json()
                .contains(r#""RERANK_MODEL":"\ud800""#),
            "snapshot env json: {}",
            snap.effective_env_json()
        );
        let target = snap.rerank_target();
        assert_eq!(target.model.as_deref(), Some(http_model.as_slice()));
        let target_json = target.json_text();
        assert!(
            target_json.contains(r#""model":"\ud800""#),
            "serialized target model must match HTTP response: {target_json}"
        );
        assert!(
            !target_json.contains("\u{fffd}") && !target_json.contains(r"\ufffd"),
            "must not replace lone surrogate with U+FFFD: {target_json}"
        );
        let target_doc = v8_json::parse(&units(&target_json)).map_err(|_| "parse target")?;
        let target_model = match target_doc.get("model") {
            W::Str(u) => u.clone(),
            _ => return Err("missing serialized target model".into()),
        };
        assert_eq!(target_model, http_model);

        // Change detection must distinguish distinct lone surrogates and U+FFFD.
        let fp_d800 = snap.fingerprint();
        db.execute(
            "INSERT OR REPLACE INTO settings(key,value) VALUES(?1,?2)",
            [
                reranker_settings::KEY,
                r#"{"enabled":true,"choice":"llamacpp:\ud801"}"#,
            ],
        )?;
        let app_read2 = Arc::clone(&app);
        let snap_d801 = tokio::task::spawn_blocking(move || read(&app_read2, None)).await??;
        assert_ne!(
            fp_d800,
            snap_d801.fingerprint(),
            "distinct lone surrogates must produce distinct fingerprints"
        );
        db.execute(
            "INSERT OR REPLACE INTO settings(key,value) VALUES(?1,?2)",
            [
                reranker_settings::KEY,
                r#"{"enabled":true,"choice":"llamacpp:\ufffd"}"#,
            ],
        )?;
        let app_read3 = Arc::clone(&app);
        let snap_fffd = tokio::task::spawn_blocking(move || read(&app_read3, None)).await??;
        assert_ne!(fp_d800, snap_fffd.fingerprint());
        assert_ne!(snap_d801.fingerprint(), snap_fffd.fingerprint());
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn internal_response_shares_snapshot_and_matches_node_fingerprint_order(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let db = server_store::rusqlite::Connection::open(server_store::db_path(dir.path()))?;
        db.execute_batch(include_str!(
            "../../../crates/server-store/tests/fixtures/node-schema.sql"
        ))?;
        db.execute(
            "INSERT INTO settings(key,value) VALUES('rerank:revision','7')",
            [],
        )?;
        db.execute(
            "INSERT INTO settings(key,value) VALUES(?1,?2)",
            [reranker_settings::KEY, r#"{"enabled":true,"choice":"tei"}"#],
        )?;
        let data = dir.path().to_string_lossy().into_owned();
        let config = crate::config::Config::from_lookup(|k| match k {
            "NOEVIA_LEGACY_UPSTREAM" => Some("http://127.0.0.1:9".into()),
            "UI_DATA_DIR" => Some(data.clone()),
            "RERANK_BACKEND" => Some("tei".into()),
            "RERANK_BASE_URL" => Some("http://synthetic-rerank:8080".into()),
            "RERANK_API_KEY" => Some("synthetic-key".into()),
            _ => None,
        })?;
        let app = App::new(config);

        let resp = internal(Arc::clone(&app), None).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let http_text = String::from_utf8(
            axum::body::to_bytes(resp.into_body(), 1024 * 1024)
                .await?
                .to_vec(),
        )?;

        let app_read = Arc::clone(&app);
        let snap = tokio::task::spawn_blocking(move || read(&app_read, None)).await??;
        assert_eq!(snap.revision, "00000000000000000000000000000000:7");
        assert_eq!(http_text, snap.internal_json());

        // Emulate Node rerank-settings.cjs: parse internal JSON (preserving object key order),
        // then sha256(JSON.stringify([value.revision, value.env, value.view.choice, value.view.source])).
        let parsed: Value = serde_json::from_str(&http_text)?;
        let view = parsed.get("view").ok_or("missing view")?;
        let node_tuple = format!(
            "[{},{},{},{}]",
            parsed.get("revision").ok_or("missing revision")?,
            parsed.get("env").ok_or("missing env")?,
            view.get("choice").ok_or("missing choice")?,
            view.get("source").ok_or("missing source")?,
        );
        let node_fp: String = sha2::Sha256::digest(node_tuple)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(snap.fingerprint(), node_fp);
        Ok(())
    }
}
