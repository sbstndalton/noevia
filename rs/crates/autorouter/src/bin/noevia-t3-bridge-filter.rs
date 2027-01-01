//! Thin CLI entrypoint for the narrow T3 MCP bridge allowlist filter (`noevia-t3-bridge-filter`).
//!
//! Security guarantees:
//! - **OFF by default**: requires `NOEVIA_T3_BRIDGE_ALLOWLIST_ENABLED=1` in the environment.
//! - **Zero subprocess execution**: never spawns shells, scripts, or child processes.
//! - **Loopback only**: `--listen` (`127.0.0.1` / `[::1]`) and `--upstream`
//!   (`http://127.0.0.1:<port><path>` / `http://[::1]:<port><path>`) refuse all non-loopback targets.
//! - **Metadata-only audit logging**: writes JSON lines to `stderr` with zero message bodies
//!   and zero authorization tokens.

use autorouter::t3_bridge_allowlist::{
    is_runtime_opt_in_enabled, run_http_proxy_blocking, AllowlistConfig, LoopbackBindAddr,
    LoopbackUpstream, StderrJsonAuditSink, StdioFilterSession, T3BridgeAllowlist,
    T3_BRIDGE_ALLOWLIST_ENABLED_ENV,
};
use std::collections::BTreeSet;
use std::io::{self, BufRead, Write};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

/// Optional environment variable holding an upstream `Bearer` token for `--mode stdio-filter`.
/// Kept strictly in the environment (never a CLI flag) so tokens are not exposed in process args.
const UPSTREAM_BEARER_TOKEN_ENV: &str = "NOEVIA_T3_BRIDGE_UPSTREAM_BEARER_TOKEN";

#[derive(Debug, Clone, PartialEq, Eq)]
enum RunMode {
    Http { listen: LoopbackBindAddr },
    StdioFilter,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CliOptions {
    mode: RunMode,
    upstream: LoopbackUpstream,
    config: AllowlistConfig,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CliParseOutcome {
    Help,
    Run(CliOptions),
}

fn parse_cli_args<I>(args: I) -> Result<CliParseOutcome, String>
where
    I: IntoIterator<Item = String>,
{
    let mut iter = args.into_iter();
    // Skip argv[0]
    let _ = iter.next();

    let mut mode_str: Option<String> = None;
    let mut listen_str: Option<String> = None;
    let mut upstream_str: Option<String> = None;
    let mut allowed_threads: BTreeSet<String> = BTreeSet::new();
    let mut blocked_threads: BTreeSet<String> = BTreeSet::new();
    let mut timeout_ms: Option<u64> = None;

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(CliParseOutcome::Help),
            "--mode" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "missing value for --mode".to_owned())?;
                mode_str = Some(val);
            }
            "--listen" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "missing value for --listen".to_owned())?;
                listen_str = Some(val);
            }
            "--upstream" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "missing value for --upstream".to_owned())?;
                upstream_str = Some(val);
            }
            "--allow-thread" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "missing value for --allow-thread".to_owned())?;
                allowed_threads.insert(val);
            }
            "--block-thread" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "missing value for --block-thread".to_owned())?;
                blocked_threads.insert(val);
            }
            "--timeout-ms" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "missing value for --timeout-ms".to_owned())?;
                let parsed = val
                    .parse::<u64>()
                    .map_err(|_| format!("invalid --timeout-ms value: {val}"))?;
                timeout_ms = Some(parsed);
            }
            unknown => {
                return Err(format!("unknown argument: {unknown}"));
            }
        }
    }

    let upstream_raw = upstream_str.ok_or_else(|| "missing required --upstream URL".to_owned())?;
    let upstream = LoopbackUpstream::parse(&upstream_raw).map_err(|e| format!("{e}"))?;

    let mode_raw = mode_str.ok_or_else(|| "missing required --mode (http|stdio-filter)".to_owned())?;
    let mode = match mode_raw.as_str() {
        "http" => {
            let listen_raw = listen_str
                .ok_or_else(|| "missing required --listen <127.0.0.1:port> for --mode http".to_owned())?;
            let listen = LoopbackBindAddr::parse(&listen_raw).map_err(|e| format!("{e}"))?;
            RunMode::Http { listen }
        }
        "stdio-filter" => {
            if listen_str.is_some() {
                return Err("--listen is not valid with --mode stdio-filter".to_owned());
            }
            RunMode::StdioFilter
        }
        other => {
            return Err(format!(
                "unsupported --mode '{other}' (expected 'http' or 'stdio-filter')"
            ));
        }
    };

    let mut config = AllowlistConfig::default();
    if !allowed_threads.is_empty() {
        config.allowed_thread_ids = Some(allowed_threads);
    }
    config.blocked_thread_ids = blocked_threads;
    if let Some(ms) = timeout_ms {
        config.upstream_timeout_ms = ms;
    }

    Ok(CliParseOutcome::Run(CliOptions {
        mode,
        upstream,
        config,
    }))
}

