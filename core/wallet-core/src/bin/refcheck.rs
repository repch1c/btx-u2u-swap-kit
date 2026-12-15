//! Reads JSON lines `{"op":"tx","hex":..}` or `{"op":"htlc","hash":..,"claim":..,"locktime":..,
//! "refund":..,"hrp":..}` and writes one JSON result per line. Used by the differential test
//! against the Python reference (tools/diff_python.py).
#![allow(clippy::arithmetic_side_effects)] // test tool, not part of the core

use std::io::{BufRead, Write};

use btx_swap_core::{p2mr, tx};
use serde_json::{json, Value};

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(v: &Value) -> Vec<u8> {
    let s = v.as_str().unwrap_or("");
    (0..s.len() / 2)
        .filter_map(|i| {
            s.get(2 * i..2 * i + 2)
                .and_then(|p| u8::from_str_radix(p, 16).ok())
        })
        .collect()
}

fn run(v: &Value) -> Value {
    match v.get("op").and_then(Value::as_str) {
        Some("tx") => match tx::parse_tx(&unhex(&v["hex"])) {
            Ok(p) => json!({"txid": p.txid, "stripped_size": p.stripped_size,
                "outputs": p.outputs.iter().map(|o| json!([o.value, hex(&o.script)])).collect::<Vec<_>>()}),
            Err(e) => json!({"error": e.0}),
        },
        Some("htlc") => {
            let lt = v["locktime"].as_u64().unwrap_or(0);
            match p2mr::htlc(
                &unhex(&v["hash"]),
                &unhex(&v["claim"]),
                lt,
                &unhex(&v["refund"]),
            ) {
                Ok(h) => json!({"descriptor": h.descriptor, "script_pubkey": hex(&h.script_pubkey),
                    "address": h.address(v["hrp"].as_str().unwrap_or("btx"))}),
                Err(e) => json!({"error": e.0}),
            }
        }
        // The wallet's side of the BTC refund, as a test tool: sighash from the crate, signature
        // from k256 with the lab key `priv` (the crate itself never signs), then finish.
        #[cfg(feature = "secp256k1")]
        Some("refund") => {
            use k256::ecdsa::{signature::hazmat::PrehashSigner, Signature, SigningKey};
            let fee = v["fee"].as_u64().unwrap_or(0);
            let dest = unhex(&v["destination"]);
            let key: [u8; 32] = unhex(&v["priv"]).try_into().unwrap_or([0; 32]);
            let r = btx_swap_core::rescue::Rescue::load(&v["file"].to_string()).and_then(|r| {
                let digest = r.btc_refund_sighash(&dest, fee)?;
                let sk = SigningKey::from_bytes(&key.into())
                    .map_err(|_| btx_swap_core::Reject("BTC_KEY"))?;
                let sig: Signature = sk
                    .sign_prehash(&digest)
                    .map_err(|_| btx_swap_core::Reject("BTC_SIGNATURE"))?;
                let sig = sig.normalize_s().unwrap_or(sig);
                r.btc_refund_finish(&dest, fee, sig.to_der().as_bytes())
            });
            match r {
                Ok(raw) => json!({"tx": hex(&raw)}),
                Err(e) => json!({"error": e.0}),
            }
        }
        // Sign a digest as a wallet would (test tool for the JS differential test).
        #[cfg(feature = "secp256k1")]
        Some("sign") => {
            use k256::ecdsa::{signature::hazmat::PrehashSigner, Signature, SigningKey};
            let key: [u8; 32] = unhex(&v["priv"]).try_into().unwrap_or([0; 32]);
            let digest: [u8; 32] = unhex(&v["digest"]).try_into().unwrap_or([0; 32]);
            match SigningKey::from_bytes(&key.into())
                .ok()
                .and_then(|sk| sk.sign_prehash(&digest).ok())
            {
                Some(sig) => {
                    let sig: Signature = sig;
                    let sig = sig.normalize_s().unwrap_or(sig);
                    json!({"der": hex(sig.to_der().as_bytes())})
                }
                None => json!({"error": "KEY"}),
            }
        }
        _ => json!({"error": "OP"}),
    }
}

fn main() {
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let v: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
        if writeln!(out, "{}", run(&v)).is_err() {
            return;
        }
    }
}
