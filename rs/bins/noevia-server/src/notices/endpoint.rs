//! Phone push endpoint allowlist and public-address check.
//!
//! Security approved EXACTLY two hosts (Dec 25, 2026); nothing else may be saved or called:
//! - `web.push.apple.com` — Apple Web Push (Safari on macOS and Home Screen web apps on iOS 16.4+).
//!   Sources:
//!   - https://developer.apple.com/documentation/usernotifications/sending-web-push-notifications-in-web-apps-and-browsers
//!   - https://webkit.org/blog/13878/web-push-for-web-apps-on-ios-and-ipados/
//!
//!   NOTE for Security review: Apple/WebKit's "Meet Web Push" post also says servers that tightly
//!   manage endpoints should allow any subdomain of `push.apple.com` (`*.push.apple.com`). This list
//!   intentionally keeps `web.push.apple.com` alone until Security says otherwise.
//! - `fcm.googleapis.com` — Google Chrome / FCM Web Push. Never `*.googleapis.com`.
//!   Sources:
//!   - https://firebase.google.com/docs/cloud-messaging/firewalls
//!   - https://firebase.google.com/docs/cloud-messaging/send-message
//!
//! Mozilla (`updates.push.services.mozilla.com`) and Microsoft (`*.notify.windows.com`) are
//! deliberately absent until a device needs them; they are refused with `not_a_push_service`.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use url::{Host, Url};

/// Maximum accepted push endpoint URL length (bytes).
pub const MAX_ENDPOINT_BYTES: usize = 2048;

/// Deadline for resolving a push service hostname before refusing the save or send.
pub const LOOKUP_DEADLINE: Duration = Duration::from_secs(5);

/// Host allowlist rule. Single source of truth for which push service hostnames are accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostRule {
    Exact(&'static str),
    /// Matches one or more lowercase ASCII DNS labels directly before `suffix` (e.g.
    /// `.push.apple.com`), never the bare domain itself.
    #[allow(dead_code)]
    SubdomainOf(&'static str),
}

/// Fixed push host allowlist, in one place.
/// To widen Apple to `*.push.apple.com` if Security approves it, change the Apple entry below
/// to `HostRule::SubdomainOf(".push.apple.com")` and update the allowlist test.
pub const ALLOWED_HOST_RULES: &[HostRule] = &[
    HostRule::Exact("web.push.apple.com"),
    HostRule::Exact("fcm.googleapis.com"),
];

/// Policy controlling which push endpoint URLs are allowed and how they resolve.
///
/// Production always uses [`Policy::standard`]. Tests inject a loopback policy without adding any
/// environment variable or runtime escape hatch.
#[derive(Clone)]
pub struct Policy {
    allow_loopback_http: bool,
    resolver: Option<Arc<dyn reqwest::dns::Resolve>>,
}

impl std::fmt::Debug for Policy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("notices::endpoint::Policy")
            .field("allow_loopback_http", &self.allow_loopback_http)
            .field("custom_resolver", &self.resolver.is_some())
            .finish()
    }
}

impl Default for Policy {
    fn default() -> Self {
        Self::standard()
    }
}

impl Policy {
    /// Production policy: HTTPS port 443, exact host in [`ALLOWED_HOST_RULES`], public DNS only.
    pub fn standard() -> Self {
        Policy {
            allow_loopback_http: false,
            resolver: None,
        }
    }

    #[cfg(test)]
    pub fn for_test_loopback() -> Self {
        Policy {
            allow_loopback_http: true,
            resolver: None,
        }
    }

    #[cfg(test)]
    pub fn with_resolver(resolver: Arc<dyn reqwest::dns::Resolve>) -> Self {
        Policy {
            allow_loopback_http: false,
            resolver: Some(resolver),
        }
    }

