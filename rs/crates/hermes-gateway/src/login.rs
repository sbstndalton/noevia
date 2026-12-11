//! The login adapter: Noevia's own request gate (`server-auth`), nothing of its own.
//!
//! `cowork.db` is opened read-only through `server-store`. Cookie sessions get the gate's CSRF,
//! Origin and Sec-Fetch-Site rules; `nva_` device tokens work only when native client sign-in is on.
//! The legacy `UI_AUTH_TOKEN` bearer, which acts as an admin, is not accepted here.
//!
//! Read-only means the gateway does not move a session's `last_seen_at`: a session used only here
//! still idles out after the usual seven days.

use crate::identity::{AccountId, AuthVia, AuthenticatedUser, Role};
use server_auth::{AuthConfig, Authenticator, Credential, Creds, Refusal};
use server_store::Store;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use zeroize::Zeroize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginRefusal {
    /// No valid credential: 401.
    Unauthorized,
    /// A write without a valid CSRF token or from a foreign origin: 403.
    Csrf,
    /// A device token where a browser session is needed: 403.
    BrowserOnly,
    /// The database could not be read: 503, never signed in.
    Unavailable,
}

/// A browser session's own facts, for managing app keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionFacts {
    /// When this session signed in.
    pub created_at_ms: i64,
    /// The account's `credential_epoch` read with the session.
    pub credential_epoch: i64,
}

/// A signed-in request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signed {
    pub user: AuthenticatedUser,
    /// Set for a browser session only.
    pub session: Option<SessionFacts>,
}

pub struct Login {
    auth: Authenticator,
    data_dir: PathBuf,
    /// Opened on first use and kept once it opens; a failed open is retried.
    store: Mutex<Option<Arc<Store>>>,
}

impl Login {
    pub fn new(mut config: AuthConfig, data_dir: PathBuf) -> Login {
        config.legacy_token.zeroize();
        config.legacy_compat = false;
        Login {
            auth: Authenticator::new(config),
            data_dir,
            store: Mutex::new(None),
        }
    }

    fn store(&self) -> Result<Arc<Store>, LoginRefusal> {
        let mut slot = self.store.lock().map_err(|_| LoginRefusal::Unavailable)?;
        if let Some(store) = slot.as_ref() {
            return Ok(Arc::clone(store));
        }
        let store = Arc::new(Store::open(&self.data_dir).map_err(|_| LoginRefusal::Unavailable)?);
        *slot = Some(Arc::clone(&store));
        Ok(store)
    }

    /// Blocking (SQLite). `pathname` is the path as the browser asked for it.
    pub fn authenticate(
        &self,
        creds: &Creds,
        pathname: &str,
        now_ms: i64,
    ) -> Result<Signed, LoginRefusal> {
        let store = self.store()?;
        let identity = match self.auth.gate(&store, creds, pathname, now_ms) {
            Ok(Ok(identity)) => identity,
            Ok(Err(Refusal::Unauthorized)) => return Err(LoginRefusal::Unauthorized),
            Ok(Err(Refusal::Csrf)) => return Err(LoginRefusal::Csrf),
            Ok(Err(Refusal::BrowserOnly | Refusal::ServiceScope)) => {
                return Err(LoginRefusal::BrowserOnly)
            }
            Err(_) => return Err(LoginRefusal::Unavailable),
        };
        let (via, session) = match identity.credential {
            Credential::Session {
                id_hash,
                credential_epoch,
                ..
            } => {
                let created_at = store
                    .read(|r| {
                        r.row(
                            "SELECT created_at FROM sessions WHERE id_hash=?1",
                            [&id_hash],
                            |row| row.get::<_, i64>(0),
                        )
                    })
                    .map_err(|_| LoginRefusal::Unavailable)?;
                let facts = created_at
                    .zip(credential_epoch)
                    .map(|(created, epoch)| SessionFacts {
                        created_at_ms: created,
                        credential_epoch: epoch,
                    });
                (AuthVia::BrowserSession, facts)
            }
            Credential::Device { .. } => (AuthVia::DeviceToken, None),
            Credential::Legacy => return Err(LoginRefusal::Unauthorized),
        };
        if identity.user.disabled {
            return Err(LoginRefusal::Unauthorized);
        }
        Ok(Signed {
            user: AuthenticatedUser {
                account: AccountId::new(&identity.user.id)
                    .map_err(|_| LoginRefusal::Unauthorized)?,
                role: match identity.user.role {
                    server_auth::Role::Admin => Role::Admin,
                    server_auth::Role::Member => Role::Member,
                },
                via,
            },
            session,
        })
    }

    /// Blocking (SQLite). Whether an app key made at `credential_epoch` still stands for this
    /// account: it exists, is not disabled, and no password change or reset happened since.
    pub fn key_still_valid(
        &self,
        account: &AccountId,
        credential_epoch: i64,
    ) -> Result<bool, LoginRefusal> {
        self.store()?
            .read(|r| {
                r.row(
                    "SELECT 1 FROM users WHERE id=?1 AND credential_epoch=?2 AND disabled_at IS NULL",
                    (account.as_str(), credential_epoch),
                    |_| Ok(()),
                )
            })
            .map(|found| found.is_some())
            .map_err(|_| LoginRefusal::Unavailable)
    }
}
