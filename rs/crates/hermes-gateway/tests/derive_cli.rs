//! `hermes-derive` must agree with the library the gateway uses, keep secrets off stdout and
//! refuse loose or weak secret files.

use hermes_gateway::identity::{derive_scope, derive_upstream_key, AccountId, ScopeSecret};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

type R = Result<(), Box<dyn std::error::Error>>;

const SCOPE: &str = "synthetic-scope-secret-0123456789abcdef";
const UPSTREAM: &str = "synthetic-upstream-secret-0123456789abc";

fn dir(name: &str) -> Result<PathBuf, std::io::Error> {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    if path.exists() {
        fs::remove_dir_all(&path)?;
    }
    fs::create_dir_all(&path)?;
    Ok(path)
}

fn secret_file(dir: &Path, name: &str, body: &str, mode: u32) -> Result<PathBuf, std::io::Error> {
    let path = dir.join(name);
    fs::write(&path, body)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(mode))?;
    Ok(path)
}

fn derive(scope: &Path, upstream: &Path, account: &str, out: &Path) -> std::io::Result<Output> {
    Command::new(env!("CARGO_BIN_EXE_hermes-derive"))
        .arg("--scope-secret-file")
        .arg(scope)
        .arg("--upstream-secret-file")
        .arg(upstream)
        .arg("--account")
        .arg(account)
        .arg("--out")
        .arg(out)
        .output()
}

#[test]
fn bundle_matches_the_gateway_derivation_and_prints_no_secret() -> R {
    let d = dir("derive-ok")?;
    let s = secret_file(&d, "scope", &format!("{SCOPE}\n"), 0o600)?;
    let u = secret_file(&d, "upstream", UPSTREAM, 0o600)?;
    let out = d.join("bundle");
    let run = derive(&s, &u, "qa-synthetic-a", &out)?;
    assert!(run.status.success(), "{run:?}");

    let account = AccountId::new("qa-synthetic-a").map_err(|e| format!("{e:?}"))?;
    let scope_secret = ScopeSecret::new(SCOPE.into()).map_err(|e| format!("{e:?}"))?;
    let upstream_secret = ScopeSecret::new(UPSTREAM.into()).map_err(|e| format!("{e:?}"))?;
    let scope = derive_scope(&scope_secret, &account);
    let key = derive_upstream_key(&upstream_secret, &account);
    assert_eq!(
        fs::read_to_string(&out)?,
        format!(
            "NV_PROFILE={}\nNV_API_KEY={}\nNV_MCP_SCOPE={}\n",
            scope.profile.as_str(),
            key.as_str(),
            scope.mcp_scope.as_str()
        )
    );
    assert_eq!(fs::metadata(&out)?.permissions().mode() & 0o777, 0o600);

    let printed = [run.stdout, run.stderr].concat();
    let printed = String::from_utf8_lossy(&printed);
    for secret in [SCOPE, UPSTREAM, key.as_str(), scope.mcp_scope.as_str()] {
        assert!(!printed.contains(secret));
    }
    Ok(())
}

#[test]
fn loose_or_weak_secrets_and_existing_output_are_refused() -> R {
    let d = dir("derive-refuse")?;
    let good = secret_file(&d, "good", SCOPE, 0o600)?;
    let loose = secret_file(&d, "loose", SCOPE, 0o640)?;
    let weak = secret_file(&d, "weak", "short", 0o600)?;
    let out = d.join("bundle");
    for bad in [&loose, &weak, &d.join("absent")] {
        assert!(!derive(bad, &good, "qa", &out)?.status.success());
        assert!(!derive(&good, bad, "qa", &out)?.status.success());
        assert!(!out.exists());
    }
    assert!(!derive(&good, &good, "../etc", &out)?.status.success());
    assert!(!out.exists());

    fs::write(&out, "keep")?;
    assert!(!derive(&good, &good, "qa", &out)?.status.success());
    assert_eq!(fs::read_to_string(&out)?, "keep");
    Ok(())
}