    /// Parse and validate an endpoint URL without performing DNS or network I/O.
    pub fn parse(&self, raw: &str) -> Result<Url, Refused> {
        if raw.is_empty() || raw.len() > MAX_ENDPOINT_BYTES {
            return Err(Refused);
        }
        let url = Url::parse(raw).map_err(|_| Refused)?;
        if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
            return Err(Refused);
        }
        let host = match url.host() {
            Some(Host::Domain(d)) => d,
            Some(Host::Ipv4(ip)) if self.allow_loopback_http && ip.is_loopback() => {
                if url.scheme() != "http" && url.scheme() != "https" {
                    return Err(Refused);
                }
                return Ok(url);
            }
            _ => return Err(Refused),
        };
        if url.scheme() != "https" {
            return Err(Refused);
        }
        if url.port_or_known_default() != Some(443) {
            return Err(Refused);
        }
        if !is_allowed_host(host) {
            return Err(Refused);
        }
        Ok(url)
    }

    /// Resolve `url`'s host ONCE and check that every resolved address is public (using the
    /// workspace's existing `ssrf_policy::addresses_public` and `egress::lookup_host`).
    ///
    /// Returns the exact checked `SocketAddr`s (with port 443, or the test loopback port).
    /// Distinguishes [`ResolveErr::Tainted`] (our own Diary taint refusal) from
    /// [`ResolveErr::Refused`] (bad host / private IP / DNS failure).
    pub async fn resolve_checked(&self, url: &Url) -> Result<Vec<SocketAddr>, ResolveErr> {
        let port = url.port_or_known_default().ok_or(ResolveErr::Refused)?;
        match url.host() {
            Some(Host::Ipv4(ip)) if self.allow_loopback_http && ip.is_loopback() => {
                Ok(vec![SocketAddr::new(IpAddr::V4(ip), port)])
            }
            Some(Host::Domain(host)) => {
                if !is_allowed_host(host) {
                    return Err(ResolveErr::Refused);
                }
                let raw_addrs: Vec<SocketAddr> = match &self.resolver {
                    Some(resolver) => {
                        let name: reqwest::dns::Name =
                            host.parse().map_err(|_| ResolveErr::Refused)?;
                        tokio::time::timeout(LOOKUP_DEADLINE, resolver.resolve(name))
                            .await
                            .map_err(|_| ResolveErr::Refused)?
                            .map_err(|_| ResolveErr::Refused)?
                            .collect()
                    }
                    None => tokio::time::timeout(
                        LOOKUP_DEADLINE,
                        crate::egress::lookup_host(host, port),
                    )
                    .await
                    .map_err(|_| ResolveErr::Refused)?
                    .map_err(|e| {
                        if crate::egress::is_diary_tainted_error(&e) {
                            ResolveErr::Tainted
                        } else {
                            ResolveErr::Refused
                        }
                    })?,
                };
                if raw_addrs.is_empty() {
                    return Err(ResolveErr::Refused);
                }
                let ips: Vec<String> = raw_addrs.iter().map(|a| a.ip().to_string()).collect();
                if !ssrf_policy::addresses_public(&ips) {
                    return Err(ResolveErr::Refused);
                }
                Ok(raw_addrs
                    .into_iter()
                    .map(|a| SocketAddr::new(a.ip(), port))
                    .collect())
            }
            _ => Err(ResolveErr::Refused),
        }
    }

    /// Build a one-shot HTTP client pinned to the ALREADY-CHECKED addresses from
    /// [`Self::resolve_checked`].
    ///
    /// No second DNS lookup happens when connecting (preventing DNS rebinding), proxy settings
    /// are ignored, and redirects are disabled.
    pub fn client_pinned(
        &self,
        host: &str,
        checked_addrs: &[SocketAddr],
    ) -> Result<crate::egress::Client, Refused> {
        let addrs: Vec<SocketAddr> = checked_addrs.to_vec();
        let host_owned = host.to_ascii_lowercase();
        let mut builder = crate::egress::Client::builder()
            .no_proxy()
            .no_redirects()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .user_agent("noevia-notices/1");
        if self.allow_loopback_http {
            // Test-only loopback path: still pinned to checked_addrs, still zero redirects.
            builder = builder.resolve_to_addrs(&host_owned, &addrs);
        } else {
            // Pin strictly via a resolver that yields ONLY the already-checked addresses and
            // refuses any other hostname — zero possibility of a second lookup or rebinding.
            builder = builder.dns_resolver(Arc::new(PinnedResolver {
                host: host_owned,
                addrs,
            }));
        }
        builder.build().map_err(|_| Refused)
    }

    /// Validate `raw` and verify that it resolves only to public addresses (used at save time).
    pub async fn check_for_save(&self, raw: &str) -> Result<Url, ResolveErr> {
        let url = self.parse(raw).map_err(|_| ResolveErr::Refused)?;
        let _addrs = self.resolve_checked(&url).await?;
        Ok(url)
    }
}

/// Returns true only when `host` is a strict ASCII lowercase DNS hostname matching one entry in
/// [`ALLOWED_HOST_RULES`] (no trailing dot, no IDN/punycode, no underscores).
pub fn is_allowed_host(host: &str) -> bool {
    is_allowed_host_by(ALLOWED_HOST_RULES, host)
}

/// Match `host` against an explicit slice of [`HostRule`] entries.
pub fn is_allowed_host_by(rules: &[HostRule], host: &str) -> bool {
    if host.is_empty() || !host.is_ascii() || host.ends_with('.') {
        return false;
    }
    if host.split('.').any(|label| {
        label
            .get(..4)
            .is_some_and(|p| p.eq_ignore_ascii_case("xn--"))
    }) {
        return false;
    }
    rules.iter().any(|rule| matches_rule(*rule, host))
}

fn valid_dns_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 63
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn matches_rule(rule: HostRule, host: &str) -> bool {
    match rule {
        HostRule::Exact(allowed) => allowed == host,
        HostRule::SubdomainOf(suffix) => host
            .strip_suffix(suffix)
            .is_some_and(|prefix| !prefix.is_empty() && prefix.split('.').all(valid_dns_label)),
    }
}

/// The VAPID JWT `aud` claim (RFC 8292 Section 2): scheme and authority without default port.
pub fn audience_of(url: &Url) -> String {
    let scheme = url.scheme();
    let host = url.host_str().unwrap_or_default();
    match (scheme, url.port()) {
        ("https", None | Some(443)) | ("http", None | Some(80)) => format!("{scheme}://{host}"),
        (_, Some(port)) => format!("{scheme}://{host}:{port}"),
        (_, None) => format!("{scheme}://{host}"),
    }
}

/// Error returned when a push endpoint is refused. Carries no input bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refused;

/// Error returned when resolving a push endpoint fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolveErr {
    /// Host invalid, non-public address, or DNS lookup failed.
    Refused,
    /// Blocked by our own Diary egress taint gate (not a fault of the device or push service).
    Tainted,
}

/// A resolver bound to ONE host and its already-verified public addresses. Any lookup for a
/// different host fails closed; the bound host returns the exact checked addresses without
/// touching OS DNS a second time.
struct PinnedResolver {
    host: String,
    addrs: Vec<SocketAddr>,
}

impl reqwest::dns::Resolve for PinnedResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let ok = name.as_str().eq_ignore_ascii_case(&self.host);
        let addrs = self.addrs.clone();
        Box::pin(async move {
            if !ok || addrs.is_empty() {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "refused: unpinned push host",
                ))
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            let iter: reqwest::dns::Addrs = Box::new(addrs.into_iter());
            Ok(iter)
        })
    }
}
