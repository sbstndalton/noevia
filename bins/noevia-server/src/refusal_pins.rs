//! Core's early ownership refusals, answered by the front (pool item 8, council p32; research-2 item 4 of council
//! p30). Core's `handleRequestInner` runs about 40 `require('./rust-X.cjs').refuseOwned(req, res, …)` checks before
//! any of its own routes: each answers a fixed 503 (or 405) for a request the front owns. Today the front still
//! hands some of those requests to Node (a method the row does not list, a trailing slash, a row whose handler is a
//! refusal only), and Node answers the refusal. With `NOEVIA_RUST_REFUSAL_PINS=1` the front answers them itself with
//! the bytes Node wrote (crates/route-pins `PinTable::early` over the compiled-in recording), so Node never sees them
//! and those stubs become dead code a deletion train can remove (`route-pins` delete list).
//!
//! What a pinned reply is, from core main's index.cjs: `publicHeaders(res)` (the six security headers,
//! [`reply::security_headers`]) and, on `/api/` paths, `X-Noevia-API: 1` (set in `handleRequest` before
//! `handleRequestInner`), then the stub's own status, headers and body. Requests Node answers before the stubs are
//! never pinned: an unparseable target (the caller passes only a WHATWG pathname), the chat relay (its paths are
//! `/internal/…`, no routes.toml row), and the inference gate on non-GET Diary paths ([`HELD`]; every Diary route
//! is held anyway while the cloud move runs). The stubs core calls only after its sign-in check (`pathname_arg`)
//! are left out by `PinTable::early`: a signed-out caller gets Node's sign-in answer for those, not the refusal.
//! Nor is any wildcard row (`{*}`, `{*?}`): a stub's `owned()` reads the concrete path and can let an exact path
//! through to a Node handler that routes.toml has no row for (sbstndalton/noevia#2929: `POST /api/models/pull`,
//! `GET /api/models/mtp-artifact`); `route-pins-recheck` lists core literals a remaining `{id}` pin would answer.
//!
//! The front's residual fallback (residual_fallback.rs) runs before the forward and owns its answers, so nothing it
//! answers is pinned ([`front_answers`]). With the compiled-in recording that leaves no pin at all: every refusal
//! the route table alone would still forward is one the residual fallback answers first. The switch then changes
//! nothing; the table refills only if a re-record finds a refusal the front neither routes nor answers.
//!
//! Inert: the switch is off unless set, and the table is built on first use only. The recording is core 6809eca6's;
//! a deployment whose core refuses differently must re-record before turning the switch on (route-pins-recheck
//! reports that as drift).

use crate::{owned_routes, reply, residual_fallback, routes};
use axum::body::Body;
use axum::http::{HeaderName, HeaderValue, Response, StatusCode};
use route_pins::{PinTable, Reply};
use std::sync::OnceLock;

/// The deployment switch: `1` turns the pins on; anything else (or unset) leaves every such request Node's.
pub const SWITCH: &str = "NOEVIA_RUST_REFUSAL_PINS";

/// Pattern prefixes never pinned: Node's inference gate answers non-GET Diary requests before any stub, and the
/// cloud move holds all Diary work (the same hold as tests/owned_routes_no_node.rs).
pub const HELD: &[&str] = &["/api/diary", "/api/profile/diary-connectors"];

/// Whether the front answers `method pathname` before its Node forward with every switch off: the route table
/// ([`owned_routes::answers`]) or the residual fallback, which lib.rs `handle` asks first and which owns those
/// answers (core's residual stub only says so: `RUST_RESIDUAL_FALLBACKS_OWNED`, never the front's reply).
pub fn front_answers(method: &str, pathname: &str) -> bool {
    owned_routes::answers(method, pathname)
        || residual_fallback::classify(method, pathname).is_some()
}

