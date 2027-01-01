//! Exhaustive parity & edge-case tests for `js-json` hot-path optimizations.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use js_json::{parse, stringify, stringify_pretty, wtf16, JValue};

#[test]
fn surrogates_and_reserved_f4_boundaries() {
    // Lone high and low surrogates round-trip in wtf16 and are refused in strict parse.
    for text in [
        r#""\uD800""#,
        r#""\uDC00""#,
        r#""\ud800\ud800""#,
        r#""\udc00\ud800""#,
        r#"{"\uD83D":"hi\uDE00"}"#,
    ] {
        assert!(parse(text).is_err(), "strict must reject {text}");
        let v = wtf16::parse(text).unwrap();
        assert_eq!(wtf16::stringify(&v).unwrap(), text.to_ascii_lowercase());
    }

    // Valid surrogate pair decodes to single scalar value on slow path.
    let pair = wtf16::parse(r#""\uD83D\uDE00""#).unwrap();
    assert_eq!(pair, JValue::Str("😀".into()));
    assert_eq!(wtf16::stringify(&pair).unwrap(), "\"😀\"");

    // Escaped backslash before \u stays literal, while triple backslash + \ud800 rewrites.
    let lit = wtf16::parse(r#""\\ud800""#).unwrap();
    assert_eq!(wtf16::stringify(&lit).unwrap(), r#""\\ud800""#);
    let esc = wtf16::parse(r#""\\\ud800""#).unwrap();
    assert_eq!(wtf16::stringify(&esc).unwrap(), r#""\\\ud800""#);

    // 0xF4 UTF-8 boundaries: U+100000 and U+10F7FF are valid; U+10F800 and U+10FFFF are refused.
    for ok_cp in ['\u{100000}', '\u{10F7FF}'] {
        let s = format!("\"{ok_cp}\"");
        assert_eq!(wtf16::parse(&s).unwrap(), JValue::Str(ok_cp.to_string()));
        assert_eq!(wtf16::stringify(&wtf16::parse(&s).unwrap()).unwrap(), s);
    }
    for bad_cp in ['\u{10F800}', '\u{10FFFF}'] {
        let s = format!("\"{bad_cp}\"");
        assert_eq!(wtf16::parse(&s), Err(wtf16::Refusal::Unsupported));
    }
    // Pair decoding to U+10F800 (0xDBFE 0xDC00).
    assert_eq!(
        wtf16::parse(r#""\uDBFE\uDC00""#),
        Err(wtf16::Refusal::Unsupported)
    );
}

#[test]
fn nesting_depth_and_overflow_numbers() {
    let depth_105 = format!("{}{}", "[".repeat(105), "]".repeat(105));
    assert!(wtf16::parse(&depth_105).is_ok());

    let depth_150 = format!("{}{}", "[".repeat(150), "]".repeat(150));
    assert_eq!(wtf16::parse(&depth_150), Err(wtf16::Refusal::Unsupported));

    let digits_310 = "9".repeat(310);
    assert_eq!(wtf16::parse(&digits_310), Err(wtf16::Refusal::Unsupported));
    assert_eq!(wtf16::parse("1e309"), Err(wtf16::Refusal::Unsupported));
    assert_eq!(wtf16::parse("-1e309"), Err(wtf16::Refusal::Unsupported));
    assert_eq!(wtf16::parse("1e308").unwrap(), JValue::Num(1e308));
}

#[test]
fn small_and_large_object_duplicate_keys_and_index_order() {
    // <= 16 keys with duplicates (never allocates HashMap).
    let mut pairs = Vec::new();
    for i in 0..15 {
        pairs.push(format!("\"k{i}\":{i}"));
    }
    pairs.push("\"k0\":999".into());
    pairs.push("\"2\":20".into());
    let small_json = format!("{{{}}}", pairs.join(","));
    let v_small = parse(&small_json).unwrap();
    assert_eq!(v_small.get("k0"), &JValue::Num(999.0));
    let JValue::Obj(items) = &v_small else {
        unreachable!("expected object");
    };
    assert_eq!(items.len(), 16);
    assert_eq!(items[0].0, "2");
    assert_eq!(items[1].0, "k0");
    assert_eq!(items[1].1, JValue::Num(999.0));

    // > 16 keys crossing promotion threshold with duplicates before and after #17.
    let mut big_pairs = Vec::new();
    for i in 0..30 {
        big_pairs.push(format!("\"k{i}\":{i}"));
    }
    big_pairs.push("\"k3\":333".into());
    big_pairs.push("\"k25\":2525".into());
    big_pairs.push("\"10\":10".into());
    big_pairs.push("\"2\":2".into());
    big_pairs.push("\"k0\":1000".into());
    let big_json = format!("{{{}}}", big_pairs.join(","));
    let v_big = wtf16::parse(&big_json).unwrap();
    let JValue::Obj(big_items) = &v_big else {
        unreachable!("expected object");
    };
    assert_eq!(big_items.len(), 32);
    assert_eq!(big_items[0].0, "2");
    assert_eq!(big_items[1].0, "10");
    assert_eq!(big_items[2].0, "k0");
    assert_eq!(big_items[2].1, JValue::Num(1000.0));
    assert_eq!(v_big.get("k3"), &JValue::Num(333.0));
    assert_eq!(v_big.get("k25"), &JValue::Num(2525.0));
}

#[test]
fn special_numbers_and_all_control_chars() {
    let nums = JValue::Arr(vec![
        JValue::Num(-0.0),
        JValue::Num(0.0),
        JValue::Num(f64::NAN),
        JValue::Num(f64::INFINITY),
        JValue::Num(f64::NEG_INFINITY),
        JValue::Num(1.5),
        JValue::Num(1e21),
    ]);
    assert_eq!(stringify(&nums).unwrap(), "[0,0,null,null,null,1.5,1e+21]");

    let mut ctrl = String::new();
    for b in 0u8..0x20 {
        ctrl.push(char::from(b));
    }
    ctrl.push('"');
    ctrl.push('\\');
    ctrl.push_str("plain-ascii-😀-\u{10F7FF}");
    let val = JValue::Str(ctrl.clone());
    let encoded = wtf16::stringify(&val).unwrap();
    assert!(encoded.contains("\\b\\t\\n\\u000b\\f\\r"));
    assert!(encoded.contains("\\u0000"));
    assert!(encoded.contains("\\u001f"));
    assert!(encoded.contains("\\\"\\\\"));
    assert_eq!(wtf16::parse(&encoded).unwrap(), val);
    assert_eq!(parse(&encoded).unwrap(), val);
    assert_eq!(
        stringify_pretty(&JValue::obj([("s", val.clone()), ("u", JValue::Undefined)])).unwrap(),
        format!("{{\n  \"s\": {encoded}\n}}")
    );

    // Malformed \u escapes remain Invalid (must not desync in_string);
    // reserved U+10F800 after malformed \u returns Unsupported.
    for bad in [
        "\"\\u\"",
        "\"\\u\\\"\"",
        "\"\\u12\"",
        "\"\\u\\ud800\"",
    ] {
        assert_eq!(wtf16::parse(bad), Err(wtf16::Refusal::Invalid), "{bad:?}");
    }
    assert_eq!(
        wtf16::parse("\"\\u\u{10F800}\""),
        Err(wtf16::Refusal::Unsupported)
    );
    // Empty containers and all-undefined objects through iterative emit.
    assert_eq!(stringify(&JValue::Arr(vec![])).unwrap(), "[]");
    assert_eq!(stringify(&JValue::Obj(vec![])).unwrap(), "{}");
    assert_eq!(
        stringify(&JValue::obj([("a", JValue::Undefined), ("b", JValue::Undefined)])).unwrap(),
        "{}"
    );
}
