//! Looped Depth (the engine's `loop_adapter`): the capability read and the per-request ask.
//!
//! An engine build that can run a model's layers more than once advertises it on `GET /props` (the
//! llama-strata-sycl contract, docs/looped-depth-and-model-tiers.md of that repo):
//! `"loop_adapter": {"loaded": true, "enabled": false, "depth": 1, "max_depth": 3, "cd_omega": 0.0, "default_cd_omega": 0.0, ..}`
//! and takes, per `POST /v1/chat/completions`, `"loop_depth": N` (1 = off, 2..max_depth = passes) and an optional
//! `"loop_cd_omega"`. This front reads the capability either way the engine or its brief names it: `loaded` or
//! `available` is `true`, `max_depth` is 2 or more, and the live default is `default_depth`, else `depth`, else 1.
//! It only **reads** the advertisement (`/props?model=<id>&autoload=false`, read-only; it never calls the engine's
//! `POST /loop`) and passes a request's depth on.
//!
//! - **Capability** ([`LoopAdapter`]): shown on each loaded chat row of `GET /api/models/installed` as
//!   `loopAdapter: {available, maxDepth, defaultDepth}`. The key is absent when the engine does not advertise the
//!   feature, says it is not loaded, does not answer, or answers something malformed (never an error). The
//!   verdict is cached per engine and model ([`LoopCaps`]): 5 min when available or not, 30 s when the engine did
//!   not answer. Only a loaded model is probed (`autoload=false` would fail on the others); an unloaded one is
//!   read from the cache alone.
//! - **Request** ([`Ask`]): `POST /api/chat` may carry `loop_depth` (an integer 1..=[`DEPTH_CAP`]) or
//!   `looped` (a boolean: true is the advertised `max_depth`, false is 1), and `loop_cd_omega` (a number
//!   0..=[`CD_OMEGA_MAX`], the part of the engine's range the web offers). A wrong type or an out-of-range value
//!   is a 400 with the fixed code [`INVALID_CODE`]; `loop_depth` outranks `looped`. A depth above the advertised
//!   `max_depth` is clamped to it.
//! - **Passed on** only for a model of this machine's own engine whose capability is available, when the resolved
//!   depth is above 1: an engine without the feature, a cloud or provider model, and depth 1 all send the request
//!   exactly as before (see [`resolve`]). The one exception is an explicit Off (`loop_depth: 1` or
//!   `looped: false`) to an engine that says its live default is already above 1: then `loop_depth: 1` goes
//!   along, so Off means off.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Response, StatusCode};
use js_json::{wtf16, JValue};
use serde_json::Value;

use crate::model_maint::router::Router;
use crate::reply;

/// The deepest loop this front reads from an engine or a request (the engine allows 16; Looped-Qwen4 advertises 3).
pub const DEPTH_CAP: u8 = 16;
/// The largest `loop_cd_omega` a request may carry.
pub const CD_OMEGA_MAX: f64 = 0.25;
/// The fixed machine code of a 400 for an invalid `loop_depth` / `looped` / `loop_cd_omega`.
pub const INVALID_CODE: &str = "chat_loop_invalid";
/// The 400's text.
pub const INVALID_TEXT: &str =
    "The loop depth for this message is not valid. Use a whole number from 1 up, or true or false.";
/// How long one `/props` probe may take (the list read must not wait on a slow engine).
pub const PROBE_TIMEOUT: Duration = Duration::from_millis(2000);
/// Cache lifetimes: available, advertised as absent or off, no usable answer.
pub const TTL_AVAILABLE: Duration = Duration::from_secs(5 * 60);
pub const TTL_ABSENT: Duration = Duration::from_secs(5 * 60);
pub const TTL_UNKNOWN: Duration = Duration::from_secs(30);
/// At most this many models are kept, the oldest written first out.
pub const MAX_MODELS: usize = 64;

/// What an engine advertises for one model (the absent verdict is `None`). `default_depth` is the engine's live
/// default for a request that names none (1 = off).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopAdapter {
    pub max_depth: u8,
    pub default_depth: u8,
}