/// The pin table for this binary: the recording against the front's own answers with every switch off
/// ([`front_answers`]). A request the front answers natively under a switch never reaches the forward, so
/// the switches-off table is the widest one that can apply. An unreadable recording pins nothing.
pub fn table() -> &'static PinTable {
    static TABLE: OnceLock<PinTable> = OnceLock::new();
    TABLE.get_or_init(|| match route_pins::embedded() {
        Ok(rec) => PinTable::early(&rec, &front_answers),
        Err(_) => PinTable::default(),
    })
}

/// Whether a routes.toml pattern is held out of the pins.
pub fn held(pattern: &str) -> bool {
    HELD.iter().any(|h| pattern.starts_with(h))
}

/// The routes.toml pattern the front's matcher gives `pathname` (the catch-all bundle row is no pin).
pub fn pattern_of(pathname: &str) -> Option<&'static str> {
    routes::route_for(pathname)
        .filter(|r| !r.catch_all)
        .map(|r| r.path)
}

/// The pinned reply for `method pathname` (Node's WHATWG pathname, no query), if core would only refuse it.
pub fn reply_for(method: &str, pathname: &str) -> Option<&'static Reply> {
    reply_in(table(), method, pathname)
}

/// [`reply_for`] over a given table.
pub fn reply_in<'t>(table: &'t PinTable, method: &str, pathname: &str) -> Option<&'t Reply> {
    let pattern = pattern_of(pathname)?;
    if held(pattern) {
        return None;
    }
    table.answer(method, pattern, pathname)
}

/// The front's answer for a request it would otherwise forward to Node, when that answer is a pinned refusal.
pub fn answer(method: &str, pathname: &str) -> Option<Response<Body>> {
    response(reply_for(method, pathname)?, pathname)
}

/// `pin` as Node sends it on `pathname`. `None` when a recorded status or header is not one HTTP can carry (a
/// reply the front cannot reproduce exactly stays Node's).
pub fn response(pin: &Reply, pathname: &str) -> Option<Response<Body>> {
    let status = StatusCode::from_u16(pin.status)
        .ok()
        .filter(|s| !s.is_informational())?;
    let mut res = Response::new(Body::from(pin.body.clone()));
    *res.status_mut() = status;
    let h = res.headers_mut();
    reply::security_headers(h, pathname.starts_with("/api/"));
    for (name, value) in &pin.headers {
        let name = HeaderName::from_bytes(name.as_bytes()).ok()?;
        let value = HeaderValue::from_str(value).ok()?;
        h.insert(name, value);
    }
    Some(res)
}

/// The front with the switch on, as route-pins asks it: answered natively, or from the pin table. A request this
/// says yes to never reaches Node through the front.
pub fn answers_with_pins(method: &str, pathname: &str) -> bool {
    front_answers(method, pathname) || reply_for(method, pathname).is_some()
}

/// Core's refusal stubs judged against [`answers_with_pins`]: the delete list for a deployment that runs with
/// `NOEVIA_RUST_REFUSAL_PINS=1` (a stub that is dead only through the pins stays needed while the switch is off
/// anywhere). `None` when the compiled-in recording does not parse.
pub fn delete_list() -> Option<String> {
    let rec = route_pins::embedded().ok()?;
    let verdicts = route_pins::classify(&rec, &answers_with_pins);
    Some(route_pins::delete_list(&rec, &verdicts))
}

/// One line per pin, sorted: `METHOD pattern status` with ` (trailing slash)` for the slash probes. Held patterns
/// are left out: the front never answers them from the table.
pub fn write(writer: &mut impl std::io::Write) -> std::io::Result<()> {
    for (method, pattern, slash) in table().keys() {
        if held(pattern) {
            continue;
        }
        let Some(pin) = table().lookup(method, pattern, *slash) else {
            continue;
        };
        let tail = if *slash { " (trailing slash)" } else { "" };
        writeln!(writer, "{method} {pattern} {}{tail}", pin.status)?;
    }
    writer.flush()
}

#[cfg(test)]
#[path = "refusal_pins_tests.rs"]
mod tests;
