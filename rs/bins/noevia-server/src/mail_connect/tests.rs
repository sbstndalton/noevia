use super::*;
use crate::mail_connect::socket::{
    validate_accounts_json, validate_connect_json, validate_disconnect_json, ConnectFailCode,
    ConnectOutcome, MailboxId, ServiceError,
};

#[test]
fn settings_off_when_unset_or_empty() {
    assert!(Settings::read(|_| None).unwrap().is_none());
    assert!(Settings::read(|_| Some("".into())).unwrap().is_none());
    assert!(Settings::read(|_| Some("   ".into())).unwrap().is_none());
}

#[test]
fn settings_require_account_and_safe_absolute_socket_path() {
    let err = Settings::read(|k| match k {
        SOCKET_ENV => Some("/run/mail-server/control.sock".into()),
        _ => None,
    })
    .unwrap_err();
    assert!(err.contains(novie_tab::ACCOUNT_ENV));

    for bad in [
        "relative/path.sock",
        "/run/../etc/passwd",
        "/run/./control.sock",
        "/run/mail-server/",
        "/run//control.sock",
        "///",
        "/.",
        "/..",
        "/run/has space.sock",
        "/run/$bad.sock",
        "/",
    ] {
        let res = Settings::read(|k| match k {
            SOCKET_ENV => Some(bad.into()),
            k if k == novie_tab::ACCOUNT_ENV => Some("acc-1".into()),
            _ => None,
        });
        assert!(res.is_err(), "expected {bad:?} to be rejected");
    }

    let ok = Settings::read(|k| match k {
        SOCKET_ENV => Some("/run/mail-server/control.sock".into()),
        k if k == novie_tab::ACCOUNT_ENV => Some("acc-1".into()),
        _ => None,
    })
    .unwrap()
    .unwrap();
    assert!(ok.is_for("acc-1"));
    assert!(!ok.is_for("acc-2"));
    assert_eq!(ok.expected_peer_uid(), socket::MAIL_SERVICE_UID);
    assert_eq!(socket::MAIL_SERVICE_UID, 10101);
}

#[test]
fn google_auth_url_uses_fixed_parts_and_scopes() {
    let challenge = pkce_challenge_s256("test-verifier-value");
    let his = build_google_auth_url(
        "cid-his.apps.googleusercontent.com",
        "https://noevia.example/api/mail/google/back",
        MailboxId::His,
        "state-1",
        &challenge,
    )
    .unwrap();
    let parsed = url::Url::parse(&his).unwrap();
    assert_eq!(parsed.scheme(), "https");
    assert_eq!(parsed.host_str(), Some("accounts.google.com"));
    assert_eq!(parsed.path(), "/o/oauth2/v2/auth");
    let pairs: std::collections::HashMap<String, String> =
        parsed.query_pairs().into_owned().collect();
    assert_eq!(
        pairs.get("scope").map(String::as_str),
        Some("https://www.googleapis.com/auth/gmail.readonly")
    );
    assert_eq!(pairs.get("access_type").map(String::as_str), Some("offline"));
    assert_eq!(pairs.get("prompt").map(String::as_str), Some("consent"));
    assert_eq!(pairs.get("code_challenge_method").map(String::as_str), Some("S256"));
    assert_eq!(pairs.get("response_type").map(String::as_str), Some("code"));
    assert!(!pairs.contains_key("include_granted_scopes"));

    let novie = build_google_auth_url(
        "cid-novie.apps.googleusercontent.com",
        "https://noevia.example/api/mail/google/back",
        MailboxId::Novie,
        "state-2",
        &challenge,
    )
    .unwrap();
    let np: std::collections::HashMap<String, String> =
        url::Url::parse(&novie).unwrap().query_pairs().into_owned().collect();
    assert_eq!(
        np.get("scope").map(String::as_str),
        Some("https://www.googleapis.com/auth/gmail.modify")
    );
    assert!(!np.contains_key("include_granted_scopes"));
}

