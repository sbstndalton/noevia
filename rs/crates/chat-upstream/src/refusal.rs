//! The provider checks of `rust-chat-native.cjs` `refusal()` (`provider`, then `provider-key`),
//! and what a front that runs this crate's call path may lift.
//!
//! Lifting is all or nothing for a row: `provider-key` (a turn that sends a key) goes only together
//! with `provider` (a non-default or external row), never alone. Only a plain provider row is
//! lifted ([`plain_provider_row`]); Inference machines, external rows (their tool rules are core's),
//! the sign-in provider, route targets and the default row's key stay refused: they have their own
//! transports ([`crate::target::Fetch`]) and their own checks (machine readiness, the broker, the
//! cloud grant, provider-egress).
//!
//! One route target is lifted on its own, by [`ROUTED_LOCAL_CAP`]: a routing-modes turn the router
//! kept local (chat.cjs `routeTarget.route === 'local'`, no cloud row). Its provider is the default
//! row, so after the hand-off nothing in chat.cjs reads the route again (the cloud hold, the title
//! rule and the off-box checks all ask for a cloud route); its `routing` meta line is core's, written
//! before the cut.
//!
//! #844 PR-B: [`EGRESS_CAP`] lifts an external row and a cloud route's row, and only together with [`CAP`]
//! ([`egress_row`]): the front then runs chat.cjs's egress gate and cloud hold itself (chat-turn `egress`). Never
//! an Inference machine, never the sign-in row (`chatgpt`), never a route target that is not a cloud route with a
//! row. Without both tokens a cloud route stays refused whatever the caps say.

/// The caps token a front sends when it runs this call path (noevia-server chat_provider.rs, only
/// with `NOEVIA_RUST_CHAT_PROVIDERS=1`; core lifts [`plain_provider_row`] for it).
pub const CAP: &str = "providers";

/// The caps token a front sends when it runs a turn routed local (core rust-chat-native.cjs
/// `ROUTED_LOCAL_CAP`, behind the front's `NOEVIA_RUST_CHAT_ROUTED_LOCAL`; off by default).
pub const ROUTED_LOCAL_CAP: &str = "routed-local";

/// The caps token a front sends when it runs an external row's and a cloud route's turns with the egress gate
/// (#844 PR-B, behind the front's `NOEVIA_RUST_CHAT_EGRESS`; off by default). Lifts only with [`CAP`].
pub const EGRESS_CAP: &str = "egress-gate-v1";

/// The facts `refusal()` reads for these two checks (`preparedTurn`'s `t`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    /// `t.providerId` (absent: `None`; Node's `!==` then compares with the default id's text).
    pub provider_id: Option<String>,
    pub default_provider_id: Option<String>,
    /// Truthiness of `t.machine`, `t.external`, `t.chatgpt`, `t.routeTarget`, `t.authorized`.
    pub machine: bool,
    pub external: bool,
    pub sign_in: bool,
    pub route_target: bool,
    pub authorized: bool,
    /// `t.routeLocal === true`: the route target is a local route with no cloud row (chat.cjs
    /// `routeTarget.route === 'local' && !routeTarget.row`); false on a turn with no route target.
    pub route_local: bool,
    /// The route target is a cloud route with its row (chat.cjs `routeTarget.route === 'cloud' &&
    /// routeTarget.row`); false on a turn with no route target.
    pub route_cloud: bool,
}

/// Node's answer for these two checks, in its order.
pub fn node_reason(f: &Facts) -> Option<&'static str> {
    if f.provider_id != f.default_provider_id
        || f.machine
        || f.external
        || f.sign_in
        || f.route_target
    {
        return Some("provider");
    }
    if f.authorized {
        return Some("provider-key");
    }
    None
}