fn check_opt_in_and_parse<I>(
    env_enabled: Option<&str>,
    args: I,
) -> Result<CliParseOutcome, String>
where
    I: IntoIterator<Item = String>,
{
    let parsed = parse_cli_args(args)?;
    if parsed == CliParseOutcome::Help {
        return Ok(CliParseOutcome::Help);
    }
    if !is_runtime_opt_in_enabled(env_enabled) {
        return Err(format!(
            "FAIL CLOSED: set {T3_BRIDGE_ALLOWLIST_ENABLED_ENV}=1 to enable noevia-t3-bridge-filter"
        ));
    }
    Ok(parsed)
}

fn usage_text() -> &'static str {
    "Usage:\n\
     \x20 NOEVIA_T3_BRIDGE_ALLOWLIST_ENABLED=1 noevia-t3-bridge-filter \\\n\
     \x20   --mode http --listen 127.0.0.1:<port> --upstream http://127.0.0.1:<port>/mcp \\\n\
     \x20   [--allow-thread <id>]... [--block-thread <id>]... [--timeout-ms <ms>]\n\
     \x20 NOEVIA_T3_BRIDGE_ALLOWLIST_ENABLED=1 noevia-t3-bridge-filter \\\n\
     \x20   --mode stdio-filter --upstream http://127.0.0.1:<port>/mcp \\\n\
     \x20   [--allow-thread <id>]... [--block-thread <id>]... [--timeout-ms <ms>]\n"
}

