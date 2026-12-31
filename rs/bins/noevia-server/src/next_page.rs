//! The new page, for the one account named in `NOEVIA_NEXT_PAGE_ACCOUNT`, in a browser's own session; nobody without
//! it. [`allowed`] is the only answer to "may this caller have it": `GET /api/features` asks it for `nextPage`,
//! [`place`] asks it for the page itself, and any route that exists only for the new page must ask it too and refuse
//! everyone else. What the page hides in the browser hides nothing. It opens no data and no permission.
//!
//! The page is `ui-next.html`, beside today's page in the same build. `GET /next` answers it, with the headers of
//! today's page, for who is [`allowed`]. Its own file name answers nobody else either. Refused is not a status of its
//! own: the request goes on as one for an address that names nothing, so the answer is the one any unknown address gets.
//! The files it loads from `/v2-assets/` are not gated.

use crate::{identity, owner_loop, static_files, App};
use axum::body::Body;
use axum::http::{uri::PathAndQuery, Method, Request, Uri};
use server_auth::{Credential, Creds, Identity};
use std::sync::Arc;

/// The one account's id. Unset or empty: nobody.
pub const ACCOUNT_ENV: &str = "NOEVIA_NEXT_PAGE_ACCOUNT";
/// Its name in `GET /api/features`, there only for that account.
pub const FLAG: &str = "nextPage";
/// The address of the new page.
pub const PAGE: &str = "/next";
/// Its file in the build, and the path the front serves it from.
pub const FILE_PATH: &str = "/ui-next.html";
const FILE: &str = "ui-next.html";
/// Addresses that name nothing. A request goes on to the one of its own kind, so that it takes the same way through
/// the front as any other such path: [`NOWHERE`] if its path is canonical, else one of the two that are not, the
/// second for a path under `/api/`, which is marked as the API's in the answer.
const NOWHERE: &str = "/__nothing-here";
const NOWHERE_NOT_CANONICAL: &str = "/./__nothing-here";
const NOWHERE_UNDER_API: &str = "/api/../__nothing-here";

/// The account of [`ACCOUNT_ENV`].
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Account(Option<String>);

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("next_page::Account(..)")
    }
}

impl Account {
    /// Anything that can't be one account id (a name, a `*`, a list) refuses startup, because it would quietly do
    /// nothing. The message names the setting and never repeats the value.
    pub fn parse(raw: Option<&str>) -> Result<Account, String> {
        match raw.unwrap_or_default().trim() {
            "" => Ok(Account(None)),
            id if crate::try_new::uuid_shaped(id) => Ok(Account(Some(id.to_owned()))),
            _ => Err(format!(
                "{ACCOUNT_ENV}: must be one account id (36 characters, small letters) or empty"
            )),
        }
    }
}

/// Whether the person behind this identity may have the new page: the named account, signed in with a browser's
/// session. An app's or service's token and the old shared token are refused, whoever they act for; so is every other
/// account, an administrator included. The identity must come from the gate of this very request.
pub fn allowed(account: &Account, identity: &Identity) -> bool {
    matches!(identity.credential, Credential::Session { .. })
        && !identity.user.disabled
        && account.0.as_deref() == Some(identity.user.id.as_str())
}

/// Whether `path` names the page's file at the root of the build, however it is spelled: percent-encoded, in another
/// case, with backslashes, doubled slashes or dot segments, with a slash or anything else after it (`.br`, `.gz`).
fn spells_the_file(path: &str) -> bool {
    let decoded = owner_loop::percent_decode_ascii_lower(path).replace('\\', "/");
    owner_loop::collapse_slashes_and_dots(&decoded)
        .strip_prefix('/')
        .is_some_and(|name| name.starts_with(FILE))
}

/// The same for a request: the path as sent, and as Node reads it (`whatwg`), which is who answers a path that is not
/// canonical. An `/api/` route is never the build's file, whatever its own parts are called.
fn asks_for_the_file(raw: &str, whatwg: Option<&str>) -> bool {
    if whatwg.unwrap_or(raw).starts_with("/api/") {
        return false;
    }
    spells_the_file(raw) || whatwg.is_some_and(spells_the_file)
}