impl LoopAdapter {
    /// `{"available":true,"maxDepth":n,"defaultDepth":n}` as the web reads it.
    pub fn to_json(self) -> JValue {
        JValue::obj([
            ("available", JValue::Bool(true)),
            ("maxDepth", JValue::Num(f64::from(self.max_depth))),
            ("defaultDepth", JValue::Num(f64::from(self.default_depth))),
        ])
    }
}

fn depth_in(v: &Value, lo: u8, hi: u8) -> Option<u8> {
    let n = v.as_u64()?;
    let n = u8::try_from(n).ok()?;
    (lo..=hi).contains(&n).then_some(n)
}

/// The capability in a `/props` answer. `None`: no `loop_adapter`; neither `loaded` nor `available` present, one of
/// them not a boolean, or the two disagreeing; not `true`; or a field that is not what the engine documents
/// (`max_depth` an integer 2..=[`DEPTH_CAP`]; the live default, `default_depth` else `depth`, an integer
/// 1..=`max_depth` when present).
pub fn from_props(props: &Value) -> Option<LoopAdapter> {
    let a = props.get("loop_adapter")?.as_object()?;
    let flag = |k: &str| -> Option<Option<bool>> {
        match a.get(k) {
            None => Some(None),
            Some(Value::Bool(b)) => Some(Some(*b)),
            Some(_) => None,
        }
    };
    let on = match (flag("loaded")?, flag("available")?) {
        (None, None) => return None,
        (Some(x), None) | (None, Some(x)) => x,
        (Some(x), Some(y)) if x == y => x,
        _ => return None,
    };
    if !on {
        return None;
    }
    let max_depth = depth_in(a.get("max_depth")?, 2, DEPTH_CAP)?;
    let default_depth = match a.get("default_depth").or_else(|| a.get("depth")) {
        None | Some(Value::Null) => 1,
        Some(v) => depth_in(v, 1, max_depth)?,
    };
    Some(LoopAdapter {
        max_depth,
        default_depth,
    })
}

type Entry = (String, Option<LoopAdapter>, Instant);

/// The per-model capability cache.
#[derive(Default)]
pub struct LoopCaps {
    cache: Mutex<Vec<Entry>>,
}

impl LoopCaps {
    pub fn new() -> LoopCaps {
        LoopCaps::default()
    }

    pub fn remember(&self, key: &str, verdict: Option<LoopAdapter>, ttl: Duration) {
        let Ok(mut c) = self.cache.lock() else {
            return;
        };
        c.retain(|(m, _, _)| m != key);
        c.push((key.to_owned(), verdict, Instant::now() + ttl));
        while c.len() > MAX_MODELS {
            c.remove(0);
        }
    }

    /// The cache key: the engine’s address and the model, so two engines never share a verdict.
    pub fn key(router: &Router, model: &str) -> String {
        format!("{}\n{model}", router.base())
    }

    /// The cached verdict for `key`: `Some(None)` is a held "not available", `None` is nothing held (or expired).
    pub fn hit(&self, key: &str) -> Option<Option<LoopAdapter>> {
        let c = self.cache.lock().ok()?;
        c.iter()
            .find(|(m, _, until)| m == key && Instant::now() < *until)
            .map(|(_, v, _)| *v)
    }

    pub fn size(&self) -> usize {
        self.cache.lock().map_or(0, |c| c.len())
    }

    /// The model's capability: the cache, else (`probe`) one read-only `/props` lookup. Never an error:
    /// no router, an unreachable or non-OK `/props`, a body that is not a JSON object, or a malformed
    /// field all read as not available.
    pub async fn adapter(
        &self,
        router: Option<&Router>,
        model: &str,
        probe: bool,
    ) -> Option<LoopAdapter> {
        let router = router?;
        let key = LoopCaps::key(router, model);
        if let Some(v) = self.hit(&key) {
            return v;
        }
        if !probe {
            return None;
        }
        let q = format!(
            "/props?model={}&autoload=false",
            crate::gdrive::encode_uri_component(model)
        );
        let (verdict, ttl) = match router.get(&q, None, PROBE_TIMEOUT).await {
            Ok(r) if r.ok => match r.body.as_ref() {
                Some(b) => match from_props(b) {
                    Some(a) => (Some(a), TTL_AVAILABLE),
                    None => (None, TTL_ABSENT),
                },
                None => (None, TTL_UNKNOWN),
            },
            _ => (None, TTL_UNKNOWN),
        };
        self.remember(&key, verdict, ttl);
        verdict
    }
}