#[test]
fn socket_parser_rejects_extra_fields_duplicate_keys_and_unknown_words() {
    // Valid accounts line.
    let ok = br#"{"accounts":[{"id":"his","state":"connected","address":"a@example.test","since":"2026-12-30T18:00:00Z","lastRead":null,"endedAt":null,"reason":null,"rights":["read"],"client":"cid-1"}]}"#;
    assert_eq!(validate_accounts_json(ok).unwrap().len(), 1);

    // Extra field (e.g. refresh_token / client_secret) drops the whole answer.
    let extra = br#"{"accounts":[{"id":"his","state":"connected","address":"a@example.test","since":null,"lastRead":null,"endedAt":null,"reason":null,"rights":["read"],"client":"cid-1","refresh_token":"SECRET"}]}"#;
    assert_eq!(validate_accounts_json(extra).unwrap_err(), ServiceError::BadAnswer);

    let top_extra = br#"{"accounts":[],"extra":true}"#;
    assert_eq!(validate_accounts_json(top_extra).unwrap_err(), ServiceError::BadAnswer);

    // Unknown state / reason / right / id drops the whole answer.
    let bad_state = br#"{"accounts":[{"id":"his","state":"active","address":null,"since":null,"lastRead":null,"endedAt":null,"reason":null,"rights":[],"client":"cid"}]}"#;
    assert_eq!(validate_accounts_json(bad_state).unwrap_err(), ServiceError::BadAnswer);
    let bad_reason = br#"{"accounts":[{"id":"his","state":"ended","address":null,"since":null,"lastRead":null,"endedAt":null,"reason":"expired","rights":[],"client":"cid"}]}"#;
    assert_eq!(validate_accounts_json(bad_reason).unwrap_err(), ServiceError::BadAnswer);
    let bad_id = br#"{"accounts":[{"id":"other","state":"none","address":null,"since":null,"lastRead":null,"endedAt":null,"reason":null,"rights":[],"client":"cid"}]}"#;
    assert_eq!(validate_accounts_json(bad_id).unwrap_err(), ServiceError::BadAnswer);

    // Duplicate key in connect answer drops the whole answer.
    let dup = br#"{"result":"rights","result":"connected"}"#;
    assert_eq!(validate_connect_json(dup).unwrap_err(), ServiceError::BadAnswer);

    // Extra field in connect answer drops the whole answer.
    let extra_conn = br#"{"result":"connected","refresh_token":"SECRET"}"#;
    assert_eq!(validate_connect_json(extra_conn).unwrap_err(), ServiceError::BadAnswer);

    // Valid connect answers.
    assert_eq!(validate_connect_json(br#"{"result":"connected"}"#).unwrap(), ConnectOutcome::Connected);
    assert_eq!(
        validate_connect_json(br#"{"result":"other_account","address":"b@example.test"}"#).unwrap(),
        ConnectOutcome::OtherAccount { address: "b@example.test".into() }
    );
    assert_eq!(
        validate_connect_json(br#"{"result":"failed","code":"switched_off"}"#).unwrap(),
        ConnectOutcome::Failed { code: ConnectFailCode::SwitchedOff }
    );
    assert_eq!(
        validate_connect_json(br#"{"result":"failed","code":"brand_new_code"}"#).unwrap(),
        ConnectOutcome::Failed { code: ConnectFailCode::Unknown }
    );

    // Extra field in disconnect answer drops the whole answer.
    assert_eq!(
        validate_disconnect_json(br#"{"disconnected":true,"revokedAtGoogle":true,"extra":1}"#).unwrap_err(),
        ServiceError::BadAnswer
    );
    assert!(validate_disconnect_json(br#"{"disconnected":true,"revokedAtGoogle":false}"#).is_ok());
}

#[test]
fn callback_navigation_gate_allows_only_document_navigation() {
    let hdrs = |pairs: &[(&str, &str)]| {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(
                axum::http::header::HeaderName::from_bytes(k.as_bytes()).unwrap(),
                HeaderValue::from_str(v).unwrap(),
            );
        }
        h
    };
    assert!(callback_navigation_ok(&hdrs(&[
        ("sec-fetch-site", "cross-site"),
        ("sec-fetch-mode", "navigate"),
        ("sec-fetch-dest", "document"),
    ])));
    assert!(callback_navigation_ok(&hdrs(&[])));
    assert!(!callback_navigation_ok(&hdrs(&[
        ("sec-fetch-site", "cross-site"),
    ])));
    assert!(!callback_navigation_ok(&hdrs(&[
        ("sec-fetch-site", "cross-site"),
        ("sec-fetch-mode", "navigate"),
        ("sec-fetch-dest", "iframe"),
    ])));
    assert!(!callback_navigation_ok(&hdrs(&[
        ("sec-fetch-site", "cross-site"),
        ("sec-fetch-mode", "cors"),
        ("sec-fetch-dest", "empty"),
    ])));
    assert!(!callback_navigation_ok(&hdrs(&[
        ("sec-fetch-mode", "no-cors"),
        ("sec-fetch-dest", "image"),
    ])));
}

#[test]
fn public_origin_validation() {
    assert_eq!(
        validate_public_origin("https://noevia.example/"),
        Some("https://noevia.example".into())
    );
    assert_eq!(
        validate_public_origin("http://127.0.0.1:18021"),
        Some("http://127.0.0.1:18021".into())
    );
    assert!(validate_public_origin("http://noevia.example").is_none());
    assert!(validate_public_origin("https://noevia.example/sub").is_none());
    assert!(validate_public_origin("https://user@noevia.example").is_none());
}

#[test]
fn session_cookie_is_samesite_lax_for_oauth_return() {
    let cookies = server_account::util::session_cookies("tok", "csrf", true, true);
    for name in ["__Host-noevia_session=", "cowork_session="] {
        let Some(session) = cookies.iter().find(|c| c.starts_with(name)) else {
            assert!(false, "missing {name} cookie");
            return;
        };
        assert!(
            session.contains("SameSite=Lax"),
            "GET /api/mail/google/back requires SameSite=Lax: {session}"
        );
        assert!(!session.contains("SameSite=Strict"));
    }
}

#[test]
fn duplicate_keys_and_64kib_boundary_are_exact() {
    let dup_accts = br#"{"accounts":[],"accounts":[]}"#;
    assert_eq!(
        validate_accounts_json(dup_accts).unwrap_err(),
        ServiceError::BadAnswer
    );
    let dup_disc = br#"{"disconnected":false,"disconnected":true,"revokedAtGoogle":true}"#;
    assert_eq!(
        validate_disconnect_json(dup_disc).unwrap_err(),
        ServiceError::BadAnswer
    );

    let base = br#"{"accounts":[]}"#;
    let pad_ok = vec![b' '; socket::MAX_RESPONSE_BYTES - base.len()];
    let mut exact = pad_ok;
    exact.extend_from_slice(base);
    exact.push(b'\n');
    assert_eq!(exact.len(), socket::MAX_RESPONSE_BYTES + 1);
    assert!(validate_accounts_json(&exact).is_ok());

    let mut over = vec![b' '; socket::MAX_RESPONSE_BYTES - base.len() + 1];
    over.extend_from_slice(base);
    over.push(b'\n');
    assert_eq!(over.len(), socket::MAX_RESPONSE_BYTES + 2);
    assert_eq!(
        validate_accounts_json(&over).unwrap_err(),
        ServiceError::BadAnswer
    );
}
