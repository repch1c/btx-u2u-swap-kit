//! The contract with the Python reference: both vector files must pass unchanged.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use btx_swap_core::{json, p2mr, quorum};
use serde_json::Value;

fn load(rel: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(rel);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn resolve(v: &Value, blobs: &Value) -> Value {
    match v {
        Value::String(s) if s.starts_with('@') => blobs[&s[1..]].clone(),
        Value::Array(a) => Value::Array(a.iter().map(|x| resolve(x, blobs)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| (k.clone(), resolve(x, blobs)))
                .collect(),
        ),
        other => other.clone(),
    }
}

#[test]
fn index_quorum_vectors() {
    let vec = load("tests/btxindex/vectors.json");
    let cases = vec["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 29);
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let case = resolve(case, &vec["blobs"]);
        let req = json::request(&case["request"]).unwrap();
        let answers: Vec<_> = case["answers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| json::answer(a).unwrap())
            .collect();
        let q = usize::try_from(case["quorum"].as_u64().unwrap()).unwrap();
        let expect = &case["expect"];
        match quorum::decide(&req, &answers, q) {
            Err(e) => assert_eq!(Some(e.0), expect["error"].as_str(), "{name}"),
            Ok(v) => {
                assert!(expect.get("error").is_none(), "{name}: expected an error");
                assert_eq!(Some(v.ok), expect["ok"].as_bool(), "{name}");
                assert_eq!(Some(v.code), expect["code"].as_str(), "{name}");
                if let Some(d) = expect.get("depth") {
                    assert_eq!(Some(v.depth), d.as_u64(), "{name}");
                }
            }
        }
    }
}

#[test]
fn p2mr_vectors_from_btxd() {
    let vec = load("tests/lightwallet/p2mr_btxd_vectors.json");
    assert_eq!(vec["chain"], "regtest");
    let hrp = vec["hrp"].as_str().unwrap();
    assert_eq!(Some(hrp), p2mr::hrp("regtest"));
    let cases = vec["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 42);
    let (mut made, mut refused, mut mldsa) = (0, 0, 0);
    for c in cases {
        let name = c["name"].as_str().unwrap();
        let h = |k: &str| hex::decode(c[k].as_str().unwrap()).unwrap();
        let got = p2mr::htlc(
            &h("hash"),
            &h("claim_pubkey"),
            c["refund_locktime"].as_u64().unwrap(),
            &h("refund_pubkey"),
        );
        if c.get("error").is_some() {
            assert!(got.is_err(), "{name}");
            refused += 1;
            continue;
        }
        let got = got.unwrap();
        assert_eq!(got.descriptor, c["descriptor"].as_str().unwrap(), "{name}");
        assert_eq!(
            hex::encode(&got.script_pubkey),
            c["script_pubkey"].as_str().unwrap(),
            "{name}"
        );
        assert_eq!(got.address(hrp), c["address"].as_str().unwrap(), "{name}");
        made += 1;
        // 0.2.4: the derivation stays, but a new lock with an ML-DSA key is refused.
        let fresh =
            p2mr::check_new_lock_keys(&h("claim_pubkey"), &h("refund_pubkey")).map_err(|r| r.0);
        match c.get("p2mr_htlc_error") {
            Some(e) => {
                assert_eq!(fresh, Err(e.as_str().unwrap()), "{name}");
                mldsa += 1;
            }
            None => assert_eq!(fresh, Ok(()), "{name}"),
        }
    }
    assert_eq!((made, refused, mldsa), (39, 3, 21));
}
