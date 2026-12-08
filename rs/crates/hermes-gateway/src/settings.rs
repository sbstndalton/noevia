//! The environment, read once at start. Anything missing or unexpected stops the process; errors
//! name the variable or the file, never a value from a secret.
//!
//! | Variable | When | Meaning |
//! |---|---|---|
//! | `NOEVIA_HERMES_BIND` | always | `ipv4:port` to listen on: loopback or private, never `0.0.0.0` |
//! | `NOEVIA_HERMES_GATEWAY` | | exactly `1` turns the gateway on; otherwise every request is 404 and nothing else is read |
//! | `UI_DATA_DIR` | on | Noevia's data directory (`cowork.db`, read-only) |
//! | `PUBLIC_ORIGIN` | on | the web origin browser writes must come from |
//! | `NOEVIA_HERMES_SCOPE_SECRET_FILE` | on | root secret for profile names and session keys |
//! | `NOEVIA_HERMES_UPSTREAM_SECRET_FILE` | on | root secret for the per-account bearer keys |
//! | `NOEVIA_HERMES_UPSTREAMS_FILE` | on | `upstreams.tsv` from `provision.sh` |
//! | `NOEVIA_HERMES_UPSTREAM_ADDRS` | on | the only addresses that file may point at |
//! | `NOEVIA_HERMES_STATE_DIR` | on | where `ownership.db` lives |
//! | `NOEVIA_HERMES_UPSTREAM_SOURCE` | optional | local address to dial from, so a missing link cannot fall back to another route |
//! | `NOEVIA_HERMES_PAUSE_FILE` | optional | while it exists every request is 503 |
//!
//! `TRUST_PROXY`, `ADDITIONAL_TRUSTED_ORIGINS` and `NOEVIA_FEATURE_NATIVE_CLIENT_AUTH` mean what
//! they mean to the web server.

use crate::config::{GatewayConfig, Switch, SWITCH_ENV};
use crate::gateway::Gateway;
use crate::identity::{derive_upstream_key, AccountId};
use crate::ledger::Ledger;
use crate::login::Login;
use crate::secrets::{read_secret, read_trusted_file, TRUSTED_FORBIDDEN_MODE};
use crate::upstreams::{local_only, parse_allowed, Upstreams, MAX_TABLE_BYTES};
use server_auth::AuthConfig;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::{Path, PathBuf};

/// Everything a running (switched on) gateway holds.
pub struct Live {
    pub gateway: Gateway,
    pub login: Login,
    pub ledger: Ledger,
    pub instances: usize,
    pub upstream_source: Option<Ipv4Addr>,
    pub pause_file: Option<PathBuf>,
}

pub struct Settings {
    pub bind: SocketAddrV4,
    /// `None` when the switch is off.
    pub live: Option<Live>,
}

impl Settings {
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Settings, String> {
        let required = |name: &str| {
            get(name)
                .filter(|v| !v.is_empty())
                .ok_or_else(|| format!("{name} is required"))
        };
        let bind: SocketAddrV4 = required("NOEVIA_HERMES_BIND")?
            .parse()
            .map_err(|_| "NOEVIA_HERMES_BIND must be ipv4:port".to_string())?;
        if !local_only(*bind.ip()) {
            return Err("NOEVIA_HERMES_BIND must be a loopback or private address".into());
        }
        if !Switch::from_env_value(get(SWITCH_ENV).as_deref()).is_on() {
            return Ok(Settings { bind, live: None });
        }

        required("PUBLIC_ORIGIN")?;
        let auth = AuthConfig::from_lookup(&get).map_err(|e| format!("sign-in settings: {e}"))?;
        let login = Login::new(auth, PathBuf::from(required("UI_DATA_DIR")?));

        let secret = |name: &str| read_secret(Path::new(&required(name)?));
        let scope_secret = secret("NOEVIA_HERMES_SCOPE_SECRET_FILE")?;
        let upstream_secret = secret("NOEVIA_HERMES_UPSTREAM_SECRET_FILE")?;
        let probe = AccountId::new("secret-probe").map_err(|_| "internal".to_string())?;
        if derive_upstream_key(&scope_secret, &probe)
            == derive_upstream_key(&upstream_secret, &probe)
        {
            return Err("the scope and upstream secrets must differ".into());
        }

        let allowed = parse_allowed(&required("NOEVIA_HERMES_UPSTREAM_ADDRS")?).map_err(|_| {
            "NOEVIA_HERMES_UPSTREAM_ADDRS must list loopback or private IPv4 addresses".to_string()
        })?;
        let table_path = required("NOEVIA_HERMES_UPSTREAMS_FILE")?;
        let table = read_trusted_file(
            Path::new(&table_path),
            TRUSTED_FORBIDDEN_MODE,
            MAX_TABLE_BYTES,
        )?;
        let table = std::str::from_utf8(&table).map_err(|_| format!("{table_path}: not text"))?;
        let upstreams = Upstreams::parse(table, &allowed)
            .map_err(|e| format!("{table_path}: refused ({e:?})"))?;
        if upstreams.target_addresses().any(|t| t == bind) {
            return Err("an upstream target is the gateway's own listener".into());
        }

        let upstream_source = match get("NOEVIA_HERMES_UPSTREAM_SOURCE").filter(|v| !v.is_empty()) {
            None => None,
            Some(v) => Some(
                v.parse::<Ipv4Addr>()
                    .ok()
                    .filter(|ip| local_only(*ip))
                    .ok_or("NOEVIA_HERMES_UPSTREAM_SOURCE must be a local IPv4 address")?,
            ),
        };
        let ledger = Ledger::open(Path::new(&required("NOEVIA_HERMES_STATE_DIR")?))
            .map_err(|e| format!("ownership ledger: {}", e.0))?;
        let instances = upstreams.len();
        Ok(Settings {
            bind,
            live: Some(Live {
                gateway: Gateway::new(
                    GatewayConfig {
                        switch: Switch::On,
                        upstreams,
                    },
                    scope_secret,
                    upstream_secret,
                ),
                login,
                ledger,
                instances,
                upstream_source,
                pause_file: get("NOEVIA_HERMES_PAUSE_FILE")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from),
            }),
        })
    }
}
