#![forbid(unsafe_code)]
mod health;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // `healthcheck [URL]` is the image HEALTHCHECK probe; any other start serves as before.
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if let Some(code) = health::dispatch(&args, &mut std::io::stderr()) {
        std::process::exit(code);
    }
    serve()
}

#[tokio::main]
async fn serve() -> Result<(), Box<dyn std::error::Error>> {
    match std::env::var("NOEVIA_LAYA_IMPL") {
        Ok(value) if value == "rust" => {}
        Err(std::env::VarError::NotPresent) => {}
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err("NOEVIA_LAYA_IMPL must be UTF-8 rust".into());
        }
        _ => return Err("NOEVIA_LAYA_IMPL must be rust when set".into()),
    }
    if !cfg!(feature = "native-laya") {
        return Err("native-laya feature required".into());
    }
    let mut config = sensitivity_service::Config::production();
    // noevia#3096: the new NOEVIA_SYSTEM_ONE_* names win; the old LAYA_* names still work.
    let env = |name: &str| std::env::var_os(name);
    config.api_key = sensitivity_service::api_key_from_lookup(&env)?;
    config.allowed_hosts = sensitivity_service::allowed_hosts_from_lookup(&env)?;
    // Install shutdown handlers before the90-second engine startup.
    // Cancelling Pool::start drops its owned process-group guards.
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let pool = tokio::select! {
        result=sensitivity_service::Pool::start(config)=>result?,
        _=terminate.recv()=>return Ok(()),
        _=tokio::signal::ctrl_c()=>return Ok(()),
    };
    let listener = match tokio::net::TcpListener::bind(("0.0.0.0", 8040)).await {
        Ok(listener) => listener,
        Err(error) => {
            pool.stop().await;
            return Err(error.into());
        }
    };
    sensitivity_service::serve_with_shutdown(listener, pool, async move {
        tokio::select! { _=terminate.recv()=>(), _=tokio::signal::ctrl_c()=>() }
    })
    .await?;
    Ok(())
}
