//! Rules that are not in the vector files (ported from the Python unit tests).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use btx_swap_core::{json, p2mr, proof, tx, Reject};

#[test]
fn refund_height_bounds() {
    let key = [7u8; 32];
    for bad in [0u64, 1 << 32, u64::MAX] {
        assert_eq!(p2mr::refund_leaf(bad, &key), Err(Reject("P2MR_LOCKTIME")));
    }
    assert!(p2mr::refund_leaf(u64::from(u32::MAX), &key).is_ok());
}

#[test]
fn key_rules() {
    let hash = [1u8; 32];
    let key = vec![2u8; 1312];
    assert_eq!(
        p2mr::htlc(&hash, &key, 100, &key),
        Err(Reject("P2MR_KEY_REUSE"))
    );
    for size in [0usize, 31, 33, 1311, 1313] {
        assert_eq!(
            p2mr::htlc(&hash, &vec![3u8; size], 100, &key),
            Err(Reject("P2MR_KEY"))
        );
    }
    assert_eq!(
        p2mr::htlc(&[1u8; 31], &[4u8; 32], 100, &key),
        Err(Reject("P2MR_HASH"))
    );
}

#[test]
fn new_lock_takes_slh_dsa_keys_only() {
    // 0.2.4: an ML-DSA-44 key on either side is refused for a new lock; SLH-DSA on both passes.
    let (ml, slh_a, slh_b) = (vec![2u8; 1312], [5u8; 32], [6u8; 32]);
    let ml2 = vec![3u8; 1312];
    let refused = Err(Reject("P2MR_KEY_MLDSA"));
    assert_eq!(p2mr::check_new_lock_keys(&ml, &slh_b), refused);
    assert_eq!(p2mr::check_new_lock_keys(&slh_a, &ml), refused);
    assert_eq!(p2mr::check_new_lock_keys(&ml, &ml2), refused);
    assert_eq!(p2mr::check_new_lock_keys(&slh_a, &slh_b), Ok(()));
    // The derivation itself keeps both key types (reading an existing lock).
    assert!(p2mr::htlc(&[1u8; 32], &ml, 100, &slh_b).is_ok());
}

#[test]
fn branch_is_order_free_and_leaves_are_not() {
    let (a, b) = (p2mr::leaf_hash(&[0x51]), p2mr::leaf_hash(&[0x52]));
    assert_eq!(p2mr::branch_hash(&a, &b), p2mr::branch_hash(&b, &a));
    assert_ne!(a, b);
}

#[test]
fn bech32m_known_vector() {
    // BIP 350: witness v2 is not in the BIP's list, so check v2 against the Python reference:
    // an all-zero 32-byte program on regtest.
    let a = p2mr::address(&[0u8; 32], "btxrt");
    assert!(a.starts_with("btxrt1z"));
    assert_eq!(a.len(), "btxrt1".len() + 1 + 52 + 6);
}

#[test]
fn merkle_branch_round_trip() {
    let txids: Vec<String> = (0u8..5).map(|i| tx::display(&tx::sha256d(&[i]))).collect();
    let root_of = |pos: usize| {
        let branch = proof::make_branch(&txids, pos).unwrap();
        proof::branch_root(&txids[pos], &branch, pos as i128).unwrap()
    };
    let root = root_of(0);
    for pos in 1..5 {
        assert_eq!(root_of(pos), root);
    }
    let branch = proof::make_branch(&txids, 1).unwrap();
    assert_ne!(proof::branch_root(&txids[1], &branch, 0).unwrap(), root);
    assert!(proof::branch_root(&txids[1], &branch, 8).is_err());
    assert!(proof::branch_root(&txids[1], &branch, -1).is_err());
}

#[test]
fn tx_format_errors() {
    let fmt = Err(Reject("INDEX_TX_FORMAT"));
    assert_eq!(tx::parse_tx(&[]), fmt);
    assert_eq!(tx::parse_tx(&[0; 3]), fmt);
    // version, 0 inputs
    assert_eq!(tx::parse_tx(&[2, 0, 0, 0, 0, 0, 0, 0, 0]), fmt);
    // non-canonical compact size (0xfd 0x01 0x00)
    let mut raw = vec![2, 0, 0, 0, 0xfd, 1, 0];
    raw.extend([0u8; 40]);
    assert_eq!(tx::parse_tx(&raw), fmt);
}

#[test]
fn minimal_legacy_tx_parses() {
    // 1 input (null prevout, empty script), 1 output of 5 atoms paying OP_TRUE, locktime 0
    let mut raw = vec![1, 0, 0, 0, 1];
    raw.extend([0u8; 36]);
    raw.extend([0, 0xff, 0xff, 0xff, 0xff, 1]);
    raw.extend(5u64.to_le_bytes());
    raw.extend([1, 0x51, 0, 0, 0, 0]);
    let p = tx::parse_tx(&raw).unwrap();
    assert_eq!(p.outputs.len(), 1);
    assert_eq!(p.outputs[0].value, 5);
    assert_eq!(p.stripped_size, raw.len());
    assert_eq!(p.txid, tx::display(&tx::sha256d(&raw)));
    // trailing bytes without the shielded flag are refused
    let mut extra = raw.clone();
    extra.insert(raw.len() - 4, 0);
    assert!(tx::parse_tx(&extra).is_err());
}

