//! Rescue file v2 and deadline rules against tests/lightwallet/rescue_vectors.json
//! (made by BTX_SwapNet_lab/qual/rescue_fixture.py: SwapNet's BTC script, the devtree's P2MR,
//! secp256k1 from `cryptography`).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use btx_swap_core::deadlines::{self, Params};
use btx_swap_core::quorum::Verdict;
use btx_swap_core::rescue::{Rescue, Terms};
use btx_swap_core::Reject;
use serde_json::Value;

fn vectors() -> Value {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tests/lightwallet/rescue_vectors.json");
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn params(vec: &Value, name: &str) -> Params {
    let p = &vec["params"][name];
    let n = |k: &str| p[k].as_u64().unwrap();
    let got = Params {
        btc_spacing_s: n("btc_spacing_s"),
        btx_spacing_s: n("btx_spacing_s"),
        maker_window_s: n("maker_window_s"),
        claim_margin: n("claim_margin"),
        min_depth: n("min_depth"),
    };
    let named = match name {
        "proposed_mainnet" => Params::PROPOSED_MAINNET,
        "lab" => Params::LAB,
        _ => panic!("{name}"),
    };
    assert_eq!(got, named, "the crate's constants match the vector file");
    got
}

#[test]
fn valid_files_load_and_write_back_unchanged() {
    let vec = vectors();
    let cases = vec["valid"].as_array().unwrap();
    assert_eq!(cases.len(), 4);
    for c in cases {
        let name = c["name"].as_str().unwrap();
        let text = c["file"].to_string();
        let r = Rescue::load(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
        let again: Value = serde_json::from_str(&r.to_json()).unwrap();
        assert_eq!(again, c["file"], "{name}");
        assert_eq!(r.confirm_written(&text).unwrap(), r, "{name}");
        assert_eq!(
            r.btc_address(),
            c["file"]["btc"]["address"].as_str().unwrap()
        );
        match r.lock_request() {
            Ok(req) => assert_eq!(
                req.txid(),
                c["file"]["btx"]["lock"]["txid"].as_str().unwrap()
            ),
            Err(e) => {
                assert_eq!(e, Reject("RESCUE_NO_LOCK"));
                assert!(c["file"]["btx"]["lock"].is_null());
            }
        }
    }
}

#[test]
fn tampered_files_are_refused() {
    let vec = vectors();
    let cases = vec["refused"].as_array().unwrap();
    assert!(cases.len() >= 35);
    for c in cases {
        let name = c["name"].as_str().unwrap();
        assert_eq!(
            Rescue::load(&c["file"].to_string()).err(),
            Some(Reject("RESCUE_INVALID")),
            "{name}"
        );
    }
}

#[test]
fn create_gives_the_same_file() {
    let vec = vectors();
    for c in vec["valid"].as_array().unwrap() {
        let f = &c["file"];
        let h = |v: &Value| hex::decode(v.as_str().unwrap()).unwrap();
        let terms = Terms {
            chain: f["chain"].as_str().unwrap().into(),
            maker_btc_claim_pub: h(&f["btc"]["maker_claim_pub"]),
            maker_btx_refund_pub: h(&f["btx"]["maker_refund_pub"]),
            btc_refund_height: f["btc"]["refund_height"]
                .as_u64()
                .unwrap()
                .try_into()
                .unwrap(),
            btx_refund_height: f["btx"]["refund_height"]
                .as_u64()
                .unwrap()
                .try_into()
                .unwrap(),
            sats: f["btc"]["sats"].as_u64().unwrap(),
            atoms: f["btx"]["atoms"].as_u64().unwrap(),
            min_depth: f["btx"]["min_depth"].as_u64().unwrap(),
        };
        let made = Rescue::create(
            &terms,
            h(&f["secret"]).try_into().unwrap(),
            &h(&f["btc"]["refund_pub"]),
            f["btc"]["refund_key_ref"].as_str().unwrap(),
            &h(&f["btx"]["claim_pub"]),
            f["btx"]["claim_key_ref"].as_str().unwrap(),
        );
        // 0.2.4: a file with ML-DSA keys is load-only; creating it again is refused.
        if let Some(e) = c.get("create_error") {
            assert_eq!(made.err().map(|r| r.0), e.as_str(), "{}", c["name"]);
            let loaded = Rescue::load(&serde_json::to_string(f).unwrap()).unwrap();
            assert_eq!(
                loaded.btx_descriptor(),
                f["btx"]["descriptor"].as_str().unwrap()
            );
            // The reading paths stay open: a funding report still works on the old file.
            let txid = "11".repeat(32);
            assert!(loaded.with_funding(&txid, 0, 1000).is_ok(), "{}", c["name"]);
            continue;
        }
        let mut r = made.unwrap();
        if let Some(fd) = f["btc"]["funding"].as_object() {
            r = r
                .with_funding(
                    fd["txid"].as_str().unwrap(),
                    fd["vout"].as_u64().unwrap() as u32,
                    fd["value"].as_u64().unwrap(),
                )
                .unwrap();
        }
        if let Some(l) = f["btx"]["lock"].as_object() {
            r = r
                .with_lock(
                    l["txid"].as_str().unwrap(),
                    l["vout"].as_u64().unwrap() as u32,
                )
                .unwrap();
        }
        let written: Value = serde_json::from_str(&r.to_json()).unwrap();
        assert_eq!(&written, f, "{}", c["name"]);
    }
}

#[test]
fn read_back_must_match() {
    let vec = vectors();
    let a = Rescue::load(&vec["valid"][0]["file"].to_string()).unwrap();
    let b = vec["valid"][1]["file"].to_string();
    assert_eq!(a.confirm_written(&b).err(), Some(Reject("RESCUE_MISMATCH")));
    assert_eq!(
        a.confirm_written("{").err(),
        Some(Reject("RESCUE_MISMATCH"))
    );
    let updated = a.with_lock(&"ab".repeat(32), 1).unwrap();
    assert_eq!(
        a.confirm_written(&updated.to_json()).err(),
        Some(Reject("RESCUE_MISMATCH"))
    );
    assert!(updated.confirm_written(&updated.to_json()).is_ok());
    assert_eq!(a.with_lock("AB", 0).err(), Some(Reject("RESCUE_TXID")));
    assert_eq!(
        a.with_funding(&"00".repeat(32), 0, 0).err(),
        Some(Reject("RESCUE_RANGE"))
    );
}

#[test]
fn debug_hides_the_secret() {
    let vec = vectors();
    let f = &vec["valid"][0]["file"];
    let r = Rescue::load(&f.to_string()).unwrap();
    let shown = format!("{r:?}");
    assert!(!shown.contains(f["secret"].as_str().unwrap()));
    assert!(shown.contains("<hidden>"));
}

#[test]
fn plan_vectors() {
    let vec = vectors();
    let cases = vec["plan"].as_array().unwrap();
    assert!(cases.iter().any(|c| c["ok"] == true) && cases.iter().any(|c| c["ok"] == false));
    for c in cases {
        let p = params(&vec, c["params"].as_str().unwrap());
        let n = |k: &str| c[k].as_u64().unwrap();
        let got = deadlines::plan(&p, n("h_btc"), n("t_btc"), n("h_btx"), n("t_btx"));
        let want = if c["ok"] == true {
            Ok(())
        } else {
            Err(Reject("PLAN_DEADLINES"))
        };
        assert_eq!(got, want, "{}", c["name"]);
    }
}

#[test]
fn claim_vectors() {
    let vec = vectors();
    for c in vec["claim"].as_array().unwrap() {
        let p = params(&vec, c["params"].as_str().unwrap());
        let v = &c["verdict"];
        let code: &'static str = Box::leak(v["code"].as_str().unwrap().to_owned().into_boxed_str());
        let verdict = Verdict {
            ok: v["ok"].as_bool().unwrap(),
            code,
            votes: vec![],
            block_hash: None,
            height: None,
            depth: 0,
            tip_max: v["tip_max"].as_u64(),
        };
        let got = deadlines::may_claim(&p, &verdict, c["t_btx"].as_u64().unwrap());
        let want = c["expect"].as_str().unwrap();
        match got {
            Ok(()) => assert_eq!(want, "CLAIM", "{}", c["name"]),
            Err(e) => assert_eq!(e.0, want, "{}", c["name"]),
        }
    }
}

#[test]
fn plan_overflow_is_a_refusal_not_a_panic() {
    let p = Params {
        maker_window_s: u64::MAX,
        ..Params::LAB
    };
    assert_eq!(
        deadlines::plan(&p, 0, u64::MAX, 0, 100),
        Err(Reject("PLAN_DEADLINES"))
    );
    assert_eq!(
        deadlines::plan(&Params::LAB, 0, u64::MAX, 0, u64::MAX),
        Err(Reject("PLAN_DEADLINES"))
    );
}

#[test]
fn deadlines_take_heights_and_a_margin_of_at_least_one() {
    // 0.2.3: a T above MAX_REFUND_HEIGHT is a unix time to the node; the rules count blocks.
    let ok = |tip| Verdict {
        ok: true,
        code: "LOCK_OK",
        votes: vec![],
        block_hash: None,
        height: None,
        depth: 0,
        tip_max: Some(tip),
    };
    let deadline = Err(Reject("CLAIM_DEADLINE"));
    let p = Params::LAB;
    assert_eq!(
        deadlines::may_claim(&p, &ok(499_999_989), 499_999_999),
        Ok(())
    );
    assert_eq!(
        deadlines::may_claim(&p, &ok(499_999_990), 500_000_000),
        deadline
    );
    assert_eq!(
        deadlines::may_claim(&p, &ok(300_000), 1_800_000_000),
        deadline
    );
    assert_eq!(deadlines::may_claim(&p, &ok(300_000), u64::MAX), deadline);
    let plan = |p: &Params, tb, tx| deadlines::plan(p, tb - 100, tb, tx - 40, tx);
    assert_eq!(plan(&p, 499_999_999, 499_999_999), Ok(()));
    assert_eq!(
        plan(&p, 499_999_999, 500_000_000),
        Err(Reject("PLAN_DEADLINES"))
    );
    assert_eq!(
        plan(&p, 500_000_000, 499_999_999),
        Err(Reject("PLAN_DEADLINES"))
    );
    assert_eq!(
        plan(&p, 1_900_000_000, 1_800_000_000),
        Err(Reject("PLAN_DEADLINES"))
    );
    // claim_margin 0: at tip == T_btx the refund is already accepted, so 0 is never a valid margin.
    let zero = Params {
        claim_margin: 0,
        min_depth: 0,
        ..Params::LAB
    };
    assert_eq!(deadlines::may_claim(&zero, &ok(1000), 1000), deadline);
    assert_eq!(deadlines::may_claim(&zero, &ok(900), 1000), deadline);
    assert_eq!(plan(&zero, 900_100, 300_040), Err(Reject("PLAN_DEADLINES")));
    let one = Params {
        claim_margin: 1,
        ..zero
    };
    assert_eq!(deadlines::may_claim(&one, &ok(999), 1000), Ok(()));
    assert_eq!(deadlines::may_claim(&one, &ok(1000), 1000), deadline);
    assert_eq!(plan(&one, 900_100, 300_040), Ok(()));
    // A verdict that is not ok keeps its own code, also for a unix time.
    let no = Verdict {
        ok: false,
        code: "LOCK_QUORUM",
        ..ok(0)
    };
    assert_eq!(
        deadlines::may_claim(&p, &no, 1_800_000_000),
        Err(Reject("LOCK_QUORUM"))
    );
}

#[test]
fn btc_scripts_match_swapnet() {
    use btx_swap_core::btc;
    let vec = vectors();
    let cases = vec["btc_scripts"].as_array().unwrap();
    let (mut made, mut refused) = (0, 0);
    for c in cases {
        let name = c["name"].as_str().unwrap();
        let h = |k: &str| hex::decode(c[k].as_str().unwrap()).unwrap();
        let hash: [u8; 32] = h("hash").try_into().unwrap();
        let height = u32::try_from(c["refund_height"].as_u64().unwrap()).unwrap();
        let got = btc::htlc_script(&hash, &h("claim_pub"), &h("refund_pub"), height);
        if let Some(code) = c["error"].as_str() {
            assert_eq!(got.err().map(|e| e.0), Some(code), "{name}");
            refused += 1;
            continue;
        }
        let script = got.unwrap();
        assert_eq!(
            hex::encode(&script),
            c["script"].as_str().unwrap(),
            "{name}"
        );
        assert_eq!(
            btc::p2wsh_address(&script, c["hrp"].as_str().unwrap()),
            c["address"].as_str().unwrap(),
            "{name}"
        );
        made += 1;
    }
    assert_eq!((made, refused), (14, 6));
}

#[test]
fn btc_refund_matches_swapnet() {
    use btx_swap_core::btc;
    let vec = vectors();
    let cases = vec["btc_refunds"].as_array().unwrap();
    assert_eq!(cases.len(), 4);
    for c in cases {
        let name = c["name"].as_str().unwrap();
        let file = vec["valid"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["name"] == c["file"])
            .unwrap();
        let r = Rescue::load(&file["file"].to_string()).unwrap();
        let h = |k: &str| hex::decode(c[k].as_str().unwrap()).unwrap();
        let sig = h("signature");
        let fee = c["fee"].as_u64().unwrap();
        let digest = r.btc_refund_sighash(&h("destination"), fee).unwrap();
        assert_eq!(
            hex::encode(digest),
            c["sighash"].as_str().unwrap(),
            "{name}"
        );
        // the wallet's signature (SwapNet's), DER without the hash type byte
        let raw = r
            .btc_refund_finish(&h("destination"), fee, &sig[..sig.len() - 1])
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(hex::encode(&raw), c["tx"].as_str().unwrap(), "{name}");
        let f = r.funding().unwrap();
        let tx = btc::RefundTx::new(
            &f.0.txid,
            f.0.vout,
            f.1,
            fee,
            &h("destination"),
            r.btc_script(),
            r.btc_refund_height(),
        )
        .unwrap();
        assert_eq!(tx.txid().unwrap(), c["txid"].as_str().unwrap(), "{name}");
        // a high-S twin of the same signature is refused, also by the refund itself
        let twin = high_s(&sig);
        assert_eq!(
            r.btc_refund_finish(&h("destination"), fee, &twin[..twin.len() - 1])
                .err(),
            Some(Reject("BTC_SIGNATURE")),
            "{name}"
        );
        assert!(btc::check_signature(&sig).is_ok());
        assert_eq!(
            btc::check_signature(&high_s(&sig)),
            Err(Reject("BTC_SIGNATURE")),
            "{name}"
        );
    }
}

/// s -> n - s, re-encoded (strict DER).
fn high_s(sig: &[u8]) -> Vec<u8> {
    const N: [u8; 32] = [
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
        0xFE, 0xBA, 0xAE, 0xDC, 0xE6, 0xAF, 0x48, 0xA0, 0x3B, 0xBF, 0xD2, 0x5E, 0x8C, 0xD0, 0x36,
        0x41, 0x41,
    ];
    let der = &sig[..sig.len() - 1];
    let len_r = der[3] as usize;
    let r = &der[4..4 + len_r];
    let s = &der[6 + len_r..];
    let mut s32 = [0u8; 32];
    let s_trim = if s[0] == 0 { &s[1..] } else { s };
    s32[32 - s_trim.len()..].copy_from_slice(s_trim);
    let (mut out, mut borrow) = ([0u8; 32], 0i16);
    for i in (0..32).rev() {
        let d = N[i] as i16 - s32[i] as i16 - borrow;
        borrow = i16::from(d < 0);
        out[i] = d.rem_euclid(256) as u8;
    }
    let mut s_new: Vec<u8> = out.iter().copied().skip_while(|b| *b == 0).collect();
    if s_new[0] & 0x80 != 0 {
        s_new.insert(0, 0);
    }
    let mut body = vec![0x02, r.len() as u8];
    body.extend(r);
    body.extend([0x02, s_new.len() as u8]);
    body.extend(&s_new);
    let mut out = vec![0x30, body.len() as u8];
    out.extend(body);
    out.push(0x01);
    out
}

#[test]
fn btc_refund_rules() {
    use btx_swap_core::btc::{check_signature, RefundTx};
    let vec = vectors();
    let before = Rescue::load(&vec["valid"][0]["file"].to_string()).unwrap();
    assert_eq!(
        before.btc_refund_sighash(&[0x51], 500).err(),
        Some(Reject("RESCUE_NO_FUNDING"))
    );
    let s = [0x51u8];
    let t = "11".repeat(32);
    assert_eq!(
        RefundTx::new(&t, 0, 5000, 0, &s, &s, 100).err(),
        Some(Reject("FEE"))
    );
    assert_eq!(
        RefundTx::new(&t, 0, 5000, 5000, &s, &s, 100).err(),
        Some(Reject("FEE"))
    );
    assert_eq!(
        RefundTx::new(&t, 0, 5000, 4001, &s, &s, 100).err(),
        Some(Reject("DUST"))
    );
    assert!(RefundTx::new(&t, 0, 5000, 4000, &s, &s, 100).is_ok());
    assert_eq!(
        RefundTx::new(&t, 0, 5000, 100, &[], &s, 100).err(),
        Some(Reject("DUST"))
    );
    assert_eq!(
        RefundTx::new(&t, 0, 5000, 100, &s, &s, 0).err(),
        Some(Reject("BTC_REFUND_HEIGHT"))
    );
    assert_eq!(
        RefundTx::new("XX", 0, 5000, 100, &s, &s, 100).err(),
        Some(Reject("BTC_TXID"))
    );
    // signature encodings
    let good = hex::decode(vec["btc_refunds"][0]["signature"].as_str().unwrap()).unwrap();
    let mut no_type = good.clone();
    no_type.pop();
    let mut wrong_type = good.clone();
    *wrong_type.last_mut().unwrap() = 0x81;
    let mut bad_len = good.clone();
    bad_len[1] += 1;
    let mut neg_r = good.clone();
    neg_r[4] |= 0x80;
    for bad in [
        vec![],
        no_type,
        wrong_type,
        bad_len,
        neg_r,
        vec![0x30, 0x06, 0x02, 0x01, 0x01, 0x02, 0x01, 0x00, 0x01],
    ] {
        assert_eq!(
            check_signature(&bad),
            Err(Reject("BTC_SIGNATURE")),
            "{bad:02x?}"
        );
    }
    // the S length byte disagrees with the bytes that follow (outer length still right)
    let len_r = good[3] as usize;
    let mut short_s = good.clone();
    short_s[5 + len_r] -= 1;
    assert_eq!(check_signature(&short_s), Err(Reject("BTC_SIGNATURE")));
    // padded R: a needless leading zero is refused
    let mut padded = vec![0x30, good[1] + 1, 0x02, good[3] + 1, 0x00];
    padded.extend(&good[4..4 + len_r]);
    padded.extend(&good[4 + len_r..]);
    if good[4] & 0x80 == 0 {
        assert_eq!(check_signature(&padded), Err(Reject("BTC_SIGNATURE")));
    }
}

#[test]
fn create_refuses_an_ml_dsa_key() {
    // 0.2.4 vectors: the request of a valid SLH-DSA case with one BTX key swapped for ML-DSA-44.
    let vec = vectors();
    let cases = vec["create_refused"].as_array().unwrap();
    assert_eq!(cases.len(), 2);
    for c in cases {
        let q = &c["request"];
        let t = &q["terms"];
        let h = |v: &Value| hex::decode(v.as_str().unwrap()).unwrap();
        let n = |v: &Value| v.as_u64().unwrap();
        let terms = Terms {
            chain: t["chain"].as_str().unwrap().into(),
            maker_btc_claim_pub: h(&t["maker_btc_claim_pub"]),
            maker_btx_refund_pub: h(&t["maker_btx_refund_pub"]),
            btc_refund_height: n(&t["btc_refund_height"]).try_into().unwrap(),
            btx_refund_height: n(&t["btx_refund_height"]).try_into().unwrap(),
            sats: n(&t["sats"]),
            atoms: n(&t["atoms"]),
            min_depth: n(&t["min_depth"]),
        };
        let got = Rescue::create(
            &terms,
            h(&q["secret"]).try_into().unwrap(),
            &h(&q["btc_refund_pub"]),
            q["btc_refund_key_ref"].as_str().unwrap(),
            &h(&q["btx_claim_pub"]),
            q["claim_key_ref"].as_str().unwrap(),
        );
        assert_eq!(got.err(), Some(Reject("P2MR_KEY_MLDSA")), "{}", c["name"]);
    }
}

#[test]
fn create_with_the_mldsa44_profile() {
    // 0.2.5 vectors: `create_mldsa44`, the cases the crate API can express (known profile names,
    // chain states of numbers or null). The JSON-only cases run in js/test/vectors.mjs.
    use btx_swap_core::cutoff::{ChainState, KeyProfile};
    let vec = vectors();
    let cases = vec["create_mldsa44"].as_array().unwrap();
    assert_eq!(cases.len(), 13);
    let mut ran = 0;
    for c in cases {
        let name = c["name"].as_str().unwrap();
        let q = &c["request"];
        let profile = match q.get("key_profile").and_then(Value::as_str) {
            Some(p) => match KeyProfile::parse(p) {
                Ok(p) => p,
                Err(_) => continue,
            },
            None if q.get("key_profile").is_some() => continue,
            None => KeyProfile::SlhDsa128s,
        };
        // Absent chain state: the JSON API answers CHAIN_STATE_REQUIRED for ML-DSA-44; the crate
        // API has no "absent", so that case is JSON-only too.
        let cs = match q.get("chain_state") {
            None if profile == KeyProfile::MlDsa44 => continue,
            None | Some(Value::Null) => None,
            Some(s) => {
                let d = match &s["mldsa_disable_height"] {
                    Value::Null => None,
                    x => Some(x.as_u64().unwrap()),
                };
                match ChainState::new(s["tip_height"].as_u64().unwrap(), d, None) {
                    Ok(s) => Some(s),
                    Err(e) => {
                        assert_eq!(Some(e.0), c["expect"]["error"].as_str(), "{name}");
                        ran += 1;
                        continue;
                    }
                }
            }
        };
        let t = &q["terms"];
        let h = |v: &Value| hex::decode(v.as_str().unwrap()).unwrap();
        let n = |v: &Value| v.as_u64().unwrap();
        let terms = Terms {
            chain: t["chain"].as_str().unwrap().into(),
            maker_btc_claim_pub: h(&t["maker_btc_claim_pub"]),
            maker_btx_refund_pub: h(&t["maker_btx_refund_pub"]),
            btc_refund_height: n(&t["btc_refund_height"]).try_into().unwrap(),
            btx_refund_height: n(&t["btx_refund_height"]).try_into().unwrap(),
            sats: n(&t["sats"]),
            atoms: n(&t["atoms"]),
            min_depth: n(&t["min_depth"]),
        };
        let got = Rescue::create_with(
            &terms,
            h(&q["secret"]).try_into().unwrap(),
            &h(&q["btc_refund_pub"]),
            q["btc_refund_key_ref"].as_str().unwrap(),
            &h(&q["btx_claim_pub"]),
            q["claim_key_ref"].as_str().unwrap(),
            profile,
            cs.as_ref(),
        );
        match c["expect"].get("error") {
            Some(e) => assert_eq!(got.err().map(|r| r.0), e.as_str(), "{name}"),
            None => {
                let r = got.unwrap();
                assert_eq!(
                    r.btx_descriptor(),
                    c["expect"]["btx_descriptor"].as_str().unwrap(),
                    "{name}"
                );
                assert_eq!(
                    r.btx_address(),
                    c["expect"]["btx_address"].as_str().unwrap(),
                    "{name}"
                );
                assert_eq!(
                    r.btx_lock_has_mldsa(),
                    profile == KeyProfile::MlDsa44,
                    "{name}"
                );
                // The file it writes loads again, as any 0.2.3 file with ML-DSA keys does.
                assert!(Rescue::load(&r.to_json()).is_ok(), "{name}");
            }
        }
        ran += 1;
    }
    assert_eq!(ran, 10);
}
