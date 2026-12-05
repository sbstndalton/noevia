//! `cli-runner`: see the library (`src/lib.rs`). `cli-runner __exec …` is the wrapper the runner
//! starts each CLI through (spawn.rs); it is not for people.

fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if args
        .first()
        .is_some_and(|a| a == cli_runner::spawn::EXEC_ARG)
    {
        std::process::exit(cli_runner::spawn::exec_child(
            args.get(1..).unwrap_or_default(),
        ));
    }
    let cfg = match cli_runner::config::Config::from_env(|k| std::env::var(k).ok()) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("cli-runner: {e}");
            std::process::exit(2);
        }
    };
    // Every CLI is started through this process; nothing it starts may gain privileges by exec.
    if let Err(e) = rustix::thread::set_no_new_privs(true) {
        eprintln!("cli-runner: no_new_privs failed: {e}");
        std::process::exit(2);
    }
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("cli-runner: {e}");
            std::process::exit(2);
        }
    };
    let code = rt.block_on(async move {
        let handle = match cli_runner::start(cfg).await {
            Ok(h) => h,
            Err(e) => {
                // The message is fixed text of this crate or the kind; never a path's contents.
                eprintln!("cli-runner: could not start: {e}");
                return 1;
            }
        };
        eprintln!("cli-runner: listening");
        let term = async {
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(mut s) => {
                    s.recv().await;
                }
                Err(_) => std::future::pending::<()>().await,
            }
        };
        tokio::select! {
            () = term => {},
            _ = tokio::signal::ctrl_c() => {},
        }
        handle.shutdown();
        0
    });
    std::process::exit(code);
}