#[test]
fn decide_json_errors_are_codes() {
    assert_eq!(json::decide_json("nope"), r#"{"error":"INDEX_JSON"}"#);
    let req = r#"{"txid":"00","vout":0,"script_hex":"51","min_value":1,"min_depth":1}"#;
    let input = format!(r#"{{"request":{req},"answers":[],"quorum":2}}"#);
    assert_eq!(json::decide_json(&input), r#"{"error":"INDEX_REQUEST"}"#);
}

/// Mirror of the Python test helper `_tx` (tests/btxindex/test_btxindex.py).
fn mk_tx(flags: u8, value: i64, bundle: &[u8], n_in: u8) -> Vec<u8> {
    let mut raw = vec![2, 0, 0, 0];
    if flags != 0 {
        raw.extend([0, flags]);
    }
    raw.push(n_in);
    for _ in 0..n_in {
        raw.extend([0u8; 36]);
        raw.extend([0, 0xff, 0xff, 0xff, 0xff]);
    }
    raw.push(1);
    raw.extend(value.to_le_bytes());
    raw.extend([2, 0x51, 0x51]);
    if flags & 1 != 0 {
        for _ in 0..n_in {
            raw.extend([1, 3, b'a', b'b', b'c']);
        }
    }
    raw.extend(bundle);
    raw.extend([0u8; 4]);
    raw
}

#[test]
fn shielded_bundle_is_part_of_the_txid() {
    let p = tx::parse_tx(&mk_tx(3, 5000, b"BUNDLE", 1)).unwrap();
    let plain = mk_tx(0, 5000, b"", 1);
    let mut stripped = vec![2, 0, 0, 0, 0, 2];
    stripped.extend(&plain[4..plain.len() - 4]);
    stripped.extend(b"BUNDLE");
    stripped.extend([0u8; 4]);
    assert_eq!(p.txid, tx::display(&tx::sha256d(&stripped)));
    let id = |b: &[u8]| tx::parse_tx(&mk_tx(2, 5000, b, 1)).unwrap().txid;
    assert_ne!(id(b"B"), id(b"C"));
    let witness = tx::parse_tx(&mk_tx(1, 5000, b"", 1)).unwrap().txid;
    assert_eq!(witness, tx::parse_tx(&plain).unwrap().txid); // the witness is not
}

#[test]
fn malformed_transactions() {
    let plain = mk_tx(0, 5000, b"", 1);
    let mut trailing = plain.clone();
    trailing.push(0);
    let mut noncanon = plain[..4].to_vec();
    noncanon.extend([0xfd, 1, 0]);
    noncanon.extend(&plain[5..]);
    for raw in [
        vec![],
        plain[..plain.len() - 1].to_vec(),
        trailing,
        mk_tx(2, 5000, b"", 1),
        mk_tx(4, 5000, b"", 1),
        mk_tx(0, 5000, b"", 0),
        mk_tx(0, -1, b"", 1),
        noncanon,
    ] {
        assert_eq!(
            tx::parse_tx(&raw),
            Err(Reject("INDEX_TX_FORMAT")),
            "{raw:02x?}"
        );
    }
}

#[test]
fn sixty_four_byte_transaction_is_refused() {
    let mut raw = vec![2, 0, 0, 0, 1];
    raw.extend([0u8; 36]);
    raw.extend([0, 0xff, 0xff, 0xff, 0xff, 1]);
    raw.extend(5u64.to_le_bytes());
    raw.extend([4, 0x51, 0x51, 0x51, 0x51, 0, 0, 0, 0]);
    assert_eq!(raw.len(), 64);
    let p = tx::parse_tx(&raw).unwrap();
    assert_eq!(p.stripped_size, 64);
    let hexraw: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    let input = format!(
        r#"{{"request":{{"txid":"{}","vout":0,"script_hex":"51515151","min_value":1,"min_depth":1}},
            "answers":[{{"operator":"a","tip_height":5,"tx_hex":"{hexraw}"}},
                       {{"operator":"b","tip_height":5,"tx_hex":null}}],"quorum":2}}"#,
        p.txid
    )
    .replace('\n', "");
    let v: serde_json::Value = serde_json::from_str(&json::decide_json(&input)).unwrap();
    assert_eq!(v["votes"][0]["outcome"], "INVALID");
    assert_eq!(v["votes"][0]["detail"], "64-byte tx");
}

#[test]
fn zero_inputs_after_the_witness_marker_and_oversized_counts() {
    // 00 01 marker, then 0 inputs: refused although the rest would parse
    let mut raw = vec![2, 0, 0, 0, 0, 1, 0, 1];
    raw.extend(5u64.to_le_bytes());
    raw.extend([1, 0x51, 0, 0, 0, 0]);
    assert_eq!(tx::parse_tx(&raw), Err(Reject("INDEX_TX_FORMAT")));
    // an output script of MAX_ITEMS + 1 bytes is refused, MAX_ITEMS bytes are fine
    let with_script = |len: u32| {
        let mut raw = vec![1, 0, 0, 0, 1];
        raw.extend([0u8; 36]);
        raw.extend([0, 0xff, 0xff, 0xff, 0xff, 1]);
        raw.extend(5u64.to_le_bytes());
        raw.push(0xfe);
        raw.extend(len.to_le_bytes());
        raw.extend(std::iter::repeat_n(0x51u8, len as usize));
        raw.extend([0u8; 4]);
        tx::parse_tx(&raw)
    };
    assert!(with_script(100_000).is_ok());
    assert_eq!(with_script(100_001), Err(Reject("INDEX_TX_FORMAT")));
}
