//! `cli-fetch`: looks once an hour. `cli-fetch --once` looks once, prints what it found and ends (0 when every look
//! succeeded). Settings: `CLI_FETCH_PROXY` (the egress proxy with this worker's token), `CLI_FETCH_STATE` (its folder).

use cli_fetch::{load, makers, net::Net, record, save, LOOKED_AT};
use cli_runner_proto::look::LookFile;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const EVERY: Duration = Duration::from_secs(60 * 60);

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let once = match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [] => false,
        [a] if a == "--once" => true,
        _ => {
            eprintln!("usage: cli-fetch [--once]");
            return ExitCode::from(2);
        }
    };
    match run(once).await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(why) => {
            eprintln!("cli-fetch: {why}");
            ExitCode::from(2)
        }
    }
}

async fn run(once: bool) -> Result<bool, String> {
    let set = |name: &str| {
        let value = std::env::var(name).ok().filter(|v| !v.is_empty());
        value.ok_or(format!("{name} is not set"))
    };
    let net = Net::new(&set("CLI_FETCH_PROXY")?).map_err(|r| r.0.to_owned())?;
    let dir = PathBuf::from(set("CLI_FETCH_STATE")?);
    let mut state = load(&dir, now())?;
    loop {
        let good = round(&mut state, &net, &dir).await?;
        if once {
            return Ok(good);
        }
        tokio::time::sleep(EVERY).await;
    }
}

/// Looks at every maker, one after the other. `true` when all of them could be read and believed.
async fn round(state: &mut LookFile, net: &Net, dir: &Path) -> Result<bool, String> {
    let mut good = true;
    for cli in LOOKED_AT {
        let got = makers::look(cli, net).await;
        let look = state.clis.entry(cli).or_default();
        record(look, got, now());
        let newest = look.newest.as_deref().unwrap_or("none");
        match &look.failed {
            None if look.signed => println!("{}: {newest}, signature good", cli.as_str()),
            None => println!("{}: {newest}, not signed by its maker", cli.as_str()),
            Some(why) => {
                good = false;
                println!("{}: could not look ({why})", cli.as_str());
            }
        }
        save(dir, state).map_err(|e| format!("could not save the state: {}", e.kind()))?;
    }
    Ok(good)
}

fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}
