//! JSON with JavaScript's semantics, for Rust ports of Node route handlers (full-Rust migration
//! M3): what `JSON.parse` gives a handler, what `JSON.stringify` sends back, and the coercions
//! handlers apply to body fields (`String(v)`, `!!v`, `typeof`).
//!
//! - [`parse`] orders object keys as JS does: array-index keys first, ascending (#1404), the rest in
//!   insertion order (a later duplicate replaces the value in the first one's place, as
//!   `JSON.parse` does), and every number as an `f64`. Stricter than
//!   `JSON.parse`, as refusals: strings with lone surrogate escapes, numbers outside the `f64`
//!   range (JS: `Infinity`), and nesting deeper than serde_json's 128 levels.
//! - [`stringify`] is `JSON.stringify(value)` byte for byte, `undefined` included (dropped in
//!   objects, `null` in arrays, nothing at the top).
//! - [`to_js_string`] is `String(value)`.
//! - [`wtf16`]: the lossless variants for data Node wrote: lone surrogates kept, JS key order.

use serde::de::{DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};

pub mod raw;
pub mod wtf16;
use std::fmt;

/// A JavaScript value that came out of `JSON.parse`, or one a handler builds to send.
#[derive(Debug, Clone, PartialEq)]
pub enum JValue {
    /// `undefined`: a missing property, or a field a handler leaves out.
    Undefined,
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<JValue>),
    /// Keys in insertion order.
    Obj(Vec<(String, JValue)>),
}

static UNDEFINED: JValue = JValue::Undefined;

impl JValue {
    /// `value[key]` for a plain-data object; `undefined` for anything else or a missing key.
    /// (Arrays and strings have `length`; nothing here reads it.)
    pub fn get(&self, key: &str) -> &JValue {
        match self {
            JValue::Obj(items) => items
                .iter()
                .find(|(k, _)| k == key)
                .map_or(&UNDEFINED, |(_, v)| v),
            _ => &UNDEFINED,
        }
    }

    /// `value?.[key]`: the same as [`JValue::get`] (reading a property of `null`/`undefined`
    /// throws in JS; callers that need that check use [`JValue::is_nullish`] first).
    pub fn opt(&self, key: &str) -> &JValue {
        self.get(key)
    }

    pub fn is_nullish(&self) -> bool {
        matches!(self, JValue::Undefined | JValue::Null)
    }

    /// `typeof value === 'string'`.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            JValue::Str(s) => Some(s),
            _ => None,
        }
    }

    /// `typeof value === 'number'`.
    pub fn as_num(&self) -> Option<f64> {
        match self {
            JValue::Num(n) => Some(*n),
            _ => None,
        }
    }

    /// `typeof value === 'boolean'`.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            JValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// A non-null, non-array object (http.cjs `isJsonObject`).
    pub fn is_object(&self) -> bool {
        matches!(self, JValue::Obj(_))
    }

    /// `!!value`.
    pub fn truthy(&self) -> bool {
        match self {
            JValue::Undefined | JValue::Null => false,
            JValue::Bool(b) => *b,
            JValue::Num(n) => *n != 0.0 && !n.is_nan(),
            JValue::Str(s) => !s.is_empty(),
            JValue::Arr(_) | JValue::Obj(_) => true,
        }
    }

    /// `typeof value`.
    pub fn type_of(&self) -> &'static str {
        match self {
            JValue::Undefined => "undefined",
            JValue::Null | JValue::Arr(_) | JValue::Obj(_) => "object",
            JValue::Bool(_) => "boolean",
            JValue::Num(_) => "number",
            JValue::Str(_) => "string",
        }
    }

    /// An object from `(key, value)` pairs, in order.
    pub fn obj<K: Into<String>>(pairs: impl IntoIterator<Item = (K, JValue)>) -> JValue {
        JValue::Obj(pairs.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }
}

