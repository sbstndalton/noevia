//! Reading secrets and other trusted files. Only paths come from the environment; a secret value
//! is never taken from it, never logged and never copied to another file.
//!
//! A file is refused when it is a symlink, not a regular file, too large, owned by someone else, or
//! (for secrets) has any group or other permission bit. Errors name the path and the problem only.
//!
//! Keeping the secrets out of backups is a deployment rule the process cannot enforce: see
//! the private hermes-p1 tools' `appdata-backup-excludes.txt` and `check-backup-secrets.sh` (moved out of this repository).

use crate::identity::ScopeSecret;
use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use zeroize::Zeroizing;

/// A secret file longer than this is a mistake (wrong path), not a secret.
const MAX_SECRET_FILE_BYTES: u64 = 4096;

/// Group and other bits: none may be set on a secret.
pub const SECRET_FORBIDDEN_MODE: u32 = 0o077;
/// Group and other write bits: none may be set on a file the gateway trusts.
pub const TRUSTED_FORBIDDEN_MODE: u32 = 0o022;

/// Reads a small regular file that passes the owner and mode rules. The buffer is zeroized on drop.
pub fn read_trusted_file(
    path: &Path,
    forbidden_mode: u32,
    max_bytes: u64,
) -> Result<Zeroizing<Vec<u8>>, String> {
    let shown = path.display();
    let nofollow =
        i32::try_from((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits())
            .map_err(|_| "unsupported open flags".to_string())?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(nofollow)
        .open(path)
        .map_err(|e| format!("cannot open {shown}: {}", e.kind()))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("cannot stat {shown}: {}", e.kind()))?;
    if !meta.is_file() || meta.len() > max_bytes {
        return Err(format!("{shown} is not a small regular file"));
    }
    let euid = rustix::process::geteuid().as_raw();
    if euid != 0 && meta.uid() != euid && meta.uid() != 0 {
        return Err(format!("{shown} is owned by another user"));
    }
    if meta.mode() & forbidden_mode != 0 {
        return Err(format!(
            "{shown} is open to group or others (mode {:o})",
            meta.mode() & 0o777
        ));
    }
    // Sized up front so reading does not leave reallocated copies behind.
    let capacity = usize::try_from(max_bytes).map_err(|_| "size limit too large".to_string())?;
    let mut bytes = Zeroizing::new(Vec::with_capacity(capacity + 1));
    file.take(max_bytes)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("cannot read {shown}: {}", e.kind()))?;
    Ok(bytes)
}

/// One root secret: mode with no group/other bits, one trailing newline ignored, at least 32 bytes.
/// The gateway and `hermes-derive` both read through this, so they use the same bytes.
pub fn read_secret(path: &Path) -> Result<ScopeSecret, String> {
    let mut bytes = read_trusted_file(path, SECRET_FORBIDDEN_MODE, MAX_SECRET_FILE_BYTES)?;
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
    }
    ScopeSecret::new(bytes.to_vec())
        .map_err(|_| format!("{}: secret shorter than 32 bytes", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{symlink, PermissionsExt};

    type R = Result<(), Box<dyn std::error::Error>>;

    fn file(dir: &Path, name: &str, body: &[u8], mode: u32) -> std::io::Result<std::path::PathBuf> {
        let path = dir.join(name);
        fs::write(&path, body)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(mode))?;
        Ok(path)
    }

    #[test]
    fn a_good_secret_file_loads() -> R {
        let d = tempfile::tempdir()?;
        assert!(read_secret(&file(d.path(), "k", &[b'a'; 40], 0o600)?).is_ok());
        assert!(read_secret(&file(d.path(), "r", &[b'a'; 32], 0o400)?).is_ok());
        Ok(())
    }

    #[test]
    fn loose_short_linked_huge_or_missing_secrets_are_refused() -> R {
        let d = tempfile::tempdir()?;
        let good = file(d.path(), "good", &[b'a'; 40], 0o600)?;
        let link = d.path().join("link");
        symlink(&good, &link)?;
        let mut short = vec![b'a'; 31];
        short.push(b'\n');
        for (path, what) in [
            (
                file(d.path(), "group", &[b'a'; 40], 0o640)?,
                "group or others",
            ),
            (
                file(d.path(), "other", &[b'a'; 40], 0o604)?,
                "group or others",
            ),
            (file(d.path(), "short", &short, 0o600)?, "shorter than 32"),
            (
                file(d.path(), "huge", &[b'a'; 5000], 0o600)?,
                "small regular file",
            ),
            (link, "cannot open"),
            (d.path().to_path_buf(), "small regular file"),
            (d.path().join("missing"), "cannot open"),
        ] {
            let err = read_secret(&path).map(|_| ()).err().unwrap_or_default();
            assert!(err.contains(what), "{}: {err}", path.display());
            assert!(!err.contains("aaaa"), "error carries secret bytes");
        }
        Ok(())
    }
}
