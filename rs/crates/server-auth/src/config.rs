//! The environment the Node gate reads, with core index.cjs's names and coercions.

/// Operator switch for the legacy `cowork_*` cookie names. `0`: never read or set, and cleared.
/// `1`: read and set beside the `__Host-` names. Unset: [`old_cookie_names_needed`] decides.
pub const OLD_COOKIE_NAMES_ENV: &str = "NOEVIA_OLD_COOKIE_NAMES";

/// What core index.cjs passes to createAuth/createRequestAuth, read the same way.
#[derive(Clone, PartialEq, Eq)]
pub struct AuthConfig {
    /// `PUBLIC_ORIGIN || ''`.
    pub public_origin: String,
    /// `ADDITIONAL_TRUSTED_ORIGINS` split on `,`, trimmed, empties dropped.
    pub additional_origins: Vec<String>,
    /// auth-tokens.cjs: `UI_AUTH_TOKEN` trimmed (JS `trim`).
    pub legacy_token: String,
    /// auth-tokens.cjs: `LEGACY_AUTH_COMPAT === 'true'`.
    pub legacy_compat: bool,
    /// `TRUST_PROXY === 'true'` (nativeClientAuth is unavailable without it).
    pub trust_proxy: bool,
    /// features.cjs parseEnv(NOEVIA_FEATURE_NATIVE_CLIENT_AUTH): `None` when unset or blank.
    pub native_client_auth_env: Option<bool>,
    /// Node re-reads the public address from settings on every use (core auth.cjs
    /// refreshOrigin), so the address is the restart rule's
    /// (`public_origin_admin || PUBLIC_ORIGIN || public_origin`), never ambiguous. Always true
    /// from [`AuthConfig::from_lookup`] (Rust owns sign-in permanently, sbstndalton/noevia#1071);
    /// `false` only replays the older Node for the recorded differential fixtures.
    pub origin_from_settings: bool,
    /// `NOEVIA_OLD_COOKIE_NAMES`: `1` is `true`, `0` is `false`; unset or empty, what
    /// [`old_cookie_names_needed`] says of the own addresses.
    pub old_cookie_names: bool,
}

impl std::fmt::Debug for AuthConfig {
    // Never prints the legacy token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthConfig")
            .field("public_origin", &self.public_origin)
            .field("additional_origins", &self.additional_origins)
            .field("legacy_token_set", &!self.legacy_token.is_empty())
            .field("legacy_compat", &self.legacy_compat)
            .field("trust_proxy", &self.trust_proxy)
            .field("native_client_auth_env", &self.native_client_auth_env)
            .field("origin_from_settings", &self.origin_from_settings)
            .field("old_cookie_names", &self.old_cookie_names)
            .finish()
    }
}

impl Drop for AuthConfig {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.legacy_token);
    }
}

/// features.cjs `parseEnv`: blank/unset is `None`; 1/true/on/yes and 0/false/off/no (trimmed, any
/// case); anything else is an error (Node refuses to start).
pub fn parse_feature_env(raw: Option<&str>) -> Result<Option<bool>, String> {
    server_features::parse_env(raw).map_err(str::to_owned)
}

/// `NOEVIA_OLD_COOKIE_NAMES`: unset or empty => `None`; `1` => `true`; `0` => `false`; anything
/// else fails.
pub fn parse_old_cookie_names(raw: Option<&str>) -> Result<Option<bool>, String> {
    match raw {
        None | Some("") => Ok(None),
        Some("1") => Ok(Some(true)),
        Some("0") => Ok(Some(false)),
        Some(_) => Err(format!("{OLD_COOKIE_NAMES_ENV} must be unset, 0 or 1")),
    }
}

/// Left unset, the old names are needed unless every own address known is `https://`: over plain
/// http a browser takes no `__Host-` cookie, so there the old names are the only ones. With no
/// address known yet (before first-run set-up) they stay.
pub fn old_cookie_names_needed<'a>(addresses: impl IntoIterator<Item = &'a str>) -> bool {
    let mut https = false;
    for address in addresses {
        let address = address.trim().to_ascii_lowercase();
        if address.starts_with("http://") {
            return true;
        }
        https |= address.starts_with("https://");
    }
    !https
}

