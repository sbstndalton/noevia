use std::process::ExitCode;
use std::sync::Arc;
use tokio::io::AsyncBufReadExt;

fn main() -> ExitCode {
    // Image provenance: answered before the runtime starts, stdin is read or any state is touched.
    if std::env::args_os().nth(1).is_some_and(|a| a == "--version") {
        println!("{}", noevia_diary::version_line());
        return ExitCode::SUCCESS;
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == "--healthcheck")
    {
        return run_healthcheck();
    }
    if let Err(msg) = noevia_diary::standalone::from_env() {
        eprintln!("noevia-diary: {msg}");
        return ExitCode::from(2);
    }
    if let Err(msg) = noevia_diary::tenant_delete::from_env() {
        eprintln!("noevia-diary: {msg}");
        return ExitCode::from(2);
    }
    let index_support = match noevia_diary::index_support::from_env() {
        Ok(v) => v,
        Err(msg) => {
            eprintln!("noevia-diary: {msg}");
            return ExitCode::from(2);
        }
    };
    let workspace_ops = match noevia_diary::workspace_ops::from_env() {
        Ok(v) => v,
        Err(msg) => {
            eprintln!("noevia-diary: {msg}");
            return ExitCode::from(2);
        }
    };
    let legacy_storage = match noevia_diary::legacy_storage::from_env() {
        Ok(v) => v,
        Err(msg) => {
            eprintln!("noevia-diary: {msg}");
            return ExitCode::from(2);
        }
    };
    // R9 S2a: the container's main process (DIARY_MAIN=rust), with the Python app as its child.
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    if args.first().is_some_and(|a| a == "--standalone") {
        return match noevia_diary::standalone::parse_args(&args) {
            Ok(a) => serve_standalone(a),
            Err(e) => {
                eprintln!("noevia-diary: {e}");
                ExitCode::from(2)
            }
        };
    }
    if args.first().is_some_and(|a| a == "--main") {
        return match noevia_diary::front::parse_args(&args) {
            Ok(a) => serve_main(a),
            Err(e) => {
                eprintln!("noevia-diary: {e}");
                ExitCode::from(2)
            }
        };
    }
    serve_from_stdin(index_support, workspace_ops, legacy_storage)
}

#[tokio::main(flavor = "current_thread")]
async fn run_healthcheck() -> ExitCode {
    ExitCode::from(noevia_diary::standalone::healthcheck().await)
}

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn serve_standalone(args: noevia_diary::standalone::Args) -> ExitCode {
    ExitCode::from(noevia_diary::standalone::run(args).await)
}

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn serve_main(args: noevia_diary::front::Args) -> ExitCode {
    ExitCode::from(noevia_diary::front::run(args).await)
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn serve_from_stdin(
    index_support: bool,
    workspace_ops: bool,
    legacy_storage: bool,
) -> ExitCode {
    let mut line = String::new();
    let mut stdin = tokio::io::BufReader::new(tokio::io::stdin());
    if stdin.read_line(&mut line).await.is_err() {
        eprintln!("noevia-diary: no start-up config on stdin");
        return ExitCode::from(2);
    }
    let cfg = match noevia_diary::config::parse(&line) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("noevia-diary: {e}");
            return ExitCode::from(2);
        }
    };
    let port = cfg.port;
    let app = Arc::new(
        noevia_diary::server::App::new(cfg)
            .with_index_support(index_support)
            .with_workspace_ops(workspace_ops)
            .with_legacy_storage(legacy_storage),
    );
    let listener = match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("noevia-diary: cannot listen on 127.0.0.1:{port}: {e}");
            return ExitCode::from(3);
        }
    };
    eprintln!("noevia-diary: listening on 127.0.0.1:{port}");
    match noevia_diary::serve(listener, app).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("noevia-diary: server error: {e}");
            ExitCode::from(1)
        }
    }
}
