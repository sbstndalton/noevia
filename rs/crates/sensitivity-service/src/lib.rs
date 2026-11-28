#![forbid(unsafe_code)]
mod config;
mod http;
mod validation;
mod worker;
pub use http::{serve_with_shutdown, CONNECTION_CAP};
pub use validation::{validate, BODY_CAP};
pub use worker::{
    default_allowed_hosts, parse_allowed_hosts, parse_api_key, Config, Failure, Pool, Secret,
};
#[cfg(test)]
#[path = "../tests/support/oracle.rs"]
mod oracle;
