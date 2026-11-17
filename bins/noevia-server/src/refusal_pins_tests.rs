//! The pins replayed over every recorded probe (crates/route-pins/fixtures/node-refusal-stubs.json): what the front
//! answers with the switch on is, byte for byte, what core's first refusing stub answered, and nothing else.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use super::*;
use route_pins::{normalised, reply_of, Recording, Refusal};
use std::collections::BTreeSet;

fn rec() -> Recording {
    route_pins::embedded().expect("the compiled-in recording parses")
}

fn usable(s: &route_pins::Stub) -> bool {
    s.error.is_none() && s.switched.is_empty() && s.env.is_empty()
}

/// Every recorded refusal that is the first in core's chain for its request, with whether its stub runs before
/// sign-in: the request Node would actually answer with it.
fn first_refusals(rec: &Recording) -> Vec<(&Refusal, bool)> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for s in rec.stubs.iter().filter(|s| s.error.is_none()) {
        for r in s.refusals.iter().filter(|r| r.error.is_none()) {
            if seen.insert((r.method.clone(), r.path.clone())) {
                out.push((r, usable(s) && !s.pathname_arg));
            }
        }
    }
    out
}

fn body_of(res: Response<Body>) -> Vec<u8> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    rt.block_on(async {
        axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec()
    })
}

#[test]
fn the_table_is_not_empty_and_pins_nothing_the_front_answers() {
    let rec = rec();
    let t = table();
    assert!(
        !t.is_empty(),
        "the recording holds refusals the front forwards"
    );
    for (r, _) in first_refusals(&rec) {
        if reply_for(&r.method, &r.path).is_some() {
            assert!(
                !owned_routes::answers(&r.method, &r.path),
                "{} {} is native and pinned",
                r.method,
                r.path
            );
        }
    }
}

/// The replay: every probe the pins answer gets the first stub's exact reply, and that stub runs before sign-in.
#[test]
fn every_pinned_probe_gets_node_s_first_refusal_byte_for_byte() {
    let rec = rec();
    let mut answered = 0usize;
    for (r, early) in first_refusals(&rec) {
        let Some(pin) = reply_for(&r.method, &r.path) else {
            continue;
        };
        answered += 1;
        assert!(
            early,
            "{} {} is pinned but its first refusal runs after sign-in or under a switch",
            r.method, r.path
        );
        assert_eq!(*pin, reply_of(r), "{} {}", r.method, r.path);
        let res = answer(&r.method, &r.path).expect("a pinned reply is sendable");
        assert_eq!(res.status().as_u16(), r.status, "{} {}", r.method, r.path);
        for (k, v) in &r.headers {
            assert_eq!(
                res.headers().get(k.as_str()).map(|x| x.to_str().unwrap()),
                Some(v.as_str()),
                "{} {} header {k}",
                r.method,
                r.path
            );
        }
        let want = r
            .body_text
            .clone()
            .map(String::into_bytes)
            .unwrap_or_else(|| reply_of(r).body);
        assert_eq!(body_of(res), want, "{} {}", r.method, r.path);
    }
    assert!(answered > 0, "no recorded probe was answered");
}

/// A pin nobody can reach means the route table moved under the recording (a new, more specific row now takes the
/// probe): the only accepted reason for an unreached pin is a probe of that key the front's matcher now resolves to
/// another pattern. Such a probe is then answered from that other pattern's pin only if it is the same reply.
#[test]
fn every_pin_is_reached_by_its_own_probes_unless_the_table_moved() {
    let rec = rec();
    let firsts = first_refusals(&rec);
    let mut reached = BTreeSet::new();
    let mut moved = BTreeSet::new();
    for (r, _) in &firsts {
        let Some(pattern) = r.pattern.as_deref() else {
            continue;
        };
        let key = (
            r.method.clone(),
            pattern.to_string(),
            r.path.len() > 1 && r.path.ends_with('/'),
        );
        if table().lookup(&key.0, &key.1, key.2).is_none() {
            continue;
        }
        match pattern_of(&r.path) {
            Some(p) if normalised(p) == normalised(pattern) => {
                if reply_for(&r.method, &r.path).is_some() || held(p) {
                    reached.insert(key);
                }
            }
            _ => {
                if let Some(pin) = reply_for(&r.method, &r.path) {
                    assert_eq!(
                        *pin,
                        reply_of(r),
                        "{} {} is answered from another pattern's pin",
                        r.method,
                        r.path
                    );
                }
                moved.insert(key);
            }
        }
    }
    for key in table().keys() {
        assert!(
            held(&key.1) || reached.contains(key) || moved.contains(key),
            "{key:?} is pinned but no recorded probe reaches it"
        );
    }
}