/// The process's cache.
pub fn caps() -> &'static LoopCaps {
    static CAPS: OnceLock<LoopCaps> = OnceLock::new();
    CAPS.get_or_init(LoopCaps::new)
}

/// What the body of a `POST /api/chat` asked for, as read (not yet checked against any engine).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Ask {
    pub depth: Option<u8>,
    pub looped: Option<bool>,
    pub cd_omega: Option<f64>,
}

impl Ask {
    /// The body named a depth or `looped`: only then is the engine\u2019s capability looked up.
    pub fn is_set(&self) -> bool {
        self.depth.is_some() || self.looped.is_some()
    }
}

/// The body's loop fields are not valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Invalid;

/// Reads `loop_depth`, `looped` and `loop_cd_omega` from a parsed chat body (an object). A field that is
/// absent, `null` or `undefined` asks for nothing.
pub fn parse(body: &JValue) -> Result<Ask, Invalid> {
    let depth = match body.get("loop_depth") {
        v if v.is_nullish() => None,
        JValue::Num(n) if n.fract() == 0.0 && (1.0..=f64::from(DEPTH_CAP)).contains(n) =>
        {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            Some(*n as u8)
        }
        _ => return Err(Invalid),
    };
    let looped = match body.get("looped") {
        v if v.is_nullish() => None,
        JValue::Bool(b) => Some(*b),
        _ => return Err(Invalid),
    };
    let cd_omega = match body.get("loop_cd_omega") {
        v if v.is_nullish() => None,
        JValue::Num(n) if n.is_finite() && (0.0..=CD_OMEGA_MAX).contains(n) => Some(*n),
        _ => return Err(Invalid),
    };
    Ok(Ask {
        depth,
        looped,
        cd_omega,
    })
}

/// What goes into the engine request: a depth above 1, and the optional `loop_cd_omega`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wire {
    pub depth: u8,
    pub cd_omega: Option<f64>,
}

/// What to send for `ask` on a model whose capability is `adapter` and that this machine's own engine
/// serves (`local_engine`). `None` (send nothing, the request stays as it was): no ask, a cloud or provider
/// model, an engine that does not advertise the feature, or a resolved depth of 1 or less. The one depth-1 send
/// is an explicit Off to an engine whose live default is already above 1 (so Off means off).
/// `loop_depth` outranks `looped`; a depth above the advertised `max_depth` is clamped to it.
pub fn resolve(ask: &Ask, local_engine: bool, adapter: Option<LoopAdapter>) -> Option<Wire> {
    if !local_engine {
        return None;
    }
    let adapter = adapter?;
    let wanted = match (ask.depth, ask.looped) {
        (Some(d), _) => d,
        (None, Some(true)) => adapter.max_depth,
        (None, Some(false)) => 1,
        (None, None) => return None,
    };
    let depth = wanted.min(adapter.max_depth);
    if depth > 1 {
        return Some(Wire {
            depth,
            cd_omega: ask.cd_omega,
        });
    }
    (adapter.default_depth > 1).then_some(Wire {
        depth: 1,
        cd_omega: None,
    })
}

fn coded(status: StatusCode, error: &str, code: &str) -> Response<Body> {
    let body = wtf16::stringify(&JValue::obj([
        ("error", JValue::from(error)),
        ("code", JValue::from(code)),
    ]))
    .unwrap_or_else(|| "{\"error\":\"Request failed\"}".to_owned());
    reply::json_text(status, body, true)
}

/// 400 `{ error, code: "chat_loop_invalid" }`.
pub fn invalid_response() -> Response<Body> {
    coded(StatusCode::BAD_REQUEST, INVALID_TEXT, INVALID_CODE)
}

