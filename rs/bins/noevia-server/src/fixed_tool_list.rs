//! noevia A131: one tool list per chat, under `NOEVIA_STABLE_TOOL_SCHEMA`.
//!
//! The engine renders the whole `tools` list at the start of the prompt, so a list that changes from one turn to the
//! next makes it read the whole chat again. Two things changed it with no permission behind them: Automatic adding a
//! public box for one message's wording (web search, offline Wikipedia), and the NPU tool gate taking tools off a
//! message it judged not to need them. Here those tools stay **listed** and are **not runnable** on that turn
//! ([`Prepared::closed`]), so what can run is exactly what could run before.
//!
//! Nothing is remembered between turns. The list comes from this turn's own preparation, so a tool the person
//! switched off, a blocked one or a lost connection is gone at once, whatever it costs. A Diary or private turn is
//! left exactly as it is: what it takes off the list is taken off, never only refused.
use std::path::Path;

use chat_turn::prepared::Prepared;
use js_json::JValue;

use crate::npu_tool_gate::NpuToolGateOutcome;

/// What the turn's list held before anything narrowed it for this message.
pub(crate) struct Listed {
    tools: Vec<JValue>,
    routes: Vec<(String, String)>,
}

fn name_of(t: &JValue) -> Option<&str> {
    t.get("function").get("name").as_str()
}

/// Read before the NPU tool gate. `None` when this turn keeps no fixed list: the frame reserves nothing (the switch
/// is off, or preparation left it out), the engine cannot take a named tool choice, or the turn is private.
pub(crate) async fn listed(
    user_dir: Option<&Path>,
    frame: &JValue,
    p: &Prepared,
) -> Option<Listed> {
    let JValue::Arr(reserved) = frame.get("reserve").get("tools") else {
        return None;
    };
    if p.compact_only
        || p.stable_prefix_gated_off
        || !p.provider.local_engine
        || p.provider.capabilities.get("jsonSchemaParam") != &JValue::Bool(true)
        || crate::npu_tool_gate::is_private_turn(user_dir, frame, p).await
    {
        return None;
    }
    let mut tools = p.tools.clone();
    tools.extend(reserved.iter().cloned());
    let mut routes = p.routes.clone();
    if let JValue::Arr(pairs) = frame.get("reserve").get("routes") {
        for pair in pairs {
            let JValue::Arr(pair) = pair else { continue };
            if let [name, server] = pair.as_slice() {
                if let (Some(name), Some(server)) = (name.as_str(), server.as_str()) {
                    routes.push((name.to_owned(), server.to_owned()));
                }
            }
        }
    }
    Some(Listed { tools, routes })
}