/// The reason for a front that sends [`CAP`], as core's `refusal()` answers it with that front's
/// lift (noevia-core `rust-chat-native.cjs` `plainProviderRow`; noevia#2761, noevia#2996):
/// - a plain provider row (non-default, no machine, not external, not the sign-in row, no route
///   target) runs natively, its key included;
/// - every other row answers as [`node_reason`]: `provider` for a non-default, machine, external,
///   sign-in or route-target row, else `provider-key` for a turn that sends a key (the default
///   row's key stays core's).
///
/// Core's sign-in row lift (`signinRow`) is held by core itself (`SIGNIN_EGRESS_AT_BRIDGE`) and no
/// front names its token, so it is not mirrored here. Without [`CAP`], exactly [`node_reason`].
/// With [`ROUTED_LOCAL_CAP`] a local route target is no route target for these checks (core's
/// `routedLocal(t)`); everything else about the row is checked as before, so a routed-local turn
/// on a machine or a keyed row stays refused.
pub fn with_caps(f: &Facts, caps: &[&str]) -> Option<&'static str> {
    let lifted;
    let f = if f.route_target && routed_local(f, caps) {
        lifted = Facts {
            route_target: false,
            ..f.clone()
        };
        &lifted
    } else {
        f
    };
    if !caps.contains(&CAP) {
        return node_reason(f);
    }
    if plain_provider_row(f) || egress_row(f, caps) {
        return None;
    }
    node_reason(f)
}

/// #844 PR-B core `egressRow` for a front naming [`CAP`] and [`EGRESS_CAP`]: a row other than the default one,
/// not a machine and not the sign-in row, that is external with no route target, or a cloud route's row. Its key
/// goes with it (read at the front only through `chat_row_key`).
pub fn egress_row(f: &Facts, caps: &[&str]) -> bool {
    caps.contains(&CAP)
        && caps.contains(&EGRESS_CAP)
        && f.provider_id != f.default_provider_id
        && !f.machine
        && !f.sign_in
        && if f.route_target {
            f.route_cloud && !f.route_local
        } else {
            f.external
        }
}

/// core `plainProviderRow` for a front naming [`CAP`]: a row other than the default one that is
/// not a machine, not external, not the sign-in row and not a route target.
pub fn plain_provider_row(f: &Facts) -> bool {
    f.provider_id != f.default_provider_id
        && !f.machine
        && !f.external
        && !f.sign_in
        && !f.route_target
}

/// Core's `routedLocal(t)`: the front named [`ROUTED_LOCAL_CAP`] and the route is local.
pub fn routed_local(f: &Facts, caps: &[&str]) -> bool {
    f.route_local && caps.contains(&ROUTED_LOCAL_CAP)
}

/// The caps header's tokens as core reads them (`a,b,c`, trimmed by JavaScript's `trim`, empty ones
/// dropped); a header over 1000 UTF-16 units names no caps at all.
pub fn caps(header: &str) -> Vec<&str> {
    if js_json::js_len(header) > 1000 {
        return Vec::new();
    }
    header
        .split(',')
        .map(js_trim)
        .filter(|s| !s.is_empty())
        .collect()
}

/// `String.prototype.trim`: WhiteSpace and LineTerminator. Not Rust's `str::trim`, which also trims
/// U+0085 (NEL, not JavaScript white space) and keeps U+FEFF (which JavaScript trims).
fn js_trim(s: &str) -> &str {
    s.trim_matches(|c| {
        matches!(c,
            '\u{9}'..='\u{d}'
            | '\u{20}'
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}')
    })
}

/// [`Facts::route_target`] and [`Facts::route_local`] of chat.cjs's `routeTarget` (a JSON value; `undefined`
/// when the turn has none): `!!routeTarget`, and `routeTarget.route === 'local' && !routeTarget.row`.
pub fn route_facts(route_target: &js_json::JValue) -> (bool, bool) {
    if !route_target.truthy() {
        return (false, false);
    }
    let local =
        route_target.get("route").as_str() == Some("local") && !route_target.get("row").truthy();
    (true, local)
}

