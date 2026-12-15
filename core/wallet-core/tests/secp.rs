//! The crate's own secp256k1 checks (`k256`, verification only) against the vector file, which was
//! made with `cryptography` and SwapNet: two independent implementations must agree. The tests sign
//! with `k256` themselves, as a wallet would; the crate never signs.
#![cfg(feature = "secp256k1")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use btx_swap_core::rescue::Rescue;
use btx_swap_core::secp;
use btx_swap_core::{btc, Reject};
use k256::ecdsa::signature::hazmat::PrehashSigner;
use k256::ecdsa::{Signature, SigningKey};
use serde_json::Value;

fn vectors() -> Value {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tests/lightwallet/rescue_vectors.json");
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn h(v: &Value) -> Vec<u8> {
    hex::decode(v.as_str().unwrap()).unwrap()
}

/// The wallet's signer (RFC 6979, low S, DER without the hash type byte).
fn wallet_sign(key: &[u8], digest: &[u8; 32]) -> Vec<u8> {
    let sk = SigningKey::from_bytes(key.into()).unwrap();
    let sig: Signature = sk.sign_prehash(digest).unwrap();
    let sig = sig.normalize_s().unwrap_or(sig);
    sig.to_der().as_bytes().to_vec()
}

/// The wallet key behind a refund pub (the lab key table).
fn key_of(vec: &Value, pubkey: &Value) -> Vec<u8> {
    h(&vec["keys"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["pub"] == *pubkey)
        .unwrap()["priv"])
}

#[test]
fn public_keys_match_cryptography() {
    let vec = vectors();
    for k in vec["keys"].as_array().unwrap() {
        let sk = SigningKey::from_bytes(h(&k["priv"]).as_slice().into()).unwrap();
        let pubkey = sk
            .verifying_key()
            .to_encoded_point(true)
            .as_bytes()
            .to_vec();
        assert_eq!(pubkey, h(&k["pub"]));
        assert!(secp::is_point(&pubkey));
    }
}

#[test]
fn files_load_and_refuse() {
    let vec = vectors();
    for c in vec["valid"].as_array().unwrap() {
        assert!(
            Rescue::load(&c["file"].to_string()).is_ok(),
            "{}",
            c["name"]
        );
    }
    for c in vec["refused"].as_array().unwrap() {
        assert_eq!(
            Rescue::load(&c["file"].to_string()).err(),
            Some(Reject("RESCUE_INVALID")),
            "{}",
            c["name"]
        );
    }
}

#[test]
fn swapnet_signatures_verify_and_wallet_refunds_match() {
    let vec = vectors();
    for c in vec["btc_refunds"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let file = vec["valid"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["name"] == c["file"])
            .unwrap();
        let pubkey = h(&file["file"]["btc"]["refund_pub"]);
        let digest: [u8; 32] = h(&c["sighash"]).try_into().unwrap();
        let swapnet_sig = h(&c["signature"]);
        assert!(
            secp::verify(&pubkey, &digest, &swapnet_sig[..swapnet_sig.len() - 1]),
            "{name}"
        );

        let r = Rescue::load(&file["file"].to_string()).unwrap();
        let fee = c["fee"].as_u64().unwrap();
        let dest = h(&c["destination"]);
        assert_eq!(r.btc_refund_sighash(&dest, fee).unwrap(), digest, "{name}");
        let key = key_of(&vec, &file["file"]["btc"]["refund_pub"]);
        let sig = wallet_sign(&key, &digest);
        let a = r.btc_refund_finish(&dest, fee, &sig).unwrap();
        let b = r
            .btc_refund_finish(&dest, fee, &wallet_sign(&key, &digest))
            .unwrap();
        assert_eq!(a, b, "{name}: RFC 6979 is deterministic");
        // same transaction as SwapNet's except the signature bytes in the witness
        let want = h(&c["tx"]);
        let sig_len = swapnet_sig.len();
        let at = want
            .windows(sig_len)
            .position(|w| w == swapnet_sig.as_slice())
            .unwrap();
        let (head, tail) = (&want[..at - 1], &want[at + sig_len..]);
        assert!(a.starts_with(head) && a.ends_with(tail), "{name}");
        let our_len = a.len() - head.len() - tail.len() - 1;
        let our_sig = &a[head.len() + 1..head.len() + 1 + our_len];
        assert_eq!(a[head.len()] as usize, our_len, "{name}");
        assert!(btc::check_signature(our_sig).is_ok(), "{name}");
        assert!(
            secp::verify(&pubkey, &digest, &our_sig[..our_len - 1]),
            "{name}"
        );
    }
}

#[test]
fn wrong_signatures_are_caught() {
    let vec = vectors();
    let c = &vec["btc_refunds"][0];
    let file = vec["valid"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == c["file"])
        .unwrap();
    let r = Rescue::load(&file["file"].to_string()).unwrap();
    let dest = h(&c["destination"]);
    let fee = c["fee"].as_u64().unwrap();
    let digest = r.btc_refund_sighash(&dest, fee).unwrap();
    let key = key_of(&vec, &file["file"]["btc"]["refund_pub"]);
    let bad = Some(Reject("BTC_SIGNATURE"));
    // another key
    assert_eq!(
        r.btc_refund_finish(&dest, fee, &wallet_sign(&[7u8; 32], &digest))
            .err(),
        bad
    );
    // the right key over another digest (here: another fee)
    let other = r.btc_refund_sighash(&dest, fee + 1).unwrap();
    assert_eq!(
        r.btc_refund_finish(&dest, fee, &wallet_sign(&key, &other))
            .err(),
        bad
    );
    // with the hash type byte appended (the API takes plain DER), and garbage
    let mut with_type = wallet_sign(&key, &digest);
    with_type.push(0x01);
    assert_eq!(r.btc_refund_finish(&dest, fee, &with_type).err(), bad);
    assert_eq!(r.btc_refund_finish(&dest, fee, &[]).err(), bad);
    assert!(r
        .btc_refund_finish(&dest, fee, &wallet_sign(&key, &digest))
        .is_ok());
}

#[test]
fn points_off_the_curve_are_refused() {
    let vec = vectors();
    let good = h(&vec["keys"][0]["pub"]);
    assert!(btc::check_pubkey(&good).is_ok());
    let mut off = vec![0x02];
    off.extend([0xFF; 32]); // x above the field prime
    assert_eq!(btc::check_pubkey(&off).err(), Some(Reject("BTC_KEY")));
    // some x has no y: search a small one deterministically
    let bad_x = (1u8..=255)
        .map(|i| {
            let mut k = vec![0x02];
            k.extend([0u8; 31]);
            k.push(i);
            k
        })
        .find(|k| !secp::is_point(k))
        .unwrap();
    assert_eq!(btc::check_pubkey(&bad_x).err(), Some(Reject("BTC_KEY")));
}
