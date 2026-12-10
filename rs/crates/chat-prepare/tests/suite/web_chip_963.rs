//! noevia-rs#963: `web_egress_off`, the web egress boxes a turn's body rules out (for a turn core runs, whose
//! web calls the front refuses). The same chip rule as the native offer (#924): ON (or an older client's
//! `turnToolboxes` pick) rules out nothing; otherwise every web box goes but one the message `@` mentions.
use chat_prepare::offer::web_egress_off;
use js_json::JValue;

fn offers(id: &str, name: &str) -> bool {
    match id {
        "web-search" => ["tavily_search", "tavily_extract"].contains(&name),
        "web-crawl" => ["tavily_crawl", "tavily_map"].contains(&name),
        _ => false,
    }
}

fn picks(ids: &[&str]) -> JValue {
    JValue::Arr(ids.iter().map(|id| JValue::Str((*id).into())).collect())
}

#[test]
fn chip_off_rules_out_every_web_box() {
    let msg = "QA search the web for the latest news";
    assert_eq!(
        web_egress_off(Some(false), &JValue::Null, msg, &offers),
        ["web-search", "web-crawl"]
    );
    // An explicit OFF wins over an older client's pick.
    assert_eq!(
        web_egress_off(Some(false), &picks(&["web-search"]), msg, &offers),
        ["web-search", "web-crawl"]
    );
}

#[test]
fn chip_on_rules_out_nothing() {
    assert!(web_egress_off(Some(true), &JValue::Null, "QA", &offers).is_empty());
    assert!(web_egress_off(None, &picks(&["web-search"]), "QA", &offers).is_empty());
}

#[test]
fn a_missing_chip_without_the_pick_is_off() {
    assert_eq!(
        web_egress_off(None, &picks(&["web-crawl"]), "QA", &offers),
        ["web-search", "web-crawl"]
    );
    assert_eq!(
        web_egress_off(None, &JValue::Null, "QA", &offers),
        ["web-search", "web-crawl"]
    );
}

#[test]
fn an_at_mention_keeps_its_own_box() {
    assert_eq!(
        web_egress_off(
            Some(false),
            &JValue::Null,
            "QA @web-crawl the site",
            &offers
        ),
        ["web-search"]
    );
    assert_eq!(
        web_egress_off(Some(false), &JValue::Null, "QA @tavily_search now", &offers),
        ["web-crawl"]
    );
    // Not a mention: no space before the `@`.
    assert_eq!(
        web_egress_off(Some(false), &JValue::Null, "qa@web-search", &offers),
        ["web-search", "web-crawl"]
    );
}