/// [`Facts::route_cloud`] of chat.cjs's `routeTarget`: `routeTarget.route === 'cloud' && !!routeTarget.row`.
pub fn route_cloud(route_target: &js_json::JValue) -> bool {
    route_target.truthy()
        && route_target.get("route").as_str() == Some("cloud")
        && route_target.get("row").truthy()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str) -> Facts {
        Facts {
            provider_id: Some(id.to_string()),
            default_provider_id: Some("default".to_string()),
            ..Facts::default()
        }
    }

    /// noevia#2996 stage A2: with `providers` only a plain provider row is lifted, its key included;
    /// an external row, a route target, a machine, the sign-in row and the default row's key keep
    /// Node's answer (core `plainProviderRow`).
    #[test]
    fn only_a_plain_provider_row_is_lifted() {
        let named = caps("skills,providers");
        let keyed = |mut f: Facts| {
            f.authorized = true;
            f
        };
        assert_eq!(with_caps(&keyed(row("qa-provider")), &named), None);
        assert_eq!(with_caps(&row("qa-provider"), &named), None);
        assert_eq!(
            with_caps(&keyed(row("qa-provider")), &caps("skills")),
            Some("provider")
        );
        for (name, f) in [
            (
                "external",
                Facts {
                    external: true,
                    ..keyed(row("qa-provider"))
                },
            ),
            (
                "route target",
                Facts {
                    route_target: true,
                    ..keyed(row("qa-provider"))
                },
            ),
            (
                "machine",
                Facts {
                    machine: true,
                    ..row("qa-provider")
                },
            ),
            (
                "sign-in",
                Facts {
                    sign_in: true,
                    ..row("qa-provider")
                },
            ),
        ] {
            assert_eq!(with_caps(&f, &named), Some("provider"), "{name}");
        }
        // The default row's deployment key stays core's.
        assert_eq!(
            with_caps(&keyed(row("default")), &named),
            Some("provider-key")
        );
        assert_eq!(with_caps(&row("default"), &named), None);
    }

    /// #844 PR-B: `egress-gate-v1` lifts an external row and a cloud route's row, key included, only together with
    /// `providers`; never a machine, the sign-in row, a local route or a route with no cloud row.
    #[test]
    #[allow(clippy::unwrap_used)]
    fn the_egress_cap_lifts_external_and_cloud_rows_only_with_providers() {
        let both = caps("skills,providers,egress-gate-v1");
        let keyed = |mut f: Facts| {
            f.authorized = true;
            f
        };
        let external = Facts {
            external: true,
            ..keyed(row("qa-external"))
        };
        let cloud = Facts {
            external: true,
            route_target: true,
            route_cloud: true,
            ..keyed(row("qa-cloud"))
        };
        assert_eq!(with_caps(&external, &both), None);
        assert_eq!(with_caps(&cloud, &both), None);
        for alone in [
            caps("skills,egress-gate-v1"),
            caps("skills,providers"),
            caps("skills"),
        ] {
            assert_eq!(with_caps(&external, &alone), Some("provider"), "{alone:?}");
            assert_eq!(with_caps(&cloud, &alone), Some("provider"), "{alone:?}");
        }
        for (name, f) in [
            (
                "machine",
                Facts {
                    machine: true,
                    ..external.clone()
                },
            ),
            (
                "sign-in",
                Facts {
                    sign_in: true,
                    ..external.clone()
                },
            ),
            (
                "cloud machine",
                Facts {
                    machine: true,
                    ..cloud.clone()
                },
            ),
            (
                "cloud sign-in",
                Facts {
                    sign_in: true,
                    ..cloud.clone()
                },
            ),
            (
                "route without a cloud row",
                Facts {
                    route_cloud: false,
                    ..cloud.clone()
                },
            ),
            (
                "local route",
                Facts {
                    route_cloud: false,
                    route_local: true,
                    ..cloud.clone()
                },
            ),
            (
                "default row",
                Facts {
                    external: true,
                    ..keyed(row("default"))
                },
            ),
        ] {
            assert!(with_caps(&f, &both).is_some(), "{name}");
        }
        assert!(!egress_row(&external, &caps("egress-gate-v1")));
        assert!(route_cloud(
            &js_json::parse(r#"{"route":"cloud","row":{"id":"qa-cloud"}}"#).unwrap()
        ));
        assert!(!route_cloud(
            &js_json::parse(r#"{"route":"cloud"}"#).unwrap()
        ));
        assert!(!route_cloud(
            &js_json::parse(r#"{"route":"local"}"#).unwrap()
        ));
    }
}
