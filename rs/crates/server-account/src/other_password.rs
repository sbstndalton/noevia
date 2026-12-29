//! For a password of something else than Noevia (Novie's page): whether it is the one this account signs in with, which it
//! must not be. An answer to that is as good as a try at the sign-in, so it takes the same limit: as many in the same
//! time, counted for the account and not for an address, and one that isn't the password counts as well.

use crate::open::{LOGIN_FAILURES_PER_ACCOUNT, LOGIN_WINDOW_MS};
use crate::{Account, Fault};
use server_store::rusqlite::types::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SameAsSignIn {
    Yes,
    No,
    /// Looked at too often: not looked at now. The seconds until it is again.
    TooOften(u64),
}

/// Compares `password`, as it is and without spaces at its ends, with the stored hash. Blocking: SQLite and Argon2.
pub fn same_as_sign_in(
    acct: &Account,
    user_id: &str,
    password: &str,
    now: i64,
) -> Result<SameAsSignIn, Fault> {
    let charged = {
        let mut rate = acct.rate.lock().map_err(|_| Fault::Internal)?;
        let key = format!("other-password:{user_id}");
        rate.charge(&key, LOGIN_FAILURES_PER_ACCOUNT, LOGIN_WINDOW_MS, now)
    };
    if charged.limited {
        let left = charged.window.saturating_sub(now).max(1);
        return Ok(SameAsSignIn::TooOften(left.unsigned_abs().div_ceil(1000)));
    }
    let stored = acct.writer.read(|r| {
        r.row(
            "SELECT password_hash FROM users WHERE id=?1",
            [user_id],
            |row| row.get::<_, Value>(0),
        )
    })?;
    let trimmed = password.trim();
    let same = match stored.ok_or(Fault::Internal)? {
        Value::Text(hash) => {
            crate::argon::verify(&hash, password)
                || (trimmed != password && crate::argon::verify(&hash, trimmed))
        }
        // An account that signs in with a passkey only: nothing to compare with, and it takes as long.
        _ => crate::argon::burn(password),
    };
    Ok(if same {
        SameAsSignIn::Yes
    } else {
        SameAsSignIn::No
    })
}