impl From<&str> for JValue {
    fn from(s: &str) -> Self {
        JValue::Str(s.to_string())
    }
}
impl From<String> for JValue {
    fn from(s: String) -> Self {
        JValue::Str(s)
    }
}
impl From<bool> for JValue {
    fn from(b: bool) -> Self {
        JValue::Bool(b)
    }
}
impl From<i64> for JValue {
    fn from(n: i64) -> Self {
        JValue::Num(n as f64)
    }
}
impl From<u32> for JValue {
    fn from(n: u32) -> Self {
        JValue::Num(f64::from(n))
    }
}
impl From<f64> for JValue {
    fn from(n: f64) -> Self {
        JValue::Num(n)
    }
}
impl<T: Into<JValue>> From<Option<T>> for JValue {
    /// `None` is `null` (what better-sqlite3 gives for SQL NULL).
    fn from(v: Option<T>) -> Self {
        v.map_or(JValue::Null, Into::into)
    }
}
impl From<Vec<JValue>> for JValue {
    fn from(v: Vec<JValue>) -> Self {
        JValue::Arr(v)
    }
}

/// Why [`parse`] refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError;

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid JSON")
    }
}

impl std::error::Error for ParseError {}

struct Seed;

impl<'de> DeserializeSeed<'de> for Seed {
    type Value = JValue;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<JValue, D::Error> {
        d.deserialize_any(Seed)
    }
}

