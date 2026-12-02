#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
//! #2388: `applyToExisting` leaves the internal projects alone and does not count them.
use js_json::wtf16;
use server_routing_default::put::apply;
use server_routing_default::Routing;

fn project(id: &str, routing: Option<&str>) -> js_json::JValue {
    let routing = routing.map_or(String::new(), |r| format!(",\"routing\":\"{r}\""));
    wtf16::parse(&format!("{{\"id\":\"{id}\"{routing}}}")).unwrap()
}

#[test]
fn apply_to_existing_skips_the_internal_projects() {
    let mut list = vec![
        project("cowork-diary-extras", Some("manual")),
        project("cowork-chat-context-x1", Some("manual")),
        project("specialist-ab", None),
        project("proj-1", Some("manual")),
        project("proj-2", Some("auto")),
    ];
    assert_eq!(
        apply(&mut list, Routing::Auto, 7),
        Ok(1),
        "only proj-1 is counted"
    );
    let routing = |i: usize| list[i].get("routing").as_str().map(str::to_string);
    assert_eq!(
        routing(0).as_deref(),
        Some("manual"),
        "the Diary extras project stays manual"
    );
    assert_eq!(routing(1).as_deref(), Some("manual"));
    assert_eq!(
        routing(2),
        None,
        "an untouched backing project gains no routing"
    );
    assert_eq!(routing(3).as_deref(), Some("auto"));
    assert_eq!(list[0].get("updatedAt"), &js_json::JValue::Undefined);
    assert_eq!(list[3].get("updatedAt"), &js_json::JValue::Num(7.0));
}