/// The gate's own answer for these credentials, the one `/api/features` gets, put to [`allowed`]. No setting, not
/// signed in or anything that goes wrong is a no.
async fn caller_may(app: &Arc<App>, creds: Creds) -> bool {
    if app.config.next_page.0.is_none() {
        return false;
    }
    let layer = Arc::clone(&app.identity);
    let asked =
        tokio::task::spawn_blocking(move || layer.gate_current_blocking(&creds, "/api/features"))
            .await;
    matches!(asked, Ok(Ok(it)) if allowed(&app.config.next_page, &it))
}

/// Points the request at `path`, keeping its query. A target that can't be built leaves the address that names nothing.
fn point(req: &mut Request<Body>, path: &str) {
    let target = match req.uri().query() {
        Some(query) => format!("{path}?{query}"),
        None => path.to_owned(),
    };
    let mut parts = req.uri().clone().into_parts();
    parts.path_and_query = PathAndQuery::try_from(target).ok();
    *req.uri_mut() = Uri::from_parts(parts).unwrap_or_else(|_| Uri::from_static(NOWHERE));
}

/// Run before anything is dispatched. Who may have the page: `GET`/`HEAD /next` goes on as its file. Who may not: a
/// request for the file goes on as one for nothing. Every other request is left as it came.
pub async fn place(app: &Arc<App>, req: &mut Request<Body>) {
    let whatwg = identity::whatwg_pathname_of(req.uri());
    let page = req.uri().path() == PAGE && matches!(*req.method(), Method::GET | Method::HEAD);
    let file = asks_for_the_file(req.uri().path(), whatwg.as_deref());
    if !page && !file {
        return;
    }
    let creds = Creds::from_headers(
        req.method().as_str(),
        req.headers()
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_bytes())),
    );
    let may = caller_may(app, creds).await;
    if page && may {
        point(req, FILE_PATH);
    } else if file && !may {
        let nowhere = nowhere_like(req.uri().path());
        point(req, nowhere);
    }
}

