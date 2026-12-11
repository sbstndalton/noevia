//! The decision for one request: switch → route → authentication → headers → body → ownership →
//! provisioning → rewrite.
//!
//! [`Gateway::prepare`] turns one inbound request plus the identity the Noevia auth gate already
//! established into the exact request to send to that account's Hermes instance, or a [`Refusal`].
//! It opens no socket; [`crate::serve`] does the I/O.

use crate::approvals::Answer;
use crate::body::{self, BodyRefusal};
use crate::config::GatewayConfig;
use crate::egress::{self, WebChoice};
use crate::headers::{self, HeaderRefusal};
use crate::identity::{
    derive_scope, derive_session_key, derive_upstream_key, AccountId, AuthVia, AuthenticatedUser,
    Channel, ScopeSecret, UserScope,
};
use crate::ledger::{Kind, OwnershipCheck};
use crate::routes::{self, Denied, Route};
use std::fmt;
use std::net::SocketAddrV4;
use zeroize::Zeroizing;

/// Why the gateway answered itself instead of forwarding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The switch is off: 404, indistinguishable from no route.
    Disabled,
    /// No authenticated Noevia user: 401.
    Unauthenticated,
    /// Not allowlisted, malformed, or another account's session, run or response: 404 (never 403,
    /// so ids do not leak whether they exist).
    NotFound,
    /// A header rule refused the request: 400.
    BadHeader(HeaderRefusal),
    /// A body rule refused the request: 400, or 413 when too large.
    BadBody(BodyRefusal),
    /// The account has no instance in the operator's table: 403.
    NotProvisioned,
    /// The ownership ledger could not answer: 503.
    Unavailable,
}

impl Refusal {
    pub fn status(&self) -> u16 {
        match self {
            Refusal::Disabled | Refusal::NotFound => 404,
            Refusal::Unauthenticated => 401,
            Refusal::BadBody(BodyRefusal::TooLarge) => 413,
            Refusal::BadHeader(_) | Refusal::BadBody(_) => 400,
            Refusal::NotProvisioned => 403,
            Refusal::Unavailable => 503,
        }
    }
}

/// One inbound request, as the front parsed it.
#[derive(Clone, Copy)]
pub struct InboundRequest<'a> {
    pub method: &'a str,
    /// Path without the mount prefix and without the query string.
    pub path: &'a str,
    /// Raw query string without `?`.
    pub query: Option<&'a str>,
    pub headers: &'a [(String, String)],
    pub body: &'a [u8],
}

/// What the account is allowed beyond authentication (from Noevia settings).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountPolicy {
    /// Admin cap on web access for this account.
    pub web_cap: WebChoice,
    /// Web default for turns that send no `X-Noevia-Web` on this channel.
    pub channel_web_default: WebChoice,
}

impl Default for AccountPolicy {
    fn default() -> AccountPolicy {
        AccountPolicy {
            web_cap: WebChoice::Allowed,
            channel_web_default: WebChoice::Blocked,
        }
    }
}

/// The exact request to send to one account's Hermes instance.
pub struct UpstreamRequest {
    pub route: Route,
    /// From the operator's table, by the account's derived profile.
    pub target: SocketAddrV4,
    pub method: &'static str,
    /// `/p/<profile>` + the canonical Hermes path.
    pub path: String,
    pub query: Option<String>,
    pub headers: Vec<(&'static str, Zeroizing<String>)>,
    /// The checked, re-serialised body.
    pub body: Option<Vec<u8>>,
    /// On the approval route: the answer, still to be claimed in the ledger before it is sent.
    pub approval: Option<Answer>,
    pub scope: UserScope,
    /// The turn's web decision, recorded for the policy plugin when [`Route::starts_turn`].
    pub web: WebChoice,
}

impl fmt::Debug for UpstreamRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.headers.iter().map(|(n, _)| *n).collect();
        f.debug_struct("UpstreamRequest")
            .field("method", &self.method)
            .field("target", &self.target)
            .field("path", &self.path)
            .field("query", &self.query)
            .field("header_names", &names)
            .field("body_bytes", &self.body.as_ref().map(Vec::len))
            .field("profile", &self.scope.profile)
            .field("web", &self.web)
            .finish()
    }
}

