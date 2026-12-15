//! Since 0.2.5: BTX's ML-DSA-44 swap lock and the switch-off guard, against the shared vectors
//! (tests/lightwallet/mldsa_guard_vectors.json, made from the rule, not from this crate) and the
//! btxd-recorded P2MR vectors.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use btx_swap_core::cutoff::{self, ChainState, KeyProfile};
use btx_swap_core::p2mr;
use serde_json::Value;

fn load(rel: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(rel);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The vector's chain state through the crate API, for the states the API can express (numbers
/// or null in the three known fields). `None`: not expressible here (the JS vectors cover it).
fn state(c: &Value) -> Option<Result<Option<ChainState>, &'static str>> {
    match c {
        Value::Null => Some(Ok(None)),
        Value::Object(m) => {
            if m.keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "tip_height" | "mldsa_disable_height" | "margin_blocks"
                )
            }) {
                return None;
            }
            let tip = m.get("tip_height")?.as_u64()?;
            let d = match m.get("mldsa_disable_height")? {
                Value::Null => None,
                x => Some(x.as_u64()?),
            };
            let margin = match m.get("margin_blocks") {
                None => None,
                Some(x) => Some(x.as_u64()?),
            };
            Some(ChainState::new(tip, d, margin).map(Some).map_err(|r| r.0))
        }
        _ => None,
    }
}

fn verdict(r: Result<(), btx_swap_core::Reject>) -> &'static str {
    match r {
        Ok(()) => "OK",
        Err(e) => e.0,
    }
}

#[test]
fn guard_vectors() {
    let vec = load("tests/lightwallet/mldsa_guard_vectors.json");
    assert_eq!(
        vec["constants"]["relay_window_blocks"],
        cutoff::MLDSA_RELAY_WINDOW_BLOCKS
    );
    assert_eq!(
        vec["constants"]["default_margin_blocks"],
        cutoff::DEFAULT_MARGIN_BLOCKS
    );
    assert_eq!(
        vec["constants"]["max_margin_blocks"],
        cutoff::MAX_MARGIN_BLOCKS
    );
    assert_eq!(vec["constants"]["max_tip_height"], cutoff::MAX_TIP_HEIGHT);
    assert_eq!(
        vec["constants"]["max_disable_height"],
        cutoff::MAX_DISABLE_HEIGHT
    );

    let mut checked = 0;
    for c in vec["chain_states"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let Some(got) = state(&c["chain_state"]) else {
            continue;
        };
        match (&c["expect"], got) {
            (Value::String(e), Err(code)) => assert_eq!(e, code, "{name}"),
            (Value::Object(e), Ok(Some(s))) => {
                assert_eq!(e["tip_height"], s.tip_height(), "{name}");
                assert_eq!(
                    e["mldsa_disable_height"].as_u64(),
                    s.mldsa_disable_height().map(u64::from),
                    "{name}"
                );
                assert_eq!(e["margin_blocks"], s.margin_blocks(), "{name}");
                assert_eq!(e["window_start"].as_u64(), s.window_start(), "{name}");
            }
            (e, g) => panic!("{name}: expected {e}, got {g:?}"),
        }
        checked += 1;
    }
    assert_eq!(checked, 16); // the rest (strings, floats, arrays, negatives) is JSON: js/test/vectors.mjs

    for c in vec["new_lock"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let t = c["refund_height"].as_u64().unwrap();
        let got = match state(&c["chain_state"]).unwrap() {
            Err(code) => code,
            Ok(s) => verdict(cutoff::check_new_lock(s.as_ref(), t)),
        };
        assert_eq!(got, c["expect"].as_str().unwrap(), "{name}");
    }
    for c in vec["reveal"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let got = match state(&c["chain_state"]).unwrap() {
            Err(code) => code,
            Ok(s) => verdict(cutoff::check_reveal(s.as_ref())),
        };
        assert_eq!(got, c["expect"].as_str().unwrap(), "{name}");
    }
}

