//! Strict JSON (0.2.2, bonuz review 28.11.2026): the same values as serde_json, but no key twice.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use btx_swap_core::json::{decide_json, parse};
use btx_swap_core::rescue::Rescue;
use btx_swap_core::Reject;
use serde_json::Value;

fn read(rel: &str) -> String {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(rel);
    std::fs::read_to_string(p).unwrap()
}

const FILES: [&str; 3] = [
    "tests/btxindex/vectors.json",
    "tests/lightwallet/p2mr_btxd_vectors.json",
    "tests/lightwallet/rescue_vectors.json",
];

fn every_value(v: &Value, out: &mut Vec<Value>) {
    out.push(v.clone());
    match v {
        Value::Array(a) => a.iter().for_each(|x| every_value(x, out)),
        Value::Object(o) => o.values().for_each(|x| every_value(x, out)),
        _ => {}
    }
}

#[test]
fn same_values_as_serde_json() {
    let mut texts: Vec<String> = vec![
        "0".into(),
        "-0".into(),
        "-1".into(),
        "1.5".into(),
        "1e400".into(),
        "-1e-400".into(),
        "18446744073709551615".into(),
        "18446744073709551616".into(),
        "-9223372036854775808".into(),
        "-9223372036854775809".into(),
        "763200.0".into(),
        "\"\\u00e9\\ud83d\\ude00\"".into(),
        "null".into(),
        "true".into(),
        "[]".into(),
        "{}".into(),
        " [1, {\"a\": [null]}] ".into(),
    ];
    for f in FILES {
        let text = read(f);
        let mut all = Vec::new();
        every_value(&serde_json::from_str(&text).unwrap(), &mut all);
        texts.extend(all.iter().map(Value::to_string));
        texts.push(text);
    }
    for t in &texts {
        assert_eq!(parse(t), serde_json::from_str::<Value>(t).ok(), "{t:.80}");
    }
    assert!(texts.len() > 1000, "{}", texts.len());
}

#[test]
fn refuses_what_serde_json_refuses() {
    for t in [
        "",
        "{",
        "[1,]",
        "{\"a\":1,}",
        "01",
        "NaN",
        "\"\\x\"",
        "{} {}",
        "1 2",
        "\"\u{0}\"",
    ] {
        assert_eq!(serde_json::from_str::<Value>(t).ok(), None, "{t}");
        assert_eq!(parse(t), None, "{t}");
    }
    // the same depth limit (serde_json's recursion limit), for arrays and objects
    let arrays = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
    let objects = |n: usize| format!("{}1{}", "{\"a\":".repeat(n), "}".repeat(n));
    let mut limit = None;
    for n in 100..140 {
        for t in [arrays(n), objects(n)] {
            let ok = serde_json::from_str::<Value>(&t).is_ok();
            assert_eq!(parse(&t).is_some(), ok, "depth {n}");
            if !ok && limit.is_none() {
                limit = Some(n);
            }
        }
    }
    assert!(limit.is_some(), "the limit lies in 100..140");
}

#[test]
fn a_key_twice_is_refused_at_any_depth() {
    for t in [
        r#"{"a":1,"a":1}"#,
        r#"{"a":1,"b":2,"a":3}"#,
        r#"{"x":{"a":1,"a":2}}"#,
        r#"[0,[{"a":{"b":1,"b":1}}]]"#,
        r#"{"a":1,"\u0061":2}"#,
        r#"{"":1,"":2}"#,
    ] {
        assert!(
            serde_json::from_str::<Value>(t).is_ok(),
            "serde_json keeps the last: {t}"
        );
        assert_eq!(parse(t), None, "{t}");
    }
    assert!(
        parse(r#"{"a":{"a":1},"b":[{"a":1},{"a":2}]}"#).is_some(),
        "same key in different objects"
    );
}

#[test]
fn rescue_file_with_a_key_twice_is_invalid() {
    let vec: Value = serde_json::from_str(&read("tests/lightwallet/rescue_vectors.json")).unwrap();
    for c in vec["valid"].as_array().unwrap() {
        let r = Rescue::load(&c["file"].to_string()).unwrap();
        let text = r.to_json();
        let bogus = "ab".repeat(32);
        for twice in [
            text.replacen('{', &format!("{{\"secret\":\"{bogus}\","), 1),
            text.replacen(
                "\"btc\":{",
                "\"btc\":{\"refund_key_ref\":\"wallet:other\",",
                1,
            ),
            text.replacen("\"btx\":{", "\"btx\":{\"claim_key_ref\":\"qid:other\",", 1),
            text.replacen('{', &format!("{{\"s\\u0065cret\":\"{bogus}\","), 1),
        ] {
            assert_ne!(twice, text);
            assert_eq!(Rescue::load(&twice).err(), Some(Reject("RESCUE_INVALID")));
            assert_eq!(
                r.confirm_written(&twice).err(),
                Some(Reject("RESCUE_MISMATCH"))
            );
        }
        // the read-back must be the core's own bytes, not just an equal file
        assert!(r.confirm_written(&text).is_ok());
        let spaced =
            serde_json::to_string_pretty(&serde_json::from_str::<Value>(&text).unwrap()).unwrap();
        assert!(Rescue::load(&spaced).is_ok());
        assert_eq!(
            r.confirm_written(&spaced).err(),
            Some(Reject("RESCUE_MISMATCH"))
        );
        assert_eq!(
            r.confirm_written(&format!("{text}\n")).err(),
            Some(Reject("RESCUE_MISMATCH"))
        );
    }
}

#[test]
fn decide_json_with_a_key_twice_is_refused() {
    let ok = r#"{"request":{"txid":"00","vout":0,"script_hex":"00","min_value":1,"min_depth":1},"answers":[],"quorum":2}"#;
    assert_ne!(decide_json(ok), r#"{"error":"INDEX_JSON"}"#);
    let twice = ok.replacen(r#""vout":0,"#, r#""vout":0,"vout":1,"#, 1);
    assert_eq!(decide_json(&twice), r#"{"error":"INDEX_JSON"}"#);
}