#[test]
fn late_and_switch_gated_stubs_are_never_answered() {
    let rec = rec();
    let mut late = 0usize;
    for s in &rec.stubs {
        if usable(s) && !s.pathname_arg {
            continue;
        }
        for r in s
            .refusals
            .iter()
            .chain(s.switched.iter().flat_map(|w| w.refusals.iter()))
        {
            late += 1;
            // Its key is a conflict in the early table; only a probe the matcher now sends to another pattern
            // (the route table moved under the recording) can be answered, and then from that pattern's pin.
            let moved = match (pattern_of(&r.path), r.pattern.as_deref()) {
                (Some(now), Some(then)) => normalised(now) != normalised(then),
                _ => true,
            };
            assert!(
                moved || reply_for(&r.method, &r.path).is_none(),
                "{} {} ({}) is answered although {} runs after sign-in or under a switch",
                r.method,
                r.path,
                r.pattern.as_deref().unwrap_or("-"),
                s.file
            );
        }
    }
    assert!(late > 0, "the recording holds late or switched stubs");
}

#[test]
fn diary_routes_are_held() {
    let rec = rec();
    for s in &rec.stubs {
        for r in &s.refusals {
            if r.pattern.as_deref().is_some_and(held) || HELD.iter().any(|h| r.path.starts_with(h))
            {
                assert!(
                    reply_for(&r.method, &r.path).is_none(),
                    "{} {}",
                    r.method,
                    r.path
                );
            }
        }
    }
    assert!(held("/api/diary/{*}"));
    assert!(held("/api/profile/diary-connectors"));
    assert!(!held("/api/auto-roles"));
}

#[test]
fn node_s_own_model_handlers_under_the_models_wildcard_are_never_pinned() {
    // sbstndalton/noevia#2929: both resolve to the `/api/models/{*}` row (one segment in the front's matcher), and
    // core's residual stub lets them through to Node's handlers while model writes are Node's. Before the fix the
    // `{*}` key was pinned from the recorder's two-segment probe, which the front's matcher does not even resolve
    // to that row: the pin applied only to paths nobody recorded.
    for (method, path) in [
        ("POST", "/api/models/pull"),
        ("GET", "/api/models/mtp-artifact"),
        ("HEAD", "/api/models/mtp-artifact"),
        ("POST", "/api/models/qa-seg"),
        ("GET", "/api/models/qa-seg/"),
    ] {
        assert_eq!(pattern_of(path), Some("/api/models/{*}"), "{path}");
        assert!(reply_for(method, path).is_none(), "{method} {path}");
        assert!(answer(method, path).is_none(), "{method} {path}");
    }
    assert_eq!(pattern_of("/api/models/qa-seg/qa-rest"), None);
    assert!(reply_for("POST", "/api/models/qa-seg/qa-rest").is_none());
}

#[test]
fn no_wildcard_pattern_is_ever_pinned() {
    // A `{*}`/`{*?}` row stands for paths the recorder never probed (#2929).
    for (_, pattern, _) in table().keys() {
        assert!(!pattern.contains("{*"), "{pattern}");
    }
    let rec = rec();
    for s in &rec.stubs {
        for r in s
            .refusals
            .iter()
            .chain(s.switched.iter().flat_map(|w| w.refusals.iter()))
        {
            if r.pattern.as_deref().is_some_and(|p| p.contains("{*")) {
                assert!(
                    reply_for(&r.method, &r.path).is_none(),
                    "{} {}",
                    r.method,
                    r.path
                );
            }
        }
    }
}

#[test]
fn unrouted_paths_and_the_bundle_are_never_pinned() {
    for (method, path) in [
        ("GET", "/"),
        ("GET", "/index.html"),
        ("GET", "/some/page"),
        ("POST", "/internal/chat/turn"),
        ("POST", "/internal/chat/cowork"),
    ] {
        assert!(answer(method, path).is_none(), "{method} {path}");
    }
}

#[test]
fn a_reply_carries_node_s_public_headers_and_the_api_marker_on_api_paths() {
    let pin = Reply {
        status: 503,
        headers: vec![
            ("cache-control".to_string(), "no-store".to_string()),
            ("content-type".to_string(), "application/json".to_string()),
        ],
        body: br#"{"error":"owned","code":"X_OWNED"}"#.to_vec(),
    };
    let res = response(&pin, "/api/x").unwrap();
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    let h = res.headers().clone();
    for (k, v) in [
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "same-origin"),
        ("x-frame-options", "DENY"),
        ("content-security-policy", reply::CSP),
        ("strict-transport-security", reply::HSTS),
        ("permissions-policy", reply::PERMISSIONS_POLICY),
        ("x-noevia-api", "1"),
        ("cache-control", "no-store"),
        ("content-type", "application/json"),
    ] {
        assert_eq!(h.get(k).map(|x| x.to_str().unwrap()), Some(v), "{k}");
    }
    assert_eq!(body_of(res), pin.body);
    // Node sets the marker on `/api/…` only (handleRequest: pathname.startsWith('/api/')).
    let page = response(&pin, "/api").unwrap();
    assert!(page.headers().get("x-noevia-api").is_none());
    assert!(response(&pin, "/settings")
        .unwrap()
        .headers()
        .get("x-noevia-api")
        .is_none());
}