impl<'de> Visitor<'de> for Seed {
    type Value = JValue;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON")
    }
    fn visit_unit<E>(self) -> Result<JValue, E> {
        Ok(JValue::Null)
    }
    fn visit_bool<E>(self, v: bool) -> Result<JValue, E> {
        Ok(JValue::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<JValue, E> {
        Ok(JValue::Num(v as f64))
    }
    fn visit_u64<E>(self, v: u64) -> Result<JValue, E> {
        Ok(JValue::Num(v as f64))
    }
    fn visit_f64<E>(self, v: f64) -> Result<JValue, E> {
        Ok(JValue::Num(v))
    }
    fn visit_str<E>(self, v: &str) -> Result<JValue, E> {
        Ok(JValue::Str(v.to_string()))
    }
    fn visit_string<E>(self, v: String) -> Result<JValue, E> {
        Ok(JValue::Str(v))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<JValue, A::Error> {
        let mut out = Vec::new();
        while let Some(v) = seq.next_element_seed(Seed)? {
            out.push(v);
        }
        Ok(JValue::Arr(out))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<JValue, A::Error> {
        const SMALL_MAP_LIMIT: usize = 16;
        let mut out: Vec<(String, JValue)> = Vec::new();
        // Linear scan up to 16 keys (zero HashMap alloc, zero key clone, zero SipHash).
        // Lazily promote to HashMap at key #17 so large objects stay O(K).
        let mut index: Option<std::collections::HashMap<String, usize>> = None;
        while let Some(k) = map.next_key::<String>()? {
            let v = map.next_value_seed(Seed)?;
            // JSON.parse: a repeated key keeps its first position and takes the last value.
            if let Some(map_idx) = index.as_mut() {
                if let Some(slot) = map_idx.get(&k).and_then(|&i| out.get_mut(i)) {
                    slot.1 = v;
                } else {
                    map_idx.insert(k.clone(), out.len());
                    out.push((k, v));
                }
            } else if let Some(slot) = out.iter_mut().find(|(ek, _)| ek == &k) {
                slot.1 = v;
            } else {
                if out.len() >= SMALL_MAP_LIMIT {
                    let mut map_idx =
                        std::collections::HashMap::with_capacity(out.len().saturating_add(16));
                    for (i, (ek, _)) in out.iter().enumerate() {
                        map_idx.insert(ek.clone(), i);
                    }
                    map_idx.insert(k.clone(), out.len());
                    index = Some(map_idx);
                }
                out.push((k, v));
            }
        }
        // JS property order: array-index keys first, ascending, then the rest as they came (#1404).
        wtf16::order_keys(&mut out);
        Ok(JValue::Obj(out))
    }
}

/// `JSON.parse(text)`.
pub fn parse(text: &str) -> Result<JValue, ParseError> {
    let mut de = serde_json::Deserializer::from_str(text);
    let v = Seed.deserialize(&mut de).map_err(|_| ParseError)?;
    de.end().map_err(|_| ParseError)?;
    Ok(v)
}

/// `Number.prototype.toString()` (ECMAScript Number::toString), with V8's digits: the shortest
/// that read back as `x`, and of two such equally near `x` the even one (ryu-js). Every caller
/// reproduces a JavaScript `String(n)`, template literal or `JSON.stringify`.
pub fn number_to_string(x: f64) -> String {
    if x == 0.0 {
        // -0 too: `String(-0)` is "0".
        return "0".to_owned();
    }
    ryu_js::Buffer::new().format(x).to_owned()
}

/// JSON.stringify's string quoting.
pub fn quote(s: &str, out: &mut String) {
    quote_in(s, out, false);
}

/// Bytes needing escaping in strict JSON strings (`< 0x20`, `"`, `\`).
const NEEDS_ESCAPE_STRICT: [bool; 256] = [
    true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true,
    true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true,
    false, false, true, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, true, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
];

/// Bytes needing inspection in lossless JSON strings (`NEEDS_ESCAPE_STRICT` plus UTF-8 lead `0xF4`
/// for `U+10F800..=U+10FFFF` mapped lone surrogates).
const NEEDS_ESCAPE_LOSSLESS: [bool; 256] = [
    true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true,
    true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true,
    false, false, true, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, true, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, false,
    false, false, false, false, true, false, false, false, false, false, false, false, false, false, false, false,
];

const HEX_LOWER: [u8; 16] = *b"0123456789abcdef";

#[inline]
fn push_u_escape(out: &mut String, unit: u16) {
    let hex = |n: u16| HEX_LOWER.get(usize::from(n & 0x0f)).copied().unwrap_or(b'0');
    let buf = [
        b'\\',
        b'u',
        hex(unit >> 12),
        hex(unit >> 8),
        hex(unit >> 4),
        hex(unit),
    ];
    if let Ok(s) = std::str::from_utf8(&buf) {
        out.push_str(s);
    }
}

/// [`quote`]; `lossless`: a [`wtf16`] lone surrogate is written as JSON.stringify writes one.
fn quote_in(s: &str, out: &mut String, lossless: bool) {
    let table = if lossless {
        &NEEDS_ESCAPE_LOSSLESS
    } else {
        &NEEDS_ESCAPE_STRICT
    };
    let bytes = s.as_bytes();
    out.push('"');
    let mut start = 0usize;
    let mut i = 0usize;
    while let Some(&b) = bytes.get(i) {
        if !table.get(usize::from(b)).copied().unwrap_or(false) {
            i += 1;
            continue;
        }
        if lossless && b == 0xF4 {
            let b1 = bytes.get(i + 1).copied().unwrap_or(0);
            let b2 = bytes.get(i + 2).copied().unwrap_or(0);
            if b1 >= 0x8F && (b1 > 0x8F || b2 >= 0xA0) {
                if i > start {
                    if let Some(chunk) = s.get(start..i) {
                        out.push_str(chunk);
                    }
                }
                if let Some(unit) = s
                    .get(i..)
                    .and_then(|tail| tail.chars().next())
                    .and_then(wtf16::lone_unit)
                {
                    push_u_escape(out, unit);
                }
                i += 4;
                start = i;
                continue;
            }
            // Valid 4-byte UTF-8 below U+10F800: keep inside the contiguous unescaped span.
            i += 4;
            continue;
        }
        if i > start {
            if let Some(chunk) = s.get(start..i) {
                out.push_str(chunk);
            }
        }
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x08 => out.push_str("\\b"),
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            0x0C => out.push_str("\\f"),
            b'\r' => out.push_str("\\r"),
            _ => push_u_escape(out, u16::from(b)),
        }
        i += 1;
        start = i;
    }
    if start < bytes.len() {
        if let Some(chunk) = s.get(start..) {
            out.push_str(chunk);
        }
    }
    out.push('"');
}

#[inline]
fn push_num(n: f64, out: &mut String, buf: &mut ryu_js::Buffer) {
    if !n.is_finite() {
        out.push_str("null");
    } else if n == 0.0 {
        // -0 too: `JSON.stringify(-0)` is "0".
        out.push('0');
    } else {
        out.push_str(buf.format(n));
    }
}

fn emit(v: &JValue, out: &mut String, lossless: bool) {
    let mut num_buf = ryu_js::Buffer::new();
    // Fast path for primitives: avoids allocating the traversal stack.
    match v {
        JValue::Undefined | JValue::Null => {
            out.push_str("null");
            return;
        }
        JValue::Bool(b) => {
            out.push_str(if *b { "true" } else { "false" });
            return;
        }
        JValue::Num(n) => {
            push_num(*n, out, &mut num_buf);
            return;
        }
        JValue::Str(s) => {
            quote_in(s, out, lossless);
            return;
        }
        JValue::Arr(_) | JValue::Obj(_) => {}
    }

    enum Frame<'a> {
        Arr {
            items: &'a [JValue],
            next: usize,
        },
        Obj {
            items: &'a [(String, JValue)],
            next: usize,
            wrote_any: bool,
        },
    }

    let mut stack: Vec<Frame<'_>> = Vec::new();
    let mut cur = v;
    loop {
        match cur {
            JValue::Undefined | JValue::Null => out.push_str("null"),
            JValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            JValue::Num(n) => push_num(*n, out, &mut num_buf),
            JValue::Str(s) => quote_in(s, out, lossless),
            JValue::Arr(items) => {
                out.push('[');
                stack.push(Frame::Arr { items, next: 0 });
            }
            JValue::Obj(items) => {
                out.push('{');
                stack.push(Frame::Obj {
                    items,
                    next: 0,
                    wrote_any: false,
                });
            }
        }

        loop {
            let Some(frame) = stack.last_mut() else {
                return;
            };
            match frame {
                Frame::Arr { items, next } => {
                    if let Some(child) = items.get(*next) {
                        if *next > 0 {
                            out.push(',');
                        }
                        *next += 1;
                        cur = child;
                        break;
                    }
                    out.push(']');
                    stack.pop();
                }
                Frame::Obj {
                    items,
                    next,
                    wrote_any,
                } => {
                    let mut found = None;
                    while let Some((k, child)) = items.get(*next) {
                        *next += 1;
                        if !matches!(child, JValue::Undefined) {
                            found = Some((k, child));
                            break;
                        }
                    }
                    if let Some((k, child)) = found {
                        if *wrote_any {
                            out.push(',');
                        }
                        *wrote_any = true;
                        quote_in(k, out, lossless);
                        out.push(':');
                        cur = child;
                        break;
                    }
                    out.push('}');
                    stack.pop();
                }
            }
        }
    }
}

/// `JSON.stringify(value)`; `None` for `undefined` (JS returns `undefined`).
pub fn stringify(v: &JValue) -> Option<String> {
    if matches!(v, JValue::Undefined) {
        return None;
    }
    let mut out = String::new();
    emit(v, &mut out, false);
    Some(out)
}

/// `JSON.stringify(value, null, 2)`, the bytes core `workspace.cjs` `atomicJson` writes; `None`
/// for `undefined`. Empty arrays and objects (also objects whose every value is `undefined`) are
/// `[]` / `{}` on one line, as in JS.
pub fn stringify_pretty(v: &JValue) -> Option<String> {
    if matches!(v, JValue::Undefined) {
        return None;
    }
    let mut out = String::new();
    emit_pretty(v, &mut out, 0, false);
    Some(out)
}

fn newline(out: &mut String, depth: usize) {
    out.push('\n');
    for _ in 0..depth {
        out.push_str("  ");
    }
}

fn emit_pretty(v: &JValue, out: &mut String, depth: usize, lossless: bool) {
    match v {
        JValue::Arr(items) if !items.is_empty() => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline(out, depth + 1);
                emit_pretty(item, out, depth + 1, lossless);
            }
            newline(out, depth);
            out.push(']');
        }
        JValue::Obj(items) if items.iter().any(|(_, x)| !matches!(x, JValue::Undefined)) => {
            out.push('{');
            let mut first = true;
            for (k, item) in items {
                if matches!(item, JValue::Undefined) {
                    continue;
                }
                if !first {
                    out.push(',');
                }
                first = false;
                newline(out, depth + 1);
                quote_in(k, out, lossless);
                out.push_str(": ");
                emit_pretty(item, out, depth + 1, lossless);
            }
            newline(out, depth);
            out.push('}');
        }
        JValue::Obj(_) => out.push_str("{}"),
        other => emit(other, out, lossless),
    }
}