/// The outcome of [`Gateway::prepare`].
#[derive(Debug)]
#[allow(clippy::large_enum_variant)] // one short-lived value per request
pub enum Prepared {
    /// Answer locally (health): no upstream call.
    Local(Route),
    Forward(UpstreamRequest),
}

pub struct Gateway {
    config: GatewayConfig,
    scope_secret: ScopeSecret,
    upstream_secret: ScopeSecret,
}

impl fmt::Debug for Gateway {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Gateway")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl Gateway {
    pub fn new(
        config: GatewayConfig,
        scope_secret: ScopeSecret,
        upstream_secret: ScopeSecret,
    ) -> Gateway {
        Gateway {
            config,
            scope_secret,
            upstream_secret,
        }
    }

    pub fn scope_for(&self, account: &AccountId) -> UserScope {
        derive_scope(&self.scope_secret, account)
    }

    /// Decides one request. `user` is what the Noevia auth gate established (`None` when it found
    /// no valid credential); nothing in `req` can change it.
    pub fn prepare(
        &self,
        req: InboundRequest<'_>,
        user: Option<&AuthenticatedUser>,
        policy: AccountPolicy,
        owned: &dyn OwnershipCheck,
    ) -> Result<Prepared, Refusal> {
        if !self.config.switch.is_on() {
            return Err(Refusal::Disabled);
        }
        let route =
            routes::classify(req.method, req.path).map_err(|_: Denied| Refusal::NotFound)?;
        if route.is_local() {
            return Ok(Prepared::Local(route));
        }
        let user = user.ok_or(Refusal::Unauthenticated)?;
        let mut sanitized = headers::sanitize(req.headers).map_err(Refusal::BadHeader)?;
        let checked = body::check(&route, &user.via, req.body).map_err(Refusal::BadBody)?;
        let scope = derive_scope(&self.scope_secret, &user.account);

        // Ownership: every id in the path, the continuation header and the body must belong to this
        // account's profile.
        let mut named: Vec<(Kind, &str)> = checked
            .refs
            .iter()
            .map(|(kind, id)| (*kind, id.as_str()))
            .collect();
        match &route {
            Route::Session { id, .. } => named.push((Kind::Session, id)),
            Route::Run { id, .. } => named.push((Kind::Run, id)),
            Route::GetResponse { id } | Route::DeleteResponse { id } => {
                named.push((Kind::Response, id));
            }
            _ => {}
        }
        if let Some(sid) = sanitized.session_id.as_deref() {
            named.push((Kind::Session, sid));
        }
        for (kind, id) in named {
            if !owned
                .owns(&scope.profile, kind, id)
                .map_err(|_| Refusal::Unavailable)?
            {
                return Err(Refusal::NotFound);
            }
        }
        let target = self
            .config
            .upstreams
            .target(scope.profile.as_str())
            .ok_or(Refusal::NotProvisioned)?;

        let web = if route.starts_turn() {
            egress::effective(policy.web_cap, sanitized.web, policy.channel_web_default)
        } else {
            WebChoice::Blocked
        };
        let session_key = derive_session_key(
            &self.scope_secret,
            &user.account,
            &Channel::for_via(&user.via),
        );
        let upstream_key = derive_upstream_key(&self.upstream_secret, &user.account);
        // The body is re-serialised, so its type is ours to state.
        sanitized.forwarded.retain(|(n, _)| *n != "content-type");
        if checked.bytes.is_some() {
            sanitized
                .forwarded
                .push(("content-type", "application/json".to_string()));
        }
        let headers = headers::inject(&sanitized, &upstream_key, &session_key);
        let query = route.filter_query(req.query);
        Ok(Prepared::Forward(UpstreamRequest {
            path: format!("/p/{}{}", scope.profile.as_str(), route.path()),
            method: route.method().as_str(),
            route,
            target,
            query,
            headers,
            body: checked.bytes,
            approval: checked.approval,
            scope,
            web,
        }))
    }
}

/// Whether this identity may manage app keys (issuance, rotation, revocation): a signed-in
/// browser session only, never an app key or a device token.
pub fn may_manage_app_keys(user: &AuthenticatedUser) -> bool {
    matches!(user.via, AuthVia::BrowserSession)
}