#[test]
fn a_reply_http_cannot_carry_stays_node_s() {
    let ok = Reply {
        status: 405,
        headers: vec![("allow".to_string(), "GET".to_string())],
        body: Vec::new(),
    };
    assert!(response(&ok, "/api/x").is_some());
    for status in [0u16, 99, 100, 101, 1000] {
        let bad = Reply {
            status,
            ..ok.clone()
        };
        assert!(response(&bad, "/api/x").is_none(), "{status}");
    }
    let bad_name = Reply {
        headers: vec![("bad name".to_string(), "v".to_string())],
        ..ok.clone()
    };
    assert!(response(&bad_name, "/api/x").is_none());
    let bad_value = Reply {
        headers: vec![("x".to_string(), "a\nb".to_string())],
        ..ok
    };
    assert!(response(&bad_value, "/api/x").is_none());
}

/// The delete list with the pins on only ever improves on the one without: a stub the pins make dead had every
/// leak pinned, and it is never one that runs after sign-in or reads a switch.
#[test]
fn the_pins_only_shrink_what_the_front_leaks_to_node() {
    use route_pins::Verdict;
    let rec = rec();
    let without = route_pins::classify(&rec, &owned_routes::answers);
    let with = route_pins::classify(&rec, &answers_with_pins);
    assert_eq!(without.len(), with.len());
    let mut freed = 0usize;
    for ((a, b), s) in without.iter().zip(&with).zip(&rec.stubs) {
        assert_eq!(a.file, b.file);
        match (&a.verdict, &b.verdict) {
            (Verdict::Live { leaks: before }, Verdict::Live { leaks: after }) => {
                assert!(after.iter().all(|l| before.contains(l)), "{}", a.file);
            }
            (Verdict::Live { leaks }, other) => {
                freed += 1;
                assert!(
                    !s.pathname_arg,
                    "{} is freed although it runs after sign-in",
                    a.file
                );
                for (method, path) in leaks {
                    assert!(
                        reply_for(method, path).is_some(),
                        "{}: {method} {path} is no longer a leak but is not pinned",
                        a.file
                    );
                }
                assert!(
                    !matches!(other, Verdict::SwitchGated | Verdict::Unrecorded),
                    "{}",
                    a.file
                );
            }
            (before, after) => assert_eq!(before, after, "{}", a.file),
        }
    }
    // Printed for the deletion train's notes (cargo test -- --nocapture).
    println!("stubs freed by the pins: {freed}");
    let list = delete_list().unwrap();
    for s in &rec.stubs {
        assert!(list.contains(&format!("| `{}` |", s.file)), "{}", s.file);
    }
}

#[test]
fn the_pin_lines_are_unique_in_order_and_name_only_held_free_patterns() {
    let mut out = Vec::new();
    write(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert!(!lines.is_empty());
    let mut sorted = lines.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), lines.len(), "no line twice");
    // Key order (method, pattern, slash) is the BTreeMap's, so equal (method, pattern) lines are adjacent.
    for pair in lines.windows(2) {
        let key = |l: &str| l.splitn(3, ' ').take(2).collect::<Vec<_>>().join(" ");
        assert!(key(pair[0]) <= key(pair[1]), "{pair:?}");
    }
    for line in &lines {
        let mut words = line.splitn(3, ' ');
        let (method, pattern, rest) = (
            words.next().unwrap(),
            words.next().unwrap(),
            words.next().unwrap(),
        );
        assert!(route_pins::METHODS.contains(&method), "{line}");
        assert!(pattern.starts_with('/') && !held(pattern), "{line}");
        let status: u16 = rest.split(' ').next().unwrap().parse().unwrap();
        assert!((200..600).contains(&status), "{line}");
    }
}

#[test]
fn some_pinned_probe_gets_past_the_residual_fallback_to_the_forward() {
    let rec = rec();
    let (mut pinned, mut shadowed) = (0usize, 0usize);
    let mut reach: Vec<String> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for s in &rec.stubs {
        for r in &s.refusals {
            if !seen.insert((r.method.clone(), r.path.clone())) {
                continue;
            }
            if reply_for(&r.method, &r.path).is_none() {
                continue;
            }
            pinned += 1;
            if crate::residual_fallback::classify(&r.method, &r.path).is_some() {
                shadowed += 1;
            } else {
                reach.push(format!("{} {} [{}]", r.method, r.path, s.file));
            }
        }
    }
    println!(
        "MEASURE pinned probes {pinned}, answered first by the residual fallback {shadowed}, reaching the forward {}",
        reach.len()
    );
    for l in &reach {
        println!("MEASURE REACH {l}");
    }
    let mut lines = Vec::new();
    write(&mut lines).unwrap();
    println!(
        "MEASURE pin lines {}",
        String::from_utf8(lines).unwrap().lines().count()
    );
    assert!(!reach.is_empty());
}