/// Put back, as not runnable, every listed tool the turn does not offer. Call after everything that narrows, with what
/// the NPU gate did: a turn it locked local is private whatever this module read, so nothing comes back.
pub(crate) fn keep(p: &mut Prepared, listed: Option<Listed>, gated: &NpuToolGateOutcome) {
    let Some(listed) = listed else { return };
    if matches!(
        gated,
        NpuToolGateOutcome::Applied {
            local_only: true,
            ..
        }
    ) {
        return;
    }
    for tool in listed.tools {
        let Some(name) = name_of(&tool).map(str::to_owned) else {
            continue;
        };
        if p.tools.iter().any(|t| name_of(t) == Some(name.as_str())) {
            continue;
        }
        p.tools.push(tool);
        if let Some(route) = listed.routes.iter().find(|(n, _)| *n == name) {
            if !p.routes.iter().any(|(n, _)| *n == name) {
                p.routes.push(route.clone());
            }
        }
        p.closed.push(name);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    const OFF: NpuToolGateOutcome = NpuToolGateOutcome::FlagOff;

    fn tool(name: &str) -> JValue {
        js_json::parse(&format!(
            r#"{{"type":"function","function":{{"name":"{name}"}}}}"#
        ))
        .unwrap()
    }

    fn prepared(tools: &str, frame_extra: &str) -> (JValue, Prepared) {
        let frame = js_json::parse(&format!(
            r#"{{"type":"prepared","v":1,"startedAt":1,"model":"qa-model","effort":"default",
"provider":{{"id":"qa-provider","label":"QA","localEngine":true,"capabilities":{{"jsonSchemaParam":true}}}},
"upstreamUrl":"https://qa.example/v1/chat/completions","limitScope":"qa","messages":[],"tools":{tools},"routes":[],
"writes":[],"public":[],"automaticOnlyWrites":[],"managerEnabled":true,"modelLease":false,
"chat":{{"id":"qa-chat","grantScope":"chat","grantHolder":null,"recentWrites":[],
"title":{{"chatId":"qa-chat","firstMessage":"QA","enabled":false}}}},
"turn":{{"message":"hello","streamIdleMs":0}}{frame_extra}}}"#
        ))
        .unwrap();
        let p = Prepared::read(&frame).unwrap();
        (frame, p)
    }

    const CORE: &str = r#"[{"type":"function","function":{"name":"get_current_time"}}]"#;
    const WEB: &str = r#","reserve":{"tools":[{"type":"function","function":{"name":"web_search"}}],"routes":[["web_search","qa-web"]]}"#;

    #[test]
    fn a_reserved_tool_is_listed_and_closed() {
        let (_, mut p) = prepared(CORE, "");
        keep(
            &mut p,
            Some(Listed {
                tools: vec![tool("get_current_time"), tool("web_search")],
                routes: vec![("web_search".into(), "qa-web".into())],
            }),
            &OFF,
        );
        assert_eq!(
            p.tools.iter().filter_map(name_of).collect::<Vec<_>>(),
            ["get_current_time", "web_search"]
        );
        assert_eq!(p.closed, ["web_search"]);
        assert_eq!(p.routes, [("web_search".to_string(), "qa-web".to_string())]);
    }

    #[test]
    fn what_a_narrowing_took_off_comes_back_closed() {
        let (_, mut p) = prepared(CORE, "");
        let before = Some(Listed {
            tools: p.tools.clone(),
            routes: Vec::new(),
        });
        p.tools.clear();
        keep(&mut p, before, &OFF);
        assert_eq!(p.closed, ["get_current_time"]);
        assert_eq!(p.tools.len(), 1);
    }

    #[tokio::test]
    async fn no_reserve_no_fixed_list() {
        let (frame, p) = prepared(CORE, "");
        assert!(listed(None, &frame, &p).await.is_none());
    }

    #[tokio::test]
    async fn a_reserve_is_read_with_its_routes() {
        let (frame, mut p) = prepared(CORE, WEB);
        let l = listed(None, &frame, &p).await;
        keep(&mut p, l, &OFF);
        assert_eq!(p.closed, ["web_search"]);
        assert_eq!(p.routes, [("web_search".to_string(), "qa-web".to_string())]);
    }

    #[tokio::test]
    async fn a_diary_or_private_message_keeps_today_s_list() {
        for message in [
            "what did I write in my diary yesterday?",
            "keep this local only and offline only",
            "find the tax file in my Nextcloud",
        ] {
            let (frame, mut p) = prepared(CORE, WEB);
            p.message = message.to_string();
            let l = listed(None, &frame, &p).await;
            keep(&mut p, l, &OFF);
            assert_eq!(p.tools.len(), 1, "{message}");
            assert!(p.closed.is_empty(), "{message}");
        }
    }

    #[test]
    fn a_turn_the_gate_locked_local_gets_nothing_back() {
        let (_, mut p) = prepared(CORE, "");
        let before = Some(Listed {
            tools: vec![tool("get_current_time"), tool("web_search")],
            routes: Vec::new(),
        });
        let locked = NpuToolGateOutcome::Applied {
            reason: autorouter::npu_tool_gate::NpuToolGateReason::NoSelectedToolboxes,
            local_only: true,
            tools_remaining: 1,
        };
        keep(&mut p, before, &locked);
        assert_eq!(p.tools.len(), 1);
        assert!(p.closed.is_empty());
    }

    #[tokio::test]
    async fn an_engine_without_named_choice_keeps_today_s_list() {
        let (frame, mut p) = prepared(CORE, WEB);
        p.provider.capabilities = JValue::Null;
        assert!(listed(None, &frame, &p).await.is_none());
    }
}
