//! The maker's BTC claim against SwapNet's `build_spend` (claim branch) and `parse_htlc_script`:
//! `tests/lightwallet/btc_claim_vectors.json`, made by `tools/make_btc_claim_vectors.py`.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::arithmetic_side_effects,
    missing_docs
)]

use btx_swap_core::btc::{self, ClaimTx, PresignGuard, ScriptRefundTx};
use serde_json::Value;

fn vectors() -> Value {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tests/lightwallet/btc_claim_vectors.json");
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn h(c: &Value, k: &str) -> Vec<u8> {
    hex::decode(c[k].as_str().unwrap()).unwrap()
}

fn n(c: &Value, k: &str) -> u64 {
    c[k].as_str().unwrap().parse().unwrap()
}

fn claim(c: &Value, fee: u64) -> Result<ClaimTx, btx_swap_core::Reject> {
    ClaimTx::new(
        c["txid"].as_str().unwrap(),
        u32::try_from(c["vout"].as_u64().unwrap()).unwrap(),
        n(c, "amount"),
        fee,
        &h(c, "destination"),
        &h(c, "script"),
    )
}

/// DER without the SIGHASH_ALL byte, as a wallet hands it in.
fn der(c: &Value) -> Vec<u8> {
    let sig = h(c, "signature");
    sig[..sig.len() - 1].to_vec()
}

#[test]
fn claims_match_swapnet() {
    let v = vectors();
    let cases = v["claims"].as_array().unwrap();
    assert_eq!(cases.len(), 13);
    for c in cases {
        let name = c["name"].as_str().unwrap();
        let parts = btc::parse_htlc_script(&h(c, "script")).unwrap();
        assert_eq!(
            hex::encode(parts.hash),
            c["hash"].as_str().unwrap(),
            "{name}"
        );
        assert_eq!(
            hex::encode(parts.claim_pub),
            c["claim_pub"].as_str().unwrap(),
            "{name}"
        );
        assert_eq!(
            hex::encode(parts.refund_pub),
            c["refund_pub"].as_str().unwrap(),
            "{name}"
        );
        assert_eq!(
            u64::from(parts.refund_height),
            c["refund_height"].as_u64().unwrap(),
            "{name}"
        );

        let tx = claim(c, n(c, "fee")).unwrap();
        // presign: the digest needs no secret, and equals SwapNet's
        assert_eq!(
            hex::encode(tx.sighash().unwrap()),
            c["sighash"].as_str().unwrap(),
            "{name}"
        );
        assert_eq!(
            tx.txid().unwrap(),
            c["claim_txid"].as_str().unwrap(),
            "{name}"
        );
        #[cfg(feature = "secp256k1")]
        tx.check_presigned(&der(c)).unwrap();
        // the secret goes in later: same bytes as SwapNet's signed claim
        let raw = tx.finish(&der(c), &h(c, "secret")).unwrap();
        assert_eq!(hex::encode(raw), c["tx"].as_str().unwrap(), "{name}");
    }
}

#[cfg(feature = "secp256k1")]
#[test]
fn finish_refuses_a_wrong_secret_or_signature() {
    let v = vectors();
    let cases = v["claims"].as_array().unwrap();
    let (c, other) = (&cases[0], &cases[1]);
    let tx = claim(c, n(c, "fee")).unwrap();
    let mut secret = h(c, "secret");
    // the other swap's secret, a flipped bit, a short and a long one
    assert_eq!(
        tx.finish(&der(c), &h(other, "secret")).unwrap_err().0,
        "PREIMAGE"
    );
    secret[0] ^= 1;
    assert_eq!(tx.finish(&der(c), &secret).unwrap_err().0, "PREIMAGE");
    secret[0] ^= 1;
    assert_eq!(tx.finish(&der(c), &secret[..31]).unwrap_err().0, "PREIMAGE");
    let mut long = secret.clone();
    long.push(0);
    assert_eq!(tx.finish(&der(c), &long).unwrap_err().0, "PREIMAGE");
    // another claim's signature: valid DER, wrong key and digest
    assert_eq!(
        tx.finish(&der(other), &secret).unwrap_err().0,
        "BTC_SIGNATURE"
    );
    assert_eq!(
        tx.check_presigned(&der(other)).unwrap_err().0,
        "BTC_SIGNATURE"
    );
    // not DER
    assert_eq!(
        tx.finish(&[0x30, 0x00], &secret).unwrap_err().0,
        "BTC_SIGNATURE"
    );
}

#[cfg(feature = "secp256k1")]
#[test]
fn a_signature_fixes_fee_output_and_input() {
    // A watchtower holding a presigned claim can only send it as signed: another fee, output or
    // input makes the signature invalid. So each fee level needs its own signature.
    let v = vectors();
    let c = &v["claims"].as_array().unwrap()[2];
    let fee = n(c, "fee");
    let secret = h(c, "secret");
    let higher = claim(c, fee + 1).unwrap();
    assert_ne!(
        higher.sighash().unwrap(),
        claim(c, fee).unwrap().sighash().unwrap()
    );
    assert_eq!(
        higher.finish(&der(c), &secret).unwrap_err().0,
        "BTC_SIGNATURE"
    );
    let elsewhere = ClaimTx::new(
        c["txid"].as_str().unwrap(),
        u32::try_from(c["vout"].as_u64().unwrap()).unwrap(),
        n(c, "amount"),
        fee,
        &hex::decode("0014ffffffffffffffffffffffffffffffffffffffff").unwrap(),
        &h(c, "script"),
    )
    .unwrap();
    assert_eq!(
        elsewhere.finish(&der(c), &secret).unwrap_err().0,
        "BTC_SIGNATURE"
    );
    let other_vout = ClaimTx::new(
        c["txid"].as_str().unwrap(),
        u32::try_from(c["vout"].as_u64().unwrap()).unwrap() ^ 1,
        n(c, "amount"),
        fee,
        &h(c, "destination"),
        &h(c, "script"),
    )
    .unwrap();
    assert_eq!(
        other_vout.finish(&der(c), &secret).unwrap_err().0,
        "BTC_SIGNATURE"
    );
}

#[test]
fn claim_inputs_are_checked() {
    let v = vectors();
    let c = &v["claims"].as_array().unwrap()[1];
    let amount = n(c, "amount");
    assert_eq!(claim(c, 0).unwrap_err().0, "FEE");
    assert_eq!(claim(c, amount).unwrap_err().0, "FEE");
    assert_eq!(claim(c, amount - 999).unwrap_err().0, "DUST");
    assert!(claim(c, amount - 1000).is_ok());
    let bad_txid = ClaimTx::new("ABCD", 0, amount, 1, &h(c, "destination"), &h(c, "script"));
    assert_eq!(bad_txid.unwrap_err().0, "BTC_TXID");
}

#[test]
fn refused_scripts() {
    let v = vectors();
    let cases = v["scripts_refused"].as_array().unwrap();
    assert_eq!(cases.len(), 13);
    for c in cases {
        let name = c["name"].as_str().unwrap();
        let script = h(c, "script");
        assert!(btc::parse_htlc_script(&script).is_err(), "{name}");
        let txid = "00".repeat(32);
        assert!(
            ClaimTx::new(&txid, 0, 100_000, 500, &[0x51], &script).is_err(),
            "{name}"
        );
    }
}

#[test]
fn presign_only_under_the_htlc_presign_rules() {
    let v = vectors();
    // refund height 65535 (claims[12]), so the tip can sit just below it
    let c = v["claims"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["refund_height"] == 65535)
        .unwrap();
    let tx = claim(c, n(c, "fee")).unwrap();
    let g = PresignGuard {
        funding_depth: 3,
        min_depth: 3,
        tip_height: 65_000,
        margin_blocks: 10,
    };
    assert_eq!(
        hex::encode(tx.presign_sighash(&g).unwrap()),
        c["sighash"].as_str().unwrap()
    );
    // funding one block too shallow
    let shallow = PresignGuard {
        funding_depth: 2,
        ..g
    };
    assert_eq!(
        tx.presign_sighash(&shallow).unwrap_err().0,
        "PRESIGN_FUNDING_DEPTH"
    );
    // exactly margin_blocks left is refused, one more is allowed
    let near = PresignGuard {
        tip_height: 65_535 - 10,
        ..g
    };
    assert_eq!(
        tx.presign_sighash(&near).unwrap_err().0,
        "PRESIGN_REFUND_NEAR"
    );
    let edge = PresignGuard {
        tip_height: 65_535 - 11,
        ..g
    };
    assert!(tx.presign_sighash(&edge).is_ok());
    // past the refund height
    let past = PresignGuard {
        tip_height: 70_000,
        ..g
    };
    assert_eq!(
        tx.presign_sighash(&past).unwrap_err().0,
        "PRESIGN_REFUND_NEAR"
    );
    // a minimum of 0 is no rule
    assert_eq!(
        tx.presign_sighash(&PresignGuard {
            min_depth: 0,
            funding_depth: 0,
            ..g
        })
        .unwrap_err()
        .0,
        "PRESIGN_GUARD"
    );
    assert_eq!(
        tx.presign_sighash(&PresignGuard {
            margin_blocks: 0,
            ..g
        })
        .unwrap_err()
        .0,
        "PRESIGN_GUARD"
    );
    // a claim sent at once needs the right secret
    assert_eq!(
        hex::encode(tx.claim_sighash(&h(c, "secret")).unwrap()),
        c["sighash"].as_str().unwrap()
    );
    assert_eq!(tx.claim_sighash(&[0u8; 32]).unwrap_err().0, "PREIMAGE");
}

fn refund(c: &Value, fee: u64, dest: &[u8]) -> Result<ScriptRefundTx, btx_swap_core::Reject> {
    ScriptRefundTx::new(
        c["txid"].as_str().unwrap(),
        u32::try_from(c["vout"].as_u64().unwrap()).unwrap(),
        n(c, "amount"),
        fee,
        dest,
        &h(c, "script"),
    )
}

#[test]
fn refunds_match_swapnet() {
    let v = vectors();
    let cases = v["refunds"].as_array().unwrap();
    assert_eq!(cases.len(), 13);
    for c in cases {
        let name = c["name"].as_str().unwrap();
        let tx = refund(c, n(c, "fee"), &h(c, "destination")).unwrap();
        assert_eq!(
            hex::encode(tx.parts().refund_pub),
            c["refund_pub"].as_str().unwrap(),
            "{name}"
        );
        assert_eq!(
            u64::from(tx.parts().refund_height),
            c["refund_height"].as_u64().unwrap(),
            "{name}"
        );
        assert_eq!(
            hex::encode(tx.sighash().unwrap()),
            c["sighash"].as_str().unwrap(),
            "{name}"
        );
        assert_eq!(
            tx.txid().unwrap(),
            c["refund_txid"].as_str().unwrap(),
            "{name}"
        );
        let raw = tx.finish(&der(c)).unwrap();
        assert_eq!(hex::encode(raw), c["tx"].as_str().unwrap(), "{name}");
    }
}

#[cfg(feature = "secp256k1")]
#[test]
fn refund_signature_fixes_key_output_and_fee() {
    let v = vectors();
    let cases = v["refunds"].as_array().unwrap();
    let (c, other) = (&cases[4], &cases[5]);
    let fee = n(c, "fee");
    // another refund's signature, another fee, another destination: all invalid
    assert_eq!(
        refund(c, fee, &h(c, "destination"))
            .unwrap()
            .finish(&der(other))
            .unwrap_err()
            .0,
        "BTC_SIGNATURE"
    );
    assert_eq!(
        refund(c, fee + 1, &h(c, "destination"))
            .unwrap()
            .finish(&der(c))
            .unwrap_err()
            .0,
        "BTC_SIGNATURE"
    );
    let elsewhere = hex::decode("0014ffffffffffffffffffffffffffffffffffffffff").unwrap();
    assert_eq!(
        refund(c, fee, &elsewhere)
            .unwrap()
            .finish(&der(c))
            .unwrap_err()
            .0,
        "BTC_SIGNATURE"
    );
    // a claim's signature (the claim key) does not make a refund
    let claim_sig = &v["claims"].as_array().unwrap()[4];
    assert_eq!(
        refund(c, fee, &h(c, "destination"))
            .unwrap()
            .finish(&der(claim_sig))
            .unwrap_err()
            .0,
        "BTC_SIGNATURE"
    );
}