#[test]
fn p2mr_vectors_under_the_mldsa44_profile() {
    let vec = load("tests/lightwallet/p2mr_btxd_vectors.json");
    let hrp = vec["hrp"].as_str().unwrap();
    let (mut built, mut refused) = (0, 0);
    for c in vec["cases"].as_array().unwrap() {
        if c.get("error").is_some() {
            continue;
        }
        let name = c["name"].as_str().unwrap();
        let h = |k: &str| hex::decode(c[k].as_str().unwrap()).unwrap();
        let t = c["refund_locktime"].as_u64().unwrap();
        let lock = p2mr::htlc(&h("hash"), &h("claim_pubkey"), t, &h("refund_pubkey")).unwrap();
        let rule = cutoff::check_lock_profile(
            KeyProfile::MlDsa44,
            &h("claim_pubkey"),
            &h("refund_pubkey"),
            t,
        );
        match c["mldsa44"].as_str().unwrap() {
            "LOCK" => {
                assert_eq!(rule, Ok(()), "{name}");
                assert_eq!(lock.descriptor, c["descriptor"].as_str().unwrap(), "{name}");
                assert_eq!(lock.address(hrp), c["address"].as_str().unwrap(), "{name}");
                built += 1;
            }
            code => {
                assert_eq!(rule.map_err(|r| r.0), Err(code), "{name}");
                refused += 1;
            }
        }
        // The default profile is 0.2.4's rule, unchanged.
        let default = cutoff::check_lock_profile(
            KeyProfile::SlhDsa128s,
            &h("claim_pubkey"),
            &h("refund_pubkey"),
            t,
        );
        assert_eq!(
            default,
            p2mr::check_new_lock_keys(&h("claim_pubkey"), &h("refund_pubkey")),
            "{name}"
        );
    }
    // 16 ML-DSA locks btxd built at a block height; 3 at a unix time, 2 mixed and 18 SLH-DSA refused.
    assert_eq!((built, refused), (16, 23));
}

#[test]
fn mldsa44_takes_block_heights_only() {
    let k1 = vec![1u8; p2mr::MLDSA_SIZE];
    let k2 = vec![2u8; p2mr::MLDSA_SIZE];
    let rule = |t| cutoff::check_lock_profile(KeyProfile::MlDsa44, &k1, &k2, t);
    assert_eq!(rule(1), Ok(()));
    assert_eq!(rule(499_999_999), Ok(()));
    assert_eq!(rule(500_000_000), Err(cutoff::HTLC_KEY_PROFILE));
    assert_eq!(rule(u64::from(u32::MAX)), Err(cutoff::HTLC_KEY_PROFILE));
    let slh = vec![3u8; p2mr::SLH_SIZE];
    for (c, r) in [(&k1, &slh), (&slh, &k2), (&slh, &slh)] {
        assert_eq!(
            cutoff::check_lock_profile(KeyProfile::MlDsa44, c, r, 5),
            Err(cutoff::HTLC_KEY_PROFILE)
        );
    }
}

#[test]
fn profile_names() {
    assert_eq!(
        KeyProfile::parse("slh-dsa-128s"),
        Ok(KeyProfile::SlhDsa128s)
    );
    assert_eq!(KeyProfile::parse("ml-dsa-44"), Ok(KeyProfile::MlDsa44));
    for bad in [
        "",
        "ML-DSA-44",
        "mldsa",
        "ml-dsa-65",
        "slh-dsa-128f",
        " ml-dsa-44",
    ] {
        assert_eq!(
            KeyProfile::parse(bad),
            Err(cutoff::HTLC_KEY_PROFILE),
            "{bad:?}"
        );
    }
}

#[test]
fn a_later_tip_never_relaxes_the_guard() {
    let s = ChainState::new(100, Some(1500), None).unwrap();
    assert_eq!(s.with_tip_at_least(50).tip_height(), 100);
    assert_eq!(s.with_tip_at_least(395).tip_height(), 395);
    assert_eq!(
        s.with_tip_at_least(u64::MAX).tip_height(),
        cutoff::MAX_TIP_HEIGHT
    );
    assert!(cutoff::check_reveal(Some(&s)).is_ok());
    assert_eq!(
        cutoff::check_reveal(Some(&s.with_tip_at_least(395))),
        Err(cutoff::MLDSA_CUTOFF)
    );
}
