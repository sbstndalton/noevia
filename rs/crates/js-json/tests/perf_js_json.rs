//! Bit-exact parity & release benchmark for `js-json` hot-path optimizations.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use js_json::{parse, stringify, wtf16, JValue};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

// Inline baseline matching the pre-optimization `wtf16::parse` + `js_key_order` + `quote_in` + `emit`.
fn baseline_parse(text: &str) -> Result<JValue, js_json::ParseError> {
    struct BaseSeed;
    impl<'de> serde::de::DeserializeSeed<'de> for BaseSeed {
        type Value = JValue;
        fn deserialize<D: serde::de::Deserializer<'de>>(
            self,
            d: D,
        ) -> Result<JValue, D::Error> {
            d.deserialize_any(BaseSeed)
        }
    }
    impl<'de> serde::de::Visitor<'de> for BaseSeed {
        type Value = JValue;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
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
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<JValue, A::Error> {
            let mut out = Vec::new();
            while let Some(v) = seq.next_element_seed(BaseSeed)? {
                out.push(v);
            }
            Ok(JValue::Arr(out))
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<JValue, A::Error> {
            let mut out: Vec<(String, JValue)> = Vec::new();
            let mut index: HashMap<String, usize> = HashMap::new();
            while let Some(k) = map.next_key::<String>()? {
                let v = map.next_value_seed(BaseSeed)?;
                if let Some(slot) = index.get(&k).and_then(|&i| out.get_mut(i)) {
                    slot.1 = v;
                } else {
                    index.insert(k.clone(), out.len());
                    out.push((k, v));
                }
            }
            wtf16::order_keys(&mut out);
            Ok(JValue::Obj(out))
        }
    }
    let mut de = serde_json::Deserializer::from_str(text);
    let v = serde::de::DeserializeSeed::deserialize(BaseSeed, &mut de)
        .map_err(|_| js_json::ParseError)?;
    de.end().map_err(|_| js_json::ParseError)?;
    Ok(v)
}

fn baseline_wtf16_parse(text: &str) -> Result<JValue, wtf16::Refusal> {
    let mut out = String::with_capacity(text.len());
    let mut unsupported = false;
    let mut deep = false;
    let mut depth = 0usize;
    let mut in_string = false;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let w = c.len_utf8();
        if in_string {
            match c {
                '"' => {
                    in_string = false;
                    out.push(c);
                    rest = &rest[w..];
                }
                '\\' => {
                    let after = &rest[1..];
                    if let Some(e) = after.chars().next() {
                        out.push('\\');
                        out.push(e);
                        rest = &after[e.len_utf8()..];
                    } else {
                        out.push('\\');
                        rest = "";
                    }
                }
                _ => {
                    if u32::from(c) >= wtf16::LONE_BASE {
                        unsupported = true;
                    }
                    out.push(c);
                    rest = &rest[w..];
                }
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '[' | '{' => {
                depth += 1;
                if depth > 100 {
                    deep = true;
                }
            }
            ']' | '}' => depth = depth.saturating_sub(1),
            '-' | '0'..='9' => {
                let end = rest
                    .find(|x: char| {
                        !(x.is_ascii_digit() || matches!(x, '-' | '+' | '.' | 'e' | 'E'))
                    })
                    .unwrap_or(rest.len());
                let lexeme = &rest[..end];
                if lexeme.parse::<f64>().is_ok_and(f64::is_infinite) {
                    unsupported = true;
                }
                out.push_str(lexeme);
                rest = &rest[end..];
                continue;
            }
            _ => {}
        }
        out.push(c);
        rest = &rest[w..];
    }
    match baseline_parse(&out) {
        Ok(_) if unsupported => Err(wtf16::Refusal::Unsupported),
        Ok(mut v) => {
            let mut stack: Vec<&mut JValue> = vec![&mut v];
            while let Some(cur) = stack.pop() {
                match cur {
                    JValue::Obj(items) => {
                        wtf16::order_keys(items);
                        stack.extend(items.iter_mut().map(|(_, x)| x));
                    }
                    JValue::Arr(items) => stack.extend(items.iter_mut()),
                    _ => {}
                }
            }
            Ok(v)
        }
        Err(_) if unsupported || deep => Err(wtf16::Refusal::Unsupported),
        Err(_) => Err(wtf16::Refusal::Invalid),
    }
}

