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
//! | `NOEVIA_HERMES_AGENT_ADDRS` | with the phone listener | addresses the Hermes host appears as; requests from them are refused (optional otherwise) |
//! | `NOEVIA_HERMES_APP_LISTENER` | optional | exactly `1` opens the phone-app listener and app keys |
//! | `NOEVIA_HERMES_APP_BIND` | phone listener | `ipv4:port`: loopback, or the Tailscale address below |
//! | `NOEVIA_HERMES_TAILSCALE_ADDR` | phone listener, off loopback | this host's Tailscale IPv4 address |
//! | `NOEVIA_HERMES_APP_KEY_PEPPER_FILE` | phone listener | secret mixed into the stored key hashes |
//!
//! `TRUST_PROXY`, `ADDITIONAL_TRUSTED_ORIGINS` and `NOEVIA_FEATURE_NATIVE_CLIENT_AUTH` mean what
//! they mean to the web server.

use crate::api_keys::KeyHasher;
use crate::config::{GatewayConfig, Switch, SWITCH_ENV};
use crate::gateway::Gateway;
use crate::identity::{derive_upstream_key, AccountId};
use crate::key_store::KeyStore;
use crate::ledger::Ledger;
use crate::login::Login;
use crate::phone;
use crate::secrets::{
    read_secret, read_trusted_file, SECRET_FORBIDDEN_MODE, TRUSTED_FORBIDDEN_MODE,
};
use crate::upstreams::{local_only, parse_allowed, Upstreams, MAX_TABLE_BYTES};
use server_auth::AuthConfig;
use std::collections::BTreeSet;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::{Path, PathBuf};

const MAX_PEPPER_FILE_BYTES: u64 = 4096;

/// Everything a running (switched on) gateway holds.
pub struct Live {
    pub gateway: Gateway,
    pub login: Login,
    pub ledger: Ledger,
    pub instances: usize,
    pub upstream_source: Option<Ipv4Addr>,
    pub pause_file: Option<PathBuf>,
    /// Requests from these addresses are refused on both listeners.
    pub agent_addrs: BTreeSet<Ipv4Addr>,
    /// `None` unless the phone listener is on.
    pub phone: Option<Phone>,
}

/// What the phone listener and app keys need.
pub struct Phone {
    pub bind: SocketAddrV4,
    pub keys: KeyStore,
    pub hasher: KeyHasher,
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
        let mut auth =
            AuthConfig::from_lookup(&get).map_err(|e| format!("sign-in settings: {e}"))?;
        let data_dir = PathBuf::from(required("UI_DATA_DIR")?);
        auth.settle_old_cookie_names(&get, &data_dir);
        let login = Login::new(auth, data_dir);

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
        let phone_on = get(phone::SWITCH_ENV).as_deref() == Some("1");
        let mut agent_addrs = match get("NOEVIA_HERMES_AGENT_ADDRS").filter(|v| !v.is_empty()) {
            Some(list) => phone::parse_agent_addrs(&list).ok_or(
                "NOEVIA_HERMES_AGENT_ADDRS must list IPv4 addresses, not 127.0.0.1 or 0.0.0.0",
            )?,
            None if phone_on => return Err("NOEVIA_HERMES_AGENT_ADDRS is required".into()),
            None => BTreeSet::new(),
        };
        // The instances' own addresses never make requests of the gateway.
        agent_addrs.extend(allowed.iter().copied().filter(|ip| !ip.is_loopback()));
        let state_dir = PathBuf::from(required("NOEVIA_HERMES_STATE_DIR")?);
        let phone = if phone_on {
            let app_bind: SocketAddrV4 = required("NOEVIA_HERMES_APP_BIND")?
                .parse()
                .map_err(|_| "NOEVIA_HERMES_APP_BIND must be ipv4:port".to_string())?;
            let tailscale = match get("NOEVIA_HERMES_TAILSCALE_ADDR").filter(|v| !v.is_empty()) {
                None => None,
                Some(v) => Some(v.parse::<Ipv4Addr>().map_err(|_| {
                    "NOEVIA_HERMES_TAILSCALE_ADDR must be an IPv4 address".to_string()
                })?),
            };
            phone::check_bind(app_bind, tailscale)?;
            if app_bind == bind || upstreams.target_addresses().any(|t| t == app_bind) {
                return Err("NOEVIA_HERMES_APP_BIND is already in use by the gateway".into());
            }
            let pepper_path = required("NOEVIA_HERMES_APP_KEY_PEPPER_FILE")?;
            let pepper = read_trusted_file(
                Path::new(&pepper_path),
                SECRET_FORBIDDEN_MODE,
                MAX_PEPPER_FILE_BYTES,
            )?;
            let pepper = pepper.strip_suffix(b"\n").unwrap_or(&pepper);
            for other in [
                "NOEVIA_HERMES_SCOPE_SECRET_FILE",
                "NOEVIA_HERMES_UPSTREAM_SECRET_FILE",
            ] {
                let other = read_trusted_file(
                    Path::new(&required(other)?),
                    SECRET_FORBIDDEN_MODE,
                    MAX_PEPPER_FILE_BYTES,
                )?;
                if other.strip_suffix(b"\n").unwrap_or(&other) == pepper {
                    return Err("the app key pepper must differ from the other secrets".into());
                }
            }
            let hasher = KeyHasher::new(pepper.to_vec())
                .map_err(|_| format!("{pepper_path}: secret shorter than 32 bytes"))?;
            let keys = KeyStore::open(&state_dir).map_err(|e| format!("app keys: {}", e.0))?;
            Some(Phone {
                bind: app_bind,
                keys,
                hasher,
            })
        } else {
            None
        };
        let ledger = Ledger::open(&state_dir).map_err(|e| format!("ownership ledger: {}", e.0))?;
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
                agent_addrs,
                phone,
                pause_file: get("NOEVIA_HERMES_PAUSE_FILE")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from),
            }),
        })
    }
}