fn nowhere_like(path: &str) -> &'static str {
    if static_files::canonical(path) {
        NOWHERE
    } else if path.starts_with("/api/") {
        NOWHERE_UNDER_API
    } else {
        NOWHERE_NOT_CANONICAL
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use server_auth::{PublicUser, Role};

    const ONE: &str = "00000000-0000-4000-8000-0000000000a1";
    const TWO: &str = "00000000-0000-4000-8000-0000000000b2";

    fn session() -> Credential {
        Credential::Session {
            id_hash: "made-up".into(),
            csrf_hash: "made-up".into(),
            credential_epoch: None,
        }
    }

    fn device(client_name: &str) -> Credential {
        Credential::Device {
            grant_id: "made-up".into(),
            client_name: client_name.into(),
            expires_at: i64::MAX,
        }
    }

    fn who(id: &str, role: Role, credential: Credential) -> Identity {
        Identity {
            user: PublicUser {
                id: id.into(),
                username: "made-up".into(),
                display_name: "Made up".into(),
                role,
                disabled: false,
                diary_enabled: false,
                onboarded: true,
            },
            account_role: role,
            credential,
        }
    }

    fn named() -> Account {
        Account::parse(Some(ONE)).unwrap()
    }

    #[test]
    fn the_named_account_in_a_browser_session_is_allowed_whatever_its_role() {
        for role in [Role::Admin, Role::Member] {
            assert!(allowed(&named(), &who(ONE, role, session())));
        }
        let spaced = Account::parse(Some(&format!("  {ONE}\n"))).unwrap();
        assert!(allowed(&spaced, &who(ONE, Role::Member, session())));
    }

    #[test]
    fn another_account_is_refused_an_administrator_too() {
        for role in [Role::Admin, Role::Member] {
            assert!(!allowed(&named(), &who(TWO, role, session())));
            assert!(!allowed(&named(), &who("", role, session())));
        }
    }

    #[test]
    fn the_named_account_without_a_browser_session_is_refused() {
        for credential in [
            Credential::Legacy,
            device("Phone"),
            device("service:made-up:inference"),
        ] {
            let it = who(ONE, Role::Admin, credential);
            assert!(!allowed(&named(), &it), "{it:?}");
        }
    }

    #[test]
    fn a_disabled_account_is_refused() {
        let mut it = who(ONE, Role::Admin, session());
        it.user.disabled = true;
        assert!(!allowed(&named(), &it));
    }

    #[test]
    fn unset_or_empty_is_nobody() {
        for raw in [None, Some(""), Some("  "), Some("\n")] {
            let nobody = Account::parse(raw).unwrap();
            for id in [ONE, TWO, ""] {
                let it = who(id, Role::Admin, session());
                assert!(!allowed(&nobody, &it), "{raw:?} {id}");
            }
        }
        assert!(!allowed(
            &Account::default(),
            &who("", Role::Admin, session())
        ));
    }

    #[test]
    fn every_spelling_of_the_file_is_seen() {
        for path in [
            "/ui-next.html",
            "/UI-NEXT.HTML",
            "/Ui-Next.Html",
            "/ui-next.html/",
            "/ui-next.html/x",
            "/ui-next.html.br",
            "/ui-next.html.gz",
            "/ui-next.html.gzip",
            "/ui-next.html;x",
            "/ui-next%2Ehtml",
            "/%75i-next.html",
            "/ui%2Dnext.html",
            "/%2Fui-next.html",
            "//ui-next.html",
            "///ui-next.html",
            "/./ui-next.html",
            "/x/../ui-next.html",
            "/x/%2e%2E/ui-next.html",
            "/x%2F..%2Fui-next.html",
            "/\\ui-next.html",
            "/x\\..\\ui-next.html",
            "/%5Cui-next.html",
        ] {
            assert!(spells_the_file(path), "{path}");
        }
        for path in [
            "/",
            "/next",
            "/ui-next",
            "/ui-next.htm",
            "/ui-v2.html",
            "/index.html",
            "/v2-assets/ui-next-BXvespbm.js",
            "/v2-assets/ui-next.html",
            "/c/ui-next.html",
            "/ui-next.html/..",
            "/__nothing-here",
        ] {
            assert!(!spells_the_file(path), "{path}");
        }
    }

    #[test]
    fn an_api_route_is_never_the_file() {
        for path in [
            "/api/storage/file/ui-next.html",
            "/api/x/..%2F..%2F..%2Fui-next.html",
        ] {
            assert!(!asks_for_the_file(path, Some(path)), "{path}");
        }
        // Out of /api/ again, it is.
        assert!(asks_for_the_file(
            "/api/../ui-next.html",
            Some("/ui-next.html")
        ));
    }

    #[test]
    fn the_addresses_that_name_nothing_are_no_file_and_no_place_of_the_app() {
        assert!(static_files::canonical(NOWHERE));
        assert!(!static_files::canonical(NOWHERE_NOT_CANONICAL));
        assert!(!static_files::canonical(NOWHERE_UNDER_API));
        assert_eq!(nowhere_like("/ui-next.html"), NOWHERE);
        assert_eq!(nowhere_like("//ui-next.html"), NOWHERE_NOT_CANONICAL);
        assert_eq!(nowhere_like("/api/../ui-next.html"), NOWHERE_UNDER_API);
        assert!(!static_files::is_client_route(NOWHERE));
        assert!(!static_files::is_client_route(PAGE));
        assert!(!spells_the_file(NOWHERE));
    }

    #[test]
    fn what_is_no_single_account_id_refuses_startup_without_repeating_it() {
        for raw in [
            "*".to_owned(),
            "1".to_owned(),
            "everybody".to_owned(),
            format!("{ONE},{TWO}"),
            format!("{ONE},"),
            format!("{ONE} {TWO}"),
            ONE.to_uppercase(),
            ONE[1..].to_owned(),
        ] {
            let said = Account::parse(Some(&raw)).unwrap_err();
            assert_eq!(
                said,
                format!(
                    "{ACCOUNT_ENV}: must be one account id (36 characters, small letters) or empty"
                ),
                "{raw}"
            );
        }
    }
}