fn baseline_quote(s: &str, out: &mut String, lossless: bool) {
    out.push('"');
    for ch in s.chars() {
        if lossless {
            if let Some(unit) = wtf16::lone_unit(ch) {
                let _ = write!(out, "\\u{unit:04x}");
                continue;
            }
        }
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn baseline_emit(v: &JValue, out: &mut String, lossless: bool) {
    enum Item<'a> {
        Val(&'a JValue),
        Str(&'static str),
        Key(&'a str),
    }
    let mut stack = vec![Item::Val(v)];
    while let Some(item) = stack.pop() {
        match item {
            Item::Str(s) => out.push_str(s),
            Item::Key(k) => baseline_quote(k, out, lossless),
            Item::Val(val) => match val {
                JValue::Undefined | JValue::Null => out.push_str("null"),
                JValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
                JValue::Num(n) if n.is_finite() => out.push_str(&js_json::number_to_string(*n)),
                JValue::Num(_) => out.push_str("null"),
                JValue::Str(s) => baseline_quote(s, out, lossless),
                JValue::Arr(items) => {
                    out.push('[');
                    stack.push(Item::Str("]"));
                    for (i, child) in items.iter().enumerate().rev() {
                        stack.push(Item::Val(child));
                        if i > 0 {
                            stack.push(Item::Str(","));
                        }
                    }
                }
                JValue::Obj(items) => {
                    out.push('{');
                    stack.push(Item::Str("}"));
                    let mut remaining = items
                        .iter()
                        .filter(|(_, x)| !matches!(x, JValue::Undefined))
                        .count();
                    for (k, child) in items.iter().rev() {
                        if matches!(child, JValue::Undefined) {
                            continue;
                        }
                        remaining -= 1;
                        stack.push(Item::Val(child));
                        stack.push(Item::Str(":"));
                        stack.push(Item::Key(k));
                        if remaining > 0 {
                            stack.push(Item::Str(","));
                        }
                    }
                }
            },
        }
    }
}

fn baseline_stringify(v: &JValue, lossless: bool) -> String {
    let mut out = String::new();
    baseline_emit(v, &mut out, lossless);
    out
}

fn build_chat_json_2mib() -> String {
    let code_block = "fn solve(x: f64) -> f64 { let y = x * 1.6180339; y + 0.5 }\\n".repeat(120);
    let mut out = String::with_capacity(2_200_000);
    out.push_str(r#"{"id":"chat-bench","version":2,"messages":["#);
    for i in 0..220 {
        if i > 0 {
            out.push(',');
        }
        let role = if i % 2 == 0 { "user" } else { "assistant" };
        let _ = write!(
            out,
            r#"{{"id":"m-{i}","role":"{role}","ts":{},"score":{:.4},"ok":true,"meta":{{"tokens":{},"lat_ms":{:.2},"cached":{}}},"content":"Message {i} with Unicode 😀 café naïve and code:\\n{}"}}"#,
            1_700_000_000_000i64 + i * 1500,
            0.75 + (i as f64) * 0.001,
            256 + (i % 512),
            12.5 + (i % 40) as f64 * 0.75,
            i % 3 == 0,
            code_block
        );
    }
    out.push_str("]}");
    out
}

fn build_wide_object_10k() -> String {
    let mut out = String::with_capacity(180_000);
    out.push('{');
    for i in 0..10_000 {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(out, "\"field_{i}\":{i}");
    }
    out.push('}');
    out
}

fn median_of_3<F: FnMut() -> Duration>(mut f: F) -> Duration {
    let mut times = [f(), f(), f()];
    times.sort();
    times[1]
}

#[test]
fn bit_exact_parity_and_bench() {
    let chat = build_chat_json_2mib();
    let wide = build_wide_object_10k();

    // 1. Bit-exact parity checks.
    let v_base_chat = baseline_wtf16_parse(&chat).unwrap();
    let v_opt_chat = wtf16::parse(&chat).unwrap();
    assert_eq!(v_base_chat, v_opt_chat);
    assert_eq!(parse(&chat).unwrap(), v_opt_chat);
    assert_eq!(
        baseline_stringify(&v_base_chat, false),
        stringify(&v_opt_chat).unwrap()
    );
    assert_eq!(
        baseline_stringify(&v_base_chat, true),
        wtf16::stringify(&v_opt_chat).unwrap()
    );

    let v_base_wide = baseline_wtf16_parse(&wide).unwrap();
    let v_opt_wide = wtf16::parse(&wide).unwrap();
    assert_eq!(v_base_wide, v_opt_wide);
    assert_eq!(
        baseline_stringify(&v_base_wide, true),
        wtf16::stringify(&v_opt_wide).unwrap()
    );

    // 2. Release timings (3 repeats, median).
    let chat_mb = chat.len() as f64 / (1024.0 * 1024.0);
    let base_parse_t = median_of_3(|| {
        let t = Instant::now();
        let v = std::hint::black_box(baseline_wtf16_parse(std::hint::black_box(&chat)).unwrap());
        let d = t.elapsed();
        drop(v);
        d
    });
    let opt_parse_t = median_of_3(|| {
        let t = Instant::now();
        let v = std::hint::black_box(wtf16::parse(std::hint::black_box(&chat)).unwrap());
        let d = t.elapsed();
        drop(v);
        d
    });
    let base_str_t = median_of_3(|| {
        let t = Instant::now();
        let s = std::hint::black_box(baseline_stringify(std::hint::black_box(&v_base_chat), true));
        let d = t.elapsed();
        drop(s);
        d
    });
    let opt_str_t = median_of_3(|| {
        let t = Instant::now();
        let s = std::hint::black_box(wtf16::stringify(std::hint::black_box(&v_opt_chat)).unwrap());
        let d = t.elapsed();
        drop(s);
        d
    });
    let base_wide_t = median_of_3(|| {
        let t = Instant::now();
        let v = std::hint::black_box(baseline_wtf16_parse(std::hint::black_box(&wide)).unwrap());
        let d = t.elapsed();
        drop(v);
        d
    });
    let opt_wide_t = median_of_3(|| {
        let t = Instant::now();
        let v = std::hint::black_box(wtf16::parse(std::hint::black_box(&wide)).unwrap());
        let d = t.elapsed();
        drop(v);
        d
    });

    println!(
        "JS_JSON_BENCH chat_bytes={} ({:.2} MiB)",
        chat.len(),
        chat_mb
    );
    println!(
        "wtf16::parse(chat):     baseline={:.3}ms opt={:.3}ms speedup={:.2}x",
        base_parse_t.as_secs_f64() * 1e3,
        opt_parse_t.as_secs_f64() * 1e3,
        base_parse_t.as_secs_f64() / opt_parse_t.as_secs_f64()
    );
    println!(
        "wtf16::stringify(chat): baseline={:.3}ms opt={:.3}ms speedup={:.2}x",
        base_str_t.as_secs_f64() * 1e3,
        opt_str_t.as_secs_f64() * 1e3,
        base_str_t.as_secs_f64() / opt_str_t.as_secs_f64()
    );
    println!(
        "wtf16::parse(10k-keys): baseline={:.3}ms opt={:.3}ms speedup={:.2}x",
        base_wide_t.as_secs_f64() * 1e3,
        opt_wide_t.as_secs_f64() * 1e3,
        base_wide_t.as_secs_f64() / opt_wide_t.as_secs_f64()
    );
}