/// Adds `loopAdapter` to each row of the installed list whose model has the capability: a loaded chat row is
/// probed (concurrently, cached), any other is read from the cache alone. Rows without it are left
/// exactly as they were.
pub async fn annotate(router: Option<&Router>, rows: &mut [JValue]) {
    let wanted: Vec<(usize, String, bool)> = rows
        .iter()
        .enumerate()
        .filter_map(|(i, r)| {
            let name = r.get("name").as_str()?.to_owned();
            // Only a loaded chat model is asked (an embedding or other sidecar never is).
            let loaded = r.get("loaded") == &JValue::Bool(true)
                && r.get("chatCapable") == &JValue::Bool(true);
            Some((i, name, loaded))
        })
        .collect();
    let found =
        futures_util::future::join_all(wanted.into_iter().map(|(i, name, loaded)| async move {
            (i, caps().adapter(router, &name, loaded).await)
        }))
        .await;
    for (i, adapter) in found {
        if let (Some(a), Some(JValue::Obj(items))) = (adapter, rows.get_mut(i)) {
            wtf16::set(items, "loopAdapter", a.to_json());
        }
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests {
    use super::*;
    use serde_json::json;

    fn adapter(max: u8) -> Option<LoopAdapter> {
        Some(LoopAdapter {
            max_depth: max,
            default_depth: 1,
        })
    }

    fn body(s: &str) -> JValue {
        wtf16::parse(s).unwrap()
    }

    #[test]
    fn the_capability_is_read_from_props() {
        let ok = json!({"loop_adapter": {"available": true, "max_depth": 3, "default_depth": 1, "default_cd_omega": 0.0}});
        assert_eq!(from_props(&ok), adapter(3));
        // The engine's own shape: loaded / enabled / depth / max_depth / cd_omega / default_cd_omega / has_dflash_bridges.
        let spec = json!({"loop_adapter": {"loaded": true, "enabled": false, "depth": 1, "max_depth": 3, "cd_omega": 0.0, "default_cd_omega": 0.0, "has_dflash_bridges": false}});
        assert_eq!(from_props(&spec), adapter(3));
        let on =
            json!({"loop_adapter": {"loaded": true, "enabled": true, "depth": 3, "max_depth": 3}});
        assert_eq!(
            from_props(&on),
            Some(LoopAdapter {
                max_depth: 3,
                default_depth: 3
            })
        );
        let both = json!({"loop_adapter": {"loaded": true, "available": true, "max_depth": 2}});
        assert_eq!(from_props(&both), adapter(2));
        let no_default = json!({"loop_adapter": {"available": true, "max_depth": 2}});
        assert_eq!(from_props(&no_default), adapter(2));
        let deeper_default =
            json!({"loop_adapter": {"available": true, "max_depth": 3, "default_depth": 2}});
        assert_eq!(
            from_props(&deeper_default),
            Some(LoopAdapter {
                max_depth: 3,
                default_depth: 2
            })
        );
    }

    #[test]
    fn an_absent_off_or_malformed_advertisement_is_not_available() {
        for props in [
            json!({}),
            json!({"chat_template": "x"}),
            json!({"loop_adapter": null}),
            json!({"loop_adapter": "yes"}),
            json!({"loop_adapter": []}),
            json!({"loop_adapter": {"available": false, "max_depth": 3}}),
            // No adapter loaded: the engine says so (max_depth 1).
            json!({"loop_adapter": {"loaded": false, "enabled": false, "depth": 1, "max_depth": 1}}),
            json!({"loop_adapter": {"loaded": true, "enabled": false, "depth": 1, "max_depth": 1}}),
            json!({"loop_adapter": {"loaded": "true", "max_depth": 3}}),
            json!({"loop_adapter": {"loaded": 1, "max_depth": 3}}),
            json!({"loop_adapter": {"loaded": true, "available": false, "max_depth": 3}}),
            json!({"loop_adapter": {"loaded": true, "depth": 4, "max_depth": 3}}),
            json!({"loop_adapter": {"loaded": true, "depth": "1", "max_depth": 3}}),
            json!({"loop_adapter": {"enabled": true, "max_depth": 3}}),
            json!({"loop_adapter": {"available": "true", "max_depth": 3}}),
            json!({"loop_adapter": {"available": 1, "max_depth": 3}}),
            json!({"loop_adapter": {"max_depth": 3}}),
            json!({"loop_adapter": {"available": true}}),
            json!({"loop_adapter": {"available": true, "max_depth": "3"}}),
            json!({"loop_adapter": {"available": true, "max_depth": 3.5}}),
            json!({"loop_adapter": {"available": true, "max_depth": 1}}),
            json!({"loop_adapter": {"available": true, "max_depth": 0}}),
            json!({"loop_adapter": {"available": true, "max_depth": -2}}),
            json!({"loop_adapter": {"available": true, "max_depth": 17}}),
            json!({"loop_adapter": {"available": true, "max_depth": 99}}),
            json!({"loop_adapter": {"available": true, "max_depth": 3, "default_depth": 4}}),
            json!({"loop_adapter": {"available": true, "max_depth": 3, "default_depth": 0}}),
            json!({"loop_adapter": {"available": true, "max_depth": 3, "default_depth": "1"}}),
            json!([1, 2]),
            json!("props"),
            json!(null),
        ] {
            assert_eq!(from_props(&props), None, "{props}");
        }
    }

    #[test]
    fn the_cache_holds_verdicts_and_is_bounded() {
        let c = LoopCaps::new();
        assert_eq!(c.hit("m"), None);
        let a = Router::new("http://127.0.0.1:1", None).unwrap();
        let b = Router::new("http://127.0.0.1:2", None).unwrap();
        let (ka, kb) = (LoopCaps::key(&a, "m"), LoopCaps::key(&b, "m"));
        assert_ne!(ka, kb, "two engines never share a verdict");
        c.remember(&ka, adapter(3), TTL_AVAILABLE);
        assert_eq!(c.hit(&ka), Some(adapter(3)));
        assert_eq!(c.hit(&kb), None);
        c.remember("m", adapter(3), TTL_AVAILABLE);
        c.remember("m", None, TTL_ABSENT);
        assert_eq!(c.hit("m"), Some(None));
        c.remember("gone", adapter(3), Duration::ZERO);
        assert_eq!(c.hit("gone"), None, "an expired verdict is not a hit");
        for k in 0..70 {
            c.remember(&format!("qa-{k}"), None, TTL_ABSENT);
        }
        assert_eq!(c.size(), MAX_MODELS);
        assert_eq!(c.hit("qa-0"), None);
        assert_eq!(c.hit("qa-69"), Some(None));
    }

    #[test]
    fn the_request_fields_are_validated() {
        assert_eq!(parse(&body("{}")).unwrap(), Ask::default());
        assert_eq!(
            parse(&body(
                r#"{"loop_depth":null,"looped":null,"loop_cd_omega":null}"#
            ))
            .unwrap(),
            Ask::default()
        );
        assert_eq!(parse(&body(r#"{"loop_depth":2}"#)).unwrap().depth, Some(2));
        assert_eq!(
            parse(&body(r#"{"loop_depth":16}"#)).unwrap().depth,
            Some(16)
        );
        assert_eq!(parse(&body(r#"{"loop_depth":1}"#)).unwrap().depth, Some(1));
        assert_eq!(
            parse(&body(r#"{"loop_depth":2.0}"#)).unwrap().depth,
            Some(2)
        );
        assert_eq!(
            parse(&body(r#"{"looped":true}"#)).unwrap().looped,
            Some(true)
        );
        assert_eq!(
            parse(&body(r#"{"looped":false}"#)).unwrap().looped,
            Some(false)
        );
        assert_eq!(
            parse(&body(r#"{"loop_cd_omega":0.25}"#)).unwrap().cd_omega,
            Some(0.25)
        );
        assert_eq!(
            parse(&body(r#"{"loop_cd_omega":0}"#)).unwrap().cd_omega,
            Some(0.0)
        );
        for bad in [
            r#"{"loop_depth":0}"#,
            r#"{"loop_depth":-1}"#,
            r#"{"loop_depth":17}"#,
            r#"{"loop_depth":2.5}"#,
            r#"{"loop_depth":"2"}"#,
            r#"{"loop_depth":true}"#,
            r#"{"loop_depth":[2]}"#,
            r#"{"loop_depth":{}}"#,
            r#"{"looped":"true"}"#,
            r#"{"looped":1}"#,
            r#"{"looped":0}"#,
            r#"{"loop_cd_omega":0.26}"#,
            r#"{"loop_cd_omega":-0.01}"#,
            r#"{"loop_cd_omega":"0.1"}"#,
            r#"{"loop_cd_omega":true}"#,
        ] {
            assert_eq!(parse(&body(bad)), Err(Invalid), "{bad}");
        }
        for n in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
            let omega = JValue::obj([("loop_cd_omega", JValue::Num(n))]);
            let depth = JValue::obj([("loop_depth", JValue::Num(n))]);
            assert_eq!(parse(&omega), Err(Invalid), "{n}");
            assert_eq!(parse(&depth), Err(Invalid), "{n}");
        }
    }

    #[test]
    fn nothing_is_sent_unless_the_engine_has_it_and_the_depth_is_above_one() {
        let two = Ask {
            depth: Some(2),
            ..Ask::default()
        };
        // Passed through when the engine advertises it.
        assert_eq!(
            resolve(&two, true, adapter(3)),
            Some(Wire {
                depth: 2,
                cd_omega: None
            })
        );
        // An engine without the feature: nothing.
        assert_eq!(resolve(&two, true, None), None);
        // A cloud or provider model: nothing, even when a stale verdict says available.
        assert_eq!(resolve(&two, false, adapter(3)), None);
        // Depth 1 and no ask: nothing (the engine\u2019s default is off).
        let one = Ask {
            depth: Some(1),
            cd_omega: Some(0.1),
            ..Ask::default()
        };
        assert_eq!(resolve(&one, true, adapter(3)), None);
        assert_eq!(resolve(&Ask::default(), true, adapter(3)), None);
        // An explicit Off to an engine whose live default is already on says so; no ask still inherits.
        let live_on = Some(LoopAdapter {
            max_depth: 3,
            default_depth: 2,
        });
        assert_eq!(
            resolve(&one, true, live_on),
            Some(Wire {
                depth: 1,
                cd_omega: None
            })
        );
        let off = Ask {
            looped: Some(false),
            ..Ask::default()
        };
        assert_eq!(resolve(&off, true, live_on).map(|w| w.depth), Some(1));
        assert_eq!(resolve(&Ask::default(), true, live_on), None);
        assert_eq!(resolve(&one, false, live_on), None);
        assert_eq!(resolve(&one, true, None), None);
        // looped: true is the advertised maximum, false is 1.
        let yes = Ask {
            looped: Some(true),
            ..Ask::default()
        };
        assert_eq!(resolve(&yes, true, adapter(3)).map(|s| s.depth), Some(3));
        assert_eq!(resolve(&yes, true, adapter(2)).map(|s| s.depth), Some(2));
        let no = Ask {
            looped: Some(false),
            ..Ask::default()
        };
        assert_eq!(resolve(&no, true, adapter(3)), None);
        // loop_depth outranks looped; a depth above the maximum is clamped to it.
        let both = Ask {
            depth: Some(1),
            looped: Some(true),
            ..Ask::default()
        };
        assert_eq!(resolve(&both, true, adapter(3)), None);
        let deep = Ask {
            depth: Some(7),
            cd_omega: Some(0.0),
            ..Ask::default()
        };
        assert_eq!(
            resolve(&deep, true, adapter(3)),
            Some(Wire {
                depth: 3,
                cd_omega: Some(0.0)
            })
        );
    }

    /// A one-route engine: answers every GET with `status` and `reply`, counts the requests.
    async fn engine(
        status: u16,
        reply: &'static str,
    ) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = std::sync::Arc::new(AtomicUsize::new(0));
        let count = std::sync::Arc::clone(&seen);
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    return;
                };
                count.fetch_add(1, Ordering::SeqCst);
                let mut buf = vec![0u8; 4096];
                let _ = s.read(&mut buf).await;
                let out = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                    reply.len()
                );
                let _ = s.write_all(out.as_bytes()).await;
            }
        });
        (base, seen)
    }

    #[tokio::test]
    async fn a_probe_reads_available_absent_malformed_and_unreachable() {
        use std::sync::atomic::Ordering;
        let (base, seen) = engine(
            200,
            r#"{"loop_adapter":{"available":true,"max_depth":3,"default_depth":1,"default_cd_omega":0.0}}"#,
        )
        .await;
        let router = Router::new(&base, None).unwrap();
        let c = LoopCaps::new();
        assert_eq!(
            c.adapter(Some(&router), "looped-model", true).await,
            adapter(3)
        );
        // Cached: no second request.
        assert_eq!(
            c.adapter(Some(&router), "looped-model", true).await,
            adapter(3)
        );
        assert_eq!(seen.load(Ordering::SeqCst), 1);
        // An unloaded model is read from the cache only: a model never probed is not available.
        assert_eq!(c.adapter(Some(&router), "other", false).await, None);
        assert_eq!(seen.load(Ordering::SeqCst), 1);
        assert_eq!(
            c.hit(&LoopCaps::key(&router, "looped-model")),
            Some(adapter(3))
        );

        for (status, reply) in [
            (200, r#"{"chat_template":"x"}"#),
            (200, r#"{"loop_adapter":{"available":false,"max_depth":3}}"#),
            (
                200,
                r#"{"loop_adapter":{"available":true,"max_depth":"x"}}"#,
            ),
            (200, "not json"),
            (200, "[1]"),
            (404, r#"{"error":"no"}"#),
            (500, ""),
        ] {
            let (base, _) = engine(status, reply).await;
            let router = Router::new(&base, None).unwrap();
            let c = LoopCaps::new();
            assert_eq!(
                c.adapter(Some(&router), "m", true).await,
                None,
                "{status} {reply}"
            );
        }
        // Nothing listening, and no router at all.
        let dead = Router::new("http://127.0.0.1:9", None).unwrap();
        let c = LoopCaps::new();
        assert_eq!(c.adapter(Some(&dead), "m", true).await, None);
        assert_eq!(
            c.hit(&LoopCaps::key(&dead, "m")),
            Some(None),
            "an unreachable engine is held as absent for a short while"
        );
        assert_eq!(c.adapter(None, "m2", true).await, None);
    }

    #[tokio::test]
    async fn the_list_gains_the_key_only_where_the_engine_advertises_it() {
        let (base, seen) = engine(
            200,
            r#"{"loop_adapter":{"available":true,"max_depth":3,"default_depth":1}}"#,
        )
        .await;
        let router = Router::new(&base, None).unwrap();
        let mut rows = vec![
            body(r#"{"name":"qa-loop-loaded","loaded":true,"kind":"chat","chatCapable":true}"#),
            body(r#"{"name":"qa-loop-unloaded","loaded":false,"kind":"chat","chatCapable":true}"#),
            body(r#"{"loaded":true,"chatCapable":true}"#),
            body(
                r#"{"name":"qa-loop-embed","loaded":true,"kind":"embedding","chatCapable":false}"#,
            ),
        ];
        let before_unloaded = rows[1].clone();
        let before_nameless = rows[2].clone();
        let before_embed = rows[3].clone();
        annotate(Some(&router), &mut rows).await;
        assert_eq!(
            wtf16::stringify(rows[0].get("loopAdapter")).unwrap(),
            r#"{"available":true,"maxDepth":3,"defaultDepth":1}"#
        );
        assert_eq!(rows[1], before_unloaded, "an unloaded model is not probed");
        assert_eq!(rows[2], before_nameless);
        assert_eq!(rows[3], before_embed, "a sidecar is not probed");
        assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 1);
        // Without a router the list is exactly as it was.
        let mut plain = vec![body(
            r#"{"name":"qa-loop-plain","loaded":true,"chatCapable":true}"#,
        )];
        let kept = plain.clone();
        annotate(None, &mut plain).await;
        assert_eq!(plain, kept);
    }
}