impl AuthConfig {
    /// Settles an unset `NOEVIA_OLD_COOKIE_NAMES` with the addresses kept in the database (set-up,
    /// Settings, earlier ones), which the environment alone does not show. Called once at start.
    /// An explicit `0` or `1` stays, and so does the environment's answer when there is no
    /// readable database yet.
    pub fn settle_old_cookie_names(
        &mut self,
        get: impl Fn(&str) -> Option<String>,
        data_dir: &std::path::Path,
    ) {
        if get(OLD_COOKIE_NAMES_ENV).is_some_and(|v| !v.is_empty()) {
            return;
        }
        let Ok(store) = server_store::Store::open(data_dir) else {
            return;
        };
        let probe = crate::identity::Authenticator::new(self.clone());
        if let Ok(stored) = store.read(|r| probe.stored_own_addresses(r)) {
            self.old_cookie_names = old_cookie_names_needed(
                std::iter::once(&self.public_origin)
                    .chain(&self.additional_origins)
                    .chain(&stored)
                    .map(String::as_str),
            );
        }
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let units = |k: &str| {
            get(k)
                .unwrap_or_default()
                .encode_utf16()
                .collect::<Vec<u16>>()
        };
        let compat = get("LEGACY_AUTH_COMPAT").map(|v| v.encode_utf16().collect::<Vec<u16>>());
        // The diary token is not this crate's: an empty one is passed and its warning ignored.
        let tokens = policy_leaves::auth_tokens(&[], &units("UI_AUTH_TOKEN"), compat.as_deref());
        let public_origin = get("PUBLIC_ORIGIN").unwrap_or_default();
        let additional_origins: Vec<String> = get("ADDITIONAL_TRUSTED_ORIGINS")
            .unwrap_or_default()
            .split(',')
            .map(|s| {
                let u: Vec<u16> = s.encode_utf16().collect();
                String::from_utf16_lossy(policy_leaves::js_trim(&u))
            })
            .filter(|s| !s.is_empty())
            .collect();
        let explicit = parse_old_cookie_names(get(OLD_COOKIE_NAMES_ENV).as_deref())?;
        let old_cookie_names = explicit.unwrap_or_else(|| {
            old_cookie_names_needed(
                std::iter::once(&public_origin)
                    .chain(&additional_origins)
                    .map(String::as_str),
            )
        });
        if explicit == Some(false) {
            let is_http = |o: &str| o.trim().to_ascii_lowercase().starts_with("http://");
            if is_http(&public_origin) || additional_origins.iter().any(|o| is_http(o)) {
                return Err(format!(
                    "{OLD_COOKIE_NAMES_ENV}=0 requires https:// addresses only"
                ));
            }
        }
        Ok(AuthConfig {
            public_origin,
            additional_origins,
            legacy_token: String::from_utf16_lossy(&tokens.ui_auth_token),
            legacy_compat: tokens.legacy_compat,
            trust_proxy: get("TRUST_PROXY").as_deref() == Some("true"),
            native_client_auth_env: parse_feature_env(
                get("NOEVIA_FEATURE_NATIVE_CLIENT_AUTH").as_deref(),
            )?,
            // Rust owns first-run setup (permanent since sbstndalton/noevia#1071), so Node always
            // re-reads the address from settings.
            origin_from_settings: true,
            old_cookie_names,
        })
    }

    /// features.cjs `enabled('nativeClientAuth')`: unavailable without TRUST_PROXY; else the env
    /// value, else the stored admin choice (`settings['feature:nativeClientAuth']`, exactly
    /// `'true'`/`'false'`), else off.
    pub fn native_client_auth(&self, stored: Option<&str>) -> bool {
        server_features::evaluate(
            server_features::Feature::NativeClientAuth,
            self.native_client_auth_env,
            stored,
            self.trust_proxy,
        )
        .enabled
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn cfg(pairs: &[(&str, &str)]) -> Result<AuthConfig, String> {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        AuthConfig::from_lookup(|k| m.get(k).cloned())
    }

    #[test]
    fn reads_node_names() {
        let c = cfg(&[
            ("PUBLIC_ORIGIN", "https://a.test"),
            (
                "ADDITIONAL_TRUSTED_ORIGINS",
                " http://10.0.0.2:8021 ,, http://lan ",
            ),
            ("UI_AUTH_TOKEN", "\u{a0} tok \n"),
            ("LEGACY_AUTH_COMPAT", "true"),
            ("TRUST_PROXY", "true"),
        ])
        .unwrap();
        assert_eq!(
            c.additional_origins,
            vec!["http://10.0.0.2:8021", "http://lan"]
        );
        assert_eq!(c.legacy_token, "tok");
        assert!(c.legacy_compat && c.trust_proxy);
        assert!(!format!("{c:?}").contains("tok\""));
        let c = cfg(&[("LEGACY_AUTH_COMPAT", "TRUE"), ("TRUST_PROXY", "1")]).unwrap();
        assert!(!c.legacy_compat && !c.trust_proxy);
        assert!(cfg(&[("NOEVIA_FEATURE_NATIVE_CLIENT_AUTH", "maybe")]).is_err());
    }
}
