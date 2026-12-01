#![allow(clippy::unwrap_used)]
//! #2796: the Debug of `CodeEnv` never prints credentials in the engine address.
use engine_facts::code::CodeEnv;

#[test]
fn debug_strips_the_userinfo_of_the_engine_address_and_redacts_the_key() {
    let env = CodeEnv {
        engine_url: Some("http://qa-user:qa-secret@engine.test:8080/v1".to_owned()),
        engine_api_key: Some("qa-api-key".to_owned()),
        context_tokens: Some("4096".to_owned()),
    };
    let shown = format!("{env:?}");
    assert!(!shown.contains("qa-secret"), "{shown}");
    assert!(!shown.contains("qa-user"), "{shown}");
    assert!(!shown.contains("qa-api-key"), "{shown}");
    assert!(shown.contains("engine.test:8080/v1"), "{shown}");
    // An address with no userinfo, and none at all, print as they are.
    let plain = CodeEnv {
        engine_url: Some("http://engine.test/v1".to_owned()),
        ..CodeEnv::default()
    };
    assert!(format!("{plain:?}").contains("http://engine.test/v1"));
    assert!(format!("{:?}", CodeEnv::default()).contains("None"));
}
