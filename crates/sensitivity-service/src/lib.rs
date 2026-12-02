#![forbid(unsafe_code)]
mod config;
mod http;
mod validation;
mod worker;
pub use http::{serve_with_shutdown, CONNECTION_CAP};
pub use validation::{validate, BODY_CAP};
pub use worker::{
    allowed_hosts_from_lookup, api_key_from_lookup, default_allowed_hosts, parse_allowed_hosts,
    parse_api_key, Config, Failure, Pool, Secret, ALLOWED_HOSTS_ENV, ALLOWED_HOSTS_ENV_OLD,
    API_KEY_ENV, API_KEY_ENV_OLD,
};
#[cfg(test)]
#[path = "../tests/support/oracle.rs"]
mod oracle;
