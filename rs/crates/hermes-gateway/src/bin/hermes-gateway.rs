//! The Hermes auth gateway process. Configuration is the environment ([`hermes_gateway::settings`]);
//! it takes no arguments. Anything wrong at start ends the process before it listens.

use hermes_gateway::serve::{serve, serve_phone, Limits, Service};
use hermes_gateway::settings::Settings;
use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    let settings = match Settings::from_lookup(|name| std::env::var(name).ok()) {
        Ok(settings) => settings,
        Err(why) => {
            eprintln!("hermes-gateway: not starting: {why}");
            return ExitCode::FAILURE;
        }
    };
    let listener = match tokio::net::TcpListener::bind(settings.bind).await {
        Ok(listener) => listener,
        Err(e) => {
            eprintln!(
                "hermes-gateway: cannot listen on {}: {}",
                settings.bind,
                e.kind()
            );
            return ExitCode::FAILURE;
        }
    };
    let phone_bind = settings
        .live
        .as_ref()
        .and_then(|live| live.phone.as_ref())
        .map(|phone| phone.bind);
    let phone_listener = match phone_bind {
        None => None,
        Some(bind) => match tokio::net::TcpListener::bind(bind).await {
            Ok(listener) => {
                eprintln!("hermes-gateway: phone-app listener on {bind}");
                Some(listener)
            }
            Err(e) => {
                eprintln!("hermes-gateway: cannot listen on {bind}: {}", e.kind());
                return ExitCode::FAILURE;
            }
        },
    };
    match &settings.live {
        Some(live) => eprintln!(
            "hermes-gateway: on, listening on {}, {} instance(s)",
            settings.bind, live.instances
        ),
        None => eprintln!(
            "hermes-gateway: switch off, listening on {}, every request is 404",
            settings.bind
        ),
    }
    let service = Service::new(settings.live, Limits::default());
    if let Some(phone_listener) = phone_listener {
        tokio::spawn(serve_phone(phone_listener, std::sync::Arc::clone(&service)));
    }
    serve(listener, service).await;
    ExitCode::SUCCESS
}