fn main() -> ExitCode {
    let env_val = std::env::var(T3_BRIDGE_ALLOWLIST_ENABLED_ENV).ok();
    let opts = match check_opt_in_and_parse(env_val.as_deref(), std::env::args()) {
        Ok(CliParseOutcome::Help) => {
            let mut out = io::stdout().lock();
            let _ = out.write_all(usage_text().as_bytes());
            return ExitCode::SUCCESS;
        }
        Ok(CliParseOutcome::Run(opts)) => opts,
        Err(msg) => {
            let mut err = io::stderr().lock();
            let _ = writeln!(err, "error: {msg}");
            return ExitCode::from(2);
        }
    };

    let allowlist = T3BridgeAllowlist::new(opts.config);
    let audit = Arc::new(StderrJsonAuditSink);

    match opts.mode {
        RunMode::Http { listen } => {
            let shutdown = Arc::new(AtomicBool::new(false));
            if let Err(e) =
                run_http_proxy_blocking(listen, opts.upstream, allowlist, audit, shutdown)
            {
                let mut err = io::stderr().lock();
                let _ = writeln!(err, "error: http proxy failed: {e}");
                return ExitCode::from(1);
            }
            ExitCode::SUCCESS
        }
        RunMode::StdioFilter => {
            let auth_header = std::env::var(UPSTREAM_BEARER_TOKEN_ENV)
                .ok()
                .filter(|t| !t.trim().is_empty())
                .map(|t| format!("Bearer {}", t.trim()));
            let mut session = StdioFilterSession::new(allowlist, opts.upstream, auth_header);
            let stdin = io::stdin().lock();
            let mut stdout = io::stdout().lock();

            for line_res in stdin.lines() {
                let Ok(line) = line_res else {
                    break;
                };
                if let Some(resp_line) = session.process_line(&line, audit.as_ref()) {
                    if writeln!(stdout, "{resp_line}").is_err() || stdout.flush().is_err() {
                        break;
                    }
                }
            }
            ExitCode::SUCCESS
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vec_args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn cli_fails_closed_when_env_flag_missing_or_zero() {
        let args = vec_args(&[
            "noevia-t3-bridge-filter",
            "--mode",
            "http",
            "--listen",
            "127.0.0.1:8787",
            "--upstream",
            "http://127.0.0.1:3773/mcp",
        ]);
        assert!(check_opt_in_and_parse(None, args.clone()).is_err());
        assert!(check_opt_in_and_parse(Some("0"), args.clone()).is_err());
        assert!(check_opt_in_and_parse(Some("true"), args).is_err());
    }

    #[test]
    fn cli_rejects_non_loopback_listen_and_upstream() {
        let bad_listen = vec_args(&[
            "noevia-t3-bridge-filter",
            "--mode",
            "http",
            "--listen",
            "0.0.0.0:8787",
            "--upstream",
            "http://127.0.0.1:3773/mcp",
        ]);
        assert!(check_opt_in_and_parse(Some("1"), bad_listen).is_err());

        let bad_upstream = vec_args(&[
            "noevia-t3-bridge-filter",
            "--mode",
            "stdio-filter",
            "--upstream",
            "http://198.51.100.5:3773/mcp",
        ]);
        assert!(check_opt_in_and_parse(Some("1"), bad_upstream).is_err());
    }

    #[test]
    fn cli_accepts_valid_http_and_stdio_filter_modes_when_opted_in() -> Result<(), String> {
        let http_args = vec_args(&[
            "noevia-t3-bridge-filter",
            "--mode",
            "http",
            "--listen",
            "127.0.0.1:8787",
            "--upstream",
            "http://127.0.0.1:3773/mcp",
            "--allow-thread",
            "t-1",
            "--block-thread",
            "t-2",
            "--timeout-ms",
            "2500",
        ]);
        let parsed_http = check_opt_in_and_parse(Some("1"), http_args)?;
        match parsed_http {
            CliParseOutcome::Run(opts) => {
                assert_eq!(opts.config.upstream_timeout_ms, 2500);
                assert!(opts
                    .config
                    .allowed_thread_ids
                    .as_ref()
                    .is_some_and(|s| s.contains("t-1")));
                assert!(opts.config.blocked_thread_ids.contains("t-2"));
            }
            CliParseOutcome::Help => return Err("unexpected help".to_owned()),
        }

        let stdio_args = vec_args(&[
            "noevia-t3-bridge-filter",
            "--mode",
            "stdio-filter",
            "--upstream",
            "http://[::1]:3773/mcp",
        ]);
        let parsed_stdio = check_opt_in_and_parse(Some("1"), stdio_args)?;
        match parsed_stdio {
            CliParseOutcome::Run(opts) => assert_eq!(opts.mode, RunMode::StdioFilter),
            CliParseOutcome::Help => return Err("unexpected help".to_owned()),
        }
        Ok(())
    }

    #[test]
    fn cli_rejects_unknown_flags_and_listen_on_stdio_mode() {
        let unknown = vec_args(&[
            "noevia-t3-bridge-filter",
            "--mode",
            "stdio-filter",
            "--upstream",
            "http://127.0.0.1:3773/mcp",
            "--exec",
            "/bin/sh",
        ]);
        assert!(check_opt_in_and_parse(Some("1"), unknown).is_err());

        let bad_combo = vec_args(&[
            "noevia-t3-bridge-filter",
            "--mode",
            "stdio-filter",
            "--listen",
            "127.0.0.1:8787",
            "--upstream",
            "http://127.0.0.1:3773/mcp",
        ]);
        assert!(check_opt_in_and_parse(Some("1"), bad_combo).is_err());
    }
}