/// `String(value)` throws a TypeError for an object with an own `toString` (not callable in
/// JSON data), and V8 gives up on arrays nested thousands deep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoerceError;

/// `String(value)`.
pub fn to_js_string(v: &JValue) -> Result<String, CoerceError> {
    coerce(v)
}

fn coerce(v: &JValue) -> Result<String, CoerceError> {
    enum Step<'a> {
        Val(&'a JValue, usize),
        Comma,
    }
    let mut out = String::new();
    let mut stack = vec![Step::Val(v, 0)];
    while let Some(step) = stack.pop() {
        match step {
            Step::Comma => out.push(','),
            Step::Val(cur, depth) => {
                if depth > 1000 {
                    return Err(CoerceError);
                }
                match cur {
                    JValue::Undefined => out.push_str("undefined"),
                    JValue::Null => out.push_str("null"),
                    JValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
                    JValue::Num(n) => out.push_str(&number_to_string(*n)),
                    JValue::Str(s) => out.push_str(s),
                    JValue::Obj(items) => {
                        // ToPrimitive (hint string) tries an own toString first. A JSON value is
                        // never callable, so an own toString is skipped, and then valueOf
                        // (inherited, returning the object) leaves no primitive: TypeError. An own
                        // valueOf alone is skipped too, and the inherited Object.prototype.toString
                        // answers "[object Object]" (#1405).
                        if items.iter().any(|(k, _)| k == "toString") {
                            return Err(CoerceError);
                        }
                        out.push_str("[object Object]");
                    }
                    JValue::Arr(items) => {
                        for (i, item) in items.iter().enumerate().rev() {
                            if !item.is_nullish() {
                                stack.push(Step::Val(item, depth + 1));
                            }
                            if i > 0 {
                                stack.push(Step::Comma);
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(out)
}

/// The number of UTF-16 code units in `s` (JS `s.length`).
pub fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// `s.slice(0, n)` by UTF-16 code units; a surrogate pair cut in half keeps the lone high
/// surrogate in JS, which this port drops instead (it cannot be held in a Rust `String`; the
/// JS value would not survive a round trip through UTF-8 storage either).
pub fn js_slice(s: &str, n: usize) -> String {
    let mut out = String::new();
    let mut units = 0;
    for ch in s.chars() {
        let w = ch.len_utf16();
        if units + w > n {
            break;
        }
        units += w;
        out.push(ch);
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    /// Node's own output (tests/fixtures/stringify-pretty.v1.json, written by node from the inputs).
    #[test]
    fn stringify_pretty_is_nodes_atomic_json() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/stringify-pretty.v1.json"))
                .unwrap();
        let cases = fixture["cases"].as_array().unwrap();
        assert!(cases.len() >= 6);
        for case in cases {
            let input = case["input"].as_str().unwrap();
            let v = parse(input).unwrap();
            assert_eq!(
                stringify_pretty(&v).unwrap(),
                case["pretty"].as_str().unwrap(),
                "{input}"
            );
        }
        assert_eq!(stringify_pretty(&JValue::Undefined), None);
        let all_undefined = JValue::obj([("a", JValue::Undefined)]);
        assert_eq!(stringify_pretty(&all_undefined).unwrap(), "{}");
        let arr = JValue::Arr(vec![
            JValue::Undefined,
            JValue::obj([("a", JValue::Undefined), ("b", JValue::Num(1.0))]),
        ]);
        assert_eq!(
            stringify_pretty(&arr).unwrap(),
            "[\n  null,\n  {\n    \"b\": 1\n  }\n]"
        );
    }

    #[test]
    fn parse_keeps_js_order_and_duplicates() {
        let v = parse(r#" {"b":1,"a":[true,null,"x"],"b":2} "#).unwrap();
        assert_eq!(stringify(&v).unwrap(), r#"{"b":2,"a":[true,null,"x"]}"#);
        assert_eq!(v.get("missing"), &JValue::Undefined);
        assert!(parse("").is_err());
        assert!(parse("{} x").is_err());
        assert!(parse("\u{feff}{}").is_err());
        assert_eq!(
            parse("12345678901234567890").unwrap(),
            JValue::Num(1.2345678901234567e19)
        );
        assert!(parse(r#""\ud800""#).is_err());
    }

    #[test]
    fn stringify_like_js() {
        let v = JValue::obj([
            ("a", JValue::Undefined),
            (
                "b",
                JValue::Arr(vec![
                    JValue::Undefined,
                    JValue::Num(f64::NAN),
                    JValue::Num(-0.0),
                ]),
            ),
            ("c", JValue::from("q\"\\\u{1}\u{2028}")),
            ("d", JValue::Num(1e21)),
            ("e", JValue::Num(0.1)),
        ]);
        assert_eq!(
            stringify(&v).unwrap(),
            "{\"b\":[null,null,0],\"c\":\"q\\\"\\\\\\u0001\u{2028}\",\"d\":1e+21,\"e\":0.1}"
        );
        assert_eq!(stringify(&JValue::Undefined), None);
    }

    #[test]
    fn string_coercion_like_js() {
        let s = |t: &str| to_js_string(&parse(t).unwrap()).unwrap();
        assert_eq!(s("null"), "null");
        assert_eq!(s("[1,[2,null],\"x\"]"), "1,2,,x");
        assert_eq!(s("{}"), "[object Object]");
        assert_eq!(s("1e21"), "1e+21");
        assert_eq!(s("true"), "true");
        assert!(to_js_string(&parse(r#"{"toString":1}"#).unwrap()).is_err());
        assert_eq!(to_js_string(&JValue::Undefined).unwrap(), "undefined");
        // An own valueOf alone: the inherited Object.prototype.toString answers (#1405).
        assert_eq!(s(r#"{"valueOf":1}"#), "[object Object]");
        assert_eq!(s(r#"{"valueOf":{}}"#), "[object Object]");
        assert_eq!(s(r#"[{"valueOf":null}]"#), "[object Object]");
        // An own toString (no JSON value is callable): TypeError, with or without valueOf.
        assert!(to_js_string(&parse(r#"{"toString":null}"#).unwrap()).is_err());
        assert!(to_js_string(&parse(r#"{"toString":1,"valueOf":2}"#).unwrap()).is_err());
        assert!(to_js_string(&parse(r#"[1,{"toString":"x"}]"#).unwrap()).is_err());
    }

    #[test]
    fn parse_orders_index_keys_first_like_js() {
        // Node: JSON.stringify(JSON.parse(text)) for the same text (#1404).
        let v =
            parse(r#"{"b":1,"2":1,"10":1,"1":1,"01":1,"4294967295":1,"4294967294":1}"#).unwrap();
        assert_eq!(
            stringify(&v).unwrap(),
            r#"{"1":1,"2":1,"10":1,"4294967294":1,"b":1,"01":1,"4294967295":1}"#
        );
        // A duplicate keeps the first position (after the index sort) and takes the last value.
        let v = parse(r#"{"x":1,"5":"a","3":"b","x":2,"5":"c"}"#).unwrap();
        assert_eq!(stringify(&v).unwrap(), r#"{"3":"b","5":"c","x":2}"#);
        // Nested objects are ordered at every level; arrays keep their order.
        let v = parse(r#"[{"z":0,"1":{"y":0,"0":0}}]"#).unwrap();
        assert_eq!(stringify(&v).unwrap(), r#"[{"1":{"0":0,"y":0},"z":0}]"#);
    }

    #[test]
    fn utf16_lengths() {
        assert_eq!(js_len("a😀"), 3);
        assert_eq!(js_slice("ab😀c", 3), "ab");
        assert_eq!(js_slice("ab😀c", 4), "ab😀");
    }

    #[test]
    fn to_js_string_enforces_depth_1000_cap() {
        let build = |depth: usize| {
            let mut v = JValue::Num(1.0);
            for _ in 0..depth {
                v = JValue::Arr(vec![v]);
            }
            v
        };
        let drop_iter = |v: JValue| {
            let mut stack = vec![v];
            while let Some(mut cur) = stack.pop() {
                if let JValue::Arr(items) = &mut cur {
                    for child in items.drain(..) {
                        if matches!(child, JValue::Arr(_) | JValue::Obj(_)) {
                            stack.push(child);
                        }
                    }
                }
            }
        };

        let at_cap = build(1000);
        assert_eq!(to_js_string(&at_cap).unwrap(), "1");
        drop_iter(at_cap);

        let over_cap = build(1001);
        assert_eq!(to_js_string(&over_cap), Err(CoerceError));
        drop_iter(over_cap);

        let well_over = build(1005);
        assert_eq!(to_js_string(&well_over), Err(CoerceError));
        drop_iter(well_over);
    }
}
