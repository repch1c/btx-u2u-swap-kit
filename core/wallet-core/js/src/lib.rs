//! btx-swap-core for JavaScript: one JSON-in, JSON-out call, no unsafe block, no imports.
//!
//! Built to WebAssembly and then to plain JavaScript with `wasm2js` (see `build.sh`), so React
//! Native (Hermes, which has no WebAssembly) and any other JS engine can run it without native code.
//! The same [`call`] also runs natively (`src/bin/call_native.rs`) for differential tests: the
//! JS package must give byte-identical answers.
//!
//! Wire protocol (all inside the module's own memory, so the Rust side needs no `unsafe`):
//! 1. JS calls `input(len)`, gets a pointer (0: too large, refused), writes `len` bytes of UTF-8
//!    JSON there;
//! 2. JS calls `run(len)`, gets the answer's length;
//! 3. JS calls `output()`, reads that many bytes of UTF-8 JSON there;
//! 4. JS calls `clear()`, which wipes both buffers (they may hold a secret).
//!
//! Every answer is a JSON object: the result, or `{"error": CODE}` with the core's reject code.
//! Commands are listed in [`call`].
//!
//! Protocol 2 (27.11.2026):
//! - the core never signs and never makes random bytes: the wallet passes in the secret and its
//!   own refund pub, gets the refund sighash and passes its signature back;
//! - amounts (`sats`, `atoms`, `value`, `fee`, `min_value`) are decimal strings, in and out, so no
//!   amount ever goes through a JS number (exact only up to 2^53 - 1). Heights, depths, indexes and
//!   times stay JSON numbers (all far below 2^53).

use std::sync::Mutex;

use btx_swap_core::cutoff::{self, ChainState, KeyProfile};
use btx_swap_core::deadlines::{self, Params};
use btx_swap_core::quorum::{decide, Verdict};
use btx_swap_core::rescue::{Rescue, Terms};
use btx_swap_core::{btc, json, p2mr, Reject};
use serde_json::{json, Map, Value};
use zeroize::Zeroize;

const BAD: Reject = Reject("JS_INPUT");
const UNKNOWN: Reject = Reject("JS_COMMAND");
const AMOUNT: Reject = Reject("JS_AMOUNT");

/// Version of this wire protocol and command set.
pub const PROTOCOL: u32 = 2;

// ---------- small helpers ----------

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Lowercase hex only, even length.
fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || s.bytes().any(|c| !matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let nib = |c: u8| {
        char::from(c)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok())
    };
    s.as_bytes()
        .chunks_exact(2)
        .map(|p| match p {
            [a, b] => Some((nib(*a)? << 4) | nib(*b)?),
            _ => None, // unreachable: chunks_exact(2)
        })
        .collect()
}

fn get<'a>(v: &'a Value, k: &str) -> Result<&'a Value, Reject> {
    v.get(k).ok_or(BAD)
}

fn text<'a>(v: &'a Value, k: &str) -> Result<&'a str, Reject> {
    get(v, k)?.as_str().ok_or(BAD)
}

fn num(v: &Value, k: &str) -> Result<u64, Reject> {
    get(v, k)?.as_u64().ok_or(BAD)
}

/// An amount: a decimal string without sign, leading zeros, spaces or exponent, at most
/// 2^64 - 1. A JSON number is refused (`JS_AMOUNT`): it may already have been rounded by JS.
fn amount(v: &Value, k: &str) -> Result<u64, Reject> {
    let s = get(v, k)?.as_str().ok_or(AMOUNT)?;
    let canonical =
        !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) && (s == "0" || !s.starts_with('0'));
    if !canonical {
        return Err(AMOUNT);
    }
    s.parse::<u64>().map_err(|_| AMOUNT)
}

fn num32(v: &Value, k: &str) -> Result<u32, Reject> {
    u32::try_from(num(v, k)?).map_err(|_| BAD)
}

fn bytes(v: &Value, k: &str) -> Result<Vec<u8>, Reject> {
    unhex(text(v, k)?).ok_or(BAD)
}

fn bytes32(v: &Value, k: &str) -> Result<[u8; 32], Reject> {
    bytes(v, k)?.try_into().map_err(|_| BAD)
}

/// `"proposed_mainnet"`, `"lab"` or an object with the five numbers.
fn params(v: &Value) -> Result<Params, Reject> {
    match get(v, "params")? {
        Value::String(s) if s == "proposed_mainnet" => Ok(Params::PROPOSED_MAINNET),
        Value::String(s) if s == "lab" => Ok(Params::LAB),
        p @ Value::Object(_) => Ok(Params {
            btc_spacing_s: num(p, "btc_spacing_s")?,
            btx_spacing_s: num(p, "btx_spacing_s")?,
            maker_window_s: num(p, "maker_window_s")?,
            claim_margin: num(p, "claim_margin")?,
            min_depth: num(p, "min_depth")?,
        }),
        _ => Err(BAD),
    }
}

fn hrp_btc(v: &Value) -> Result<&'static str, Reject> {
    btc::hrp(text(v, "chain")?).ok_or(Reject("CHAIN"))
}

fn hrp_btx(v: &Value) -> Result<&'static str, Reject> {
    p2mr::hrp(text(v, "chain")?).ok_or(Reject("CHAIN"))
}

fn ok() -> Value {
    json!({"ok": true})
}

/// Since 0.2.5, `key_profile`: absent is `"slh-dsa-128s"` (0.2.4's lock); `"ml-dsa-44"` is BTX's
/// swap lock. Anything else, a non-string included, is `HTLC_KEY_PROFILE`, before anything else is
/// read.
fn key_profile(v: &Value) -> Result<KeyProfile, Reject> {
    match v.get("key_profile") {
        None => Ok(KeyProfile::SlhDsa128s),
        Some(p) => KeyProfile::parse(p.as_str().ok_or(cutoff::HTLC_KEY_PROFILE)?),
    }
}

/// Since 0.2.5, `chain_state`: absent -> `None`; `null` -> `Some(None)` (the caller says there is
/// none); else exactly `{tip_height, mldsa_disable_height, margin_blocks?}` with
/// `mldsa_disable_height` a number or null (`BAD_CHAIN_STATE` otherwise, also for an unknown
/// field).
fn chain_state(v: &Value) -> Result<Option<Option<ChainState>>, Reject> {
    const BAD_CS: Reject = cutoff::BAD_CHAIN_STATE;
    let c = match v.get("chain_state") {
        None => return Ok(None),
        Some(Value::Null) => return Ok(Some(None)),
        Some(Value::Object(m)) => m,
        Some(_) => return Err(BAD_CS),
    };
    if c.keys().any(|k| {
        !matches!(
            k.as_str(),
            "tip_height" | "mldsa_disable_height" | "margin_blocks"
        )
    }) {
        return Err(BAD_CS);
    }
    let tip = c.get("tip_height").and_then(Value::as_u64).ok_or(BAD_CS)?;
    let disable = match c.get("mldsa_disable_height").ok_or(BAD_CS)? {
        Value::Null => None,
        d => Some(d.as_u64().ok_or(BAD_CS)?),
    };
    let margin = match c.get("margin_blocks") {
        None => None,
        Some(m) => Some(m.as_u64().ok_or(BAD_CS)?),
    };
    Ok(Some(Some(ChainState::new(tip, disable, margin)?)))
}

/// The chain state an ML-DSA lock needs: absent is `CHAIN_STATE_REQUIRED`.
fn required_chain_state(v: &Value) -> Result<Option<ChainState>, Reject> {
    chain_state(v)?.ok_or(cutoff::CHAIN_STATE_REQUIRED)
}

/// `reveal`: the chain state for an ML-DSA lock (since 0.2.5). After the deadline rule passed,
/// the reveal guard runs at the higher of its tip and the verdict's (`MLDSA_CUTOFF`).
fn verdict_and_claim(p: &Params, v: &Verdict, t_btx: u64, reveal: Option<&ChainState>) -> Value {
    let claim = deadlines::may_claim(p, v, t_btx).and_then(|()| match reveal {
        Some(cs) => cutoff::check_reveal(Some(&cs.with_tip_at_least(v.tip_max.unwrap_or(0)))),
        None => Ok(()),
    });
    json!({
        "verdict": json::verdict(v),
        "claim": claim.is_ok(),
        "reason": claim.err().map(|e| e.0),
    })
}

fn rescue(v: &Value) -> Result<Rescue, Reject> {
    Rescue::load(text(v, "file")?)
}

/// What a wallet shows and needs, without the secret. Amounts as decimal strings.
fn summary(r: &Rescue) -> Value {
    let funding = r
        .funding()
        .map(|(o, value)| json!({"txid": o.txid, "vout": o.vout, "value": value.to_string()}));
    let lock = r.lock_request().ok().map(|q| json!({"txid": q.txid()}));
    json!({
        "hash": hex(r.hash()),
        "btc_address": r.btc_address(),
        "btc_script": hex(r.btc_script()),
        "btc_refund_height": r.btc_refund_height(),
        "btc_refund_pub": hex(r.btc_refund_pub()),
        "btc_refund_key_ref": r.btc_refund_key_ref(),
        "sats": r.sats().to_string(),
        "atoms": r.atoms().to_string(),
        "btx_address": r.btx_address(),
        "btx_descriptor": r.btx_descriptor(),
        "btx_refund_height": r.btx_refund_height(),
        "claim_key_ref": r.claim_key_ref(),
        "funding": funding,
        "lock": lock,
    })
}

// ---------- the commands ----------

fn run_cmd(v: &Value) -> Result<Value, Reject> {
    match text(v, "cmd")? {
        "version" => Ok(json!({"protocol": PROTOCOL, "core": "btx-swap-core"})),

        // Index quorum: {request, answers, quorum} -> verdict (as json::decide_json, but the
        // request's `min_value` is a decimal string).
        "decide" => {
            let mut request = get(v, "request")?.clone();
            let min_value = amount(&request, "min_value")?;
            if let Some(o) = request.as_object_mut() {
                o.insert("min_value".into(), Value::from(min_value));
            }
            let req = json::request(&request)?;
            let answers = answers(v)?;
            let q = quorum(v)?;
            Ok(json::verdict(&decide(&req, &answers, q)?))
        }

        // BTX lock for swap terms: {chain, hash, claim_pub, refund_locktime, refund_pub,
        // key_profile?, chain_state?}. Since 0.2.4 an ML-DSA key is refused (P2MR_KEY_MLDSA),
        // after every other check. Since 0.2.5 `key_profile: "ml-dsa-44"` builds BTX's swap lock
        // (both keys ML-DSA-44, a block height; HTLC_KEY_PROFILE otherwise) and needs
        // `chain_state` (or null): a lock whose refund reaches the switch-off window is refused
        // (MLDSA_CUTOFF).
        "p2mr_htlc" => {
            let profile = key_profile(v)?;
            let hash = bytes(v, "hash")?;
            let claim_pub = bytes(v, "claim_pub")?;
            let refund_locktime = num(v, "refund_locktime")?;
            let refund_pub = bytes(v, "refund_pub")?;
            let h = p2mr::htlc(&hash, &claim_pub, refund_locktime, &refund_pub)?;
            let address = h.address(hrp_btx(v)?);
            cutoff::check_lock_profile(profile, &claim_pub, &refund_pub, refund_locktime)?;
            if profile == KeyProfile::MlDsa44 {
                cutoff::check_new_lock(required_chain_state(v)?.as_ref(), refund_locktime)?;
            } else {
                chain_state(v)?; // checked if given, not used: an SLH-DSA lock has no switch-off
            }
            Ok(json!({
                "descriptor": h.descriptor,
                "script_pubkey": hex(&h.script_pubkey),
                "address": address,
                "merkle_root": hex(&h.merkle_root),
                "claim_leaf": hex(&h.claim_leaf),
                "refund_leaf": hex(&h.refund_leaf),
            }))
        }

        // The switch-off guard alone (since 0.2.5), e.g. before the wallet shows an offer:
        // {act: "new_lock", refund_height, chain_state} or {act: "reveal", chain_state}.
        // chain_state as in p2mr_htlc: required (CHAIN_STATE_REQUIRED), null refuses nothing.
        // -> {ok: true} or MLDSA_CUTOFF / BAD_CHAIN_STATE.
        "mldsa_guard" => {
            let act = text(v, "act")?;
            if !matches!(act, "new_lock" | "reveal") {
                return Err(BAD);
            }
            let cs = required_chain_state(v)?;
            match act {
                "new_lock" => cutoff::check_new_lock(cs.as_ref(), num(v, "refund_height")?)?,
                "reveal" => cutoff::check_reveal(cs.as_ref())?,
                _ => return Err(BAD),
            }
            Ok(ok())
        }

        // BTC HTLC: {chain, hash, claim_pub, refund_pub, refund_height}.
        "btc_htlc" => {
            let script = btc::htlc_script(
                &bytes32(v, "hash")?,
                &bytes(v, "claim_pub")?,
                &bytes(v, "refund_pub")?,
                num32(v, "refund_height")?,
            )?;
            Ok(json!({
                "script": hex(&script),
                "script_pubkey": hex(&btc::p2wsh_script_pubkey(&script)),
                "address": btc::p2wsh_address(&script, hrp_btc(v)?),
            }))
        }

        // Read a BTC HTLC script back: {script} -> {hash, claim_pub, refund_pub, refund_height}.
        "btc_htlc_parse" => {
            let p = btc::parse_htlc_script(&bytes(v, "script")?)?;
            Ok(json!({
                "hash": hex(&p.hash),
                "claim_pub": hex(&p.claim_pub),
                "refund_pub": hex(&p.refund_pub),
                "refund_height": p.refund_height,
            }))
        }

        // The BTC claim, step 1: {txid, vout, value, fee, destination, script} and exactly one of
        //   `secret` (a claim sent at once; checked against the hash, `PREIMAGE`), or
        //   `presign: {funding_depth, min_depth, tip_height, margin_blocks}` (sign now, the secret is
        //   added later by the wallet or a watchtower; refused as btxd's htlc_presign refuses:
        //   `PRESIGN_FUNDING_DEPTH`, `PRESIGN_REFUND_NEAR`, `PRESIGN_GUARD` for a 0 minimum).
        // Neither or both: `PRESIGN_GUARD_REQUIRED`. -> {sighash, txid, claim_pub, hash}. The wallet
        // signs `sighash` (ECDSA secp256k1, low S) with the key for `claim_pub`. To presign several
        // fee levels, call once per fee.
        "btc_claim_sighash" => {
            let tx = btc_claim(v)?;
            let digest = match (v.get("secret"), v.get("presign")) {
                (Some(_), None) => {
                    let mut secret = bytes(v, "secret")?;
                    let d = tx.claim_sighash(&secret);
                    secret.zeroize();
                    d?
                }
                (None, Some(g)) => {
                    let known = ["funding_depth", "min_depth", "tip_height", "margin_blocks"];
                    let fields = g.as_object().ok_or(Reject("PRESIGN_GUARD"))?;
                    if fields.len() != known.len()
                        || fields.keys().any(|k| !known.contains(&k.as_str()))
                    {
                        return Err(Reject("PRESIGN_GUARD"));
                    }
                    tx.presign_sighash(&btc::PresignGuard {
                        funding_depth: num32(g, "funding_depth")?,
                        min_depth: num32(g, "min_depth")?,
                        tip_height: num32(g, "tip_height")?,
                        margin_blocks: num32(g, "margin_blocks")?,
                    })?
                }
                _ => return Err(Reject("PRESIGN_GUARD_REQUIRED")),
            };
            Ok(json!({
                "sighash": hex(&digest),
                "txid": tx.txid()?,
                "claim_pub": hex(&tx.parts().claim_pub),
                "hash": hex(&tx.parts().hash),
            }))
        }

        // Step 2, by the wallet or a watchtower once the secret is public:
        // {txid, vout, value, fee, destination, script, signature, secret} -> {tx, txid}.
        // `signature` is strict DER without the hash type byte; with the `secp256k1` feature the
        // core verifies it against the claim key (`BTC_SIGNATURE`); `PREIMAGE` for a wrong secret.
        "btc_claim_finish" => {
            let tx = btc_claim(v)?;
            let mut secret = bytes(v, "secret")?;
            let raw = tx.finish(&bytes(v, "signature")?, &secret);
            secret.zeroize();
            Ok(json!({"tx": hex(&raw?), "txid": tx.txid()?}))
        }

        // The refund of an exact BTC HTLC script, e.g. a maker's presigned refund of its own lock:
        // {txid, vout, value, fee, destination, script} -> {sighash, txid, refund_pub,
        // refund_height}. nLockTime is the script's refund height. The wallet checks the
        // destination is its own before it signs.
        "btc_refund_sighash" => {
            let tx = btc_refund(v)?;
            Ok(json!({
                "sighash": hex(&tx.sighash()?),
                "txid": tx.txid()?,
                "refund_pub": hex(&tx.parts().refund_pub),
                "refund_height": tx.parts().refund_height,
            }))
        }

        // Step 2: {txid, vout, value, fee, destination, script, signature} -> {tx, txid}.
        // `signature` is strict DER without the hash type byte, checked against the refund key.
        "btc_refund_finish" => {
            let tx = btc_refund(v)?;
            let raw = tx.finish(&bytes(v, "signature")?)?;
            Ok(json!({"tx": hex(&raw), "txid": tx.txid()?}))
        }

        // Before showing the BTC address: {params, h_btc, t_btc, h_btx, t_btx}.
        "plan" => {
            deadlines::plan(
                &params(v)?,
                num(v, "h_btc")?,
                num(v, "t_btc")?,
                num(v, "h_btx")?,
                num(v, "t_btx")?,
            )?;
            Ok(ok())
        }

        // Deadline rule on a verdict summary: {params, verdict: {ok, code, tip_max}, t_btx}.
        // A verdict that is not ok is refused with its own code, as the core does.
        "may_claim" => {
            let p = params(v)?;
            let vd = get(v, "verdict")?;
            let good = get(vd, "ok")?.as_bool().ok_or(BAD)?;
            let code = text(vd, "code")?;
            if !good {
                return Err(Reject(static_code(code)?));
            }
            if code != "LOCK_OK" {
                return Err(BAD);
            }
            let verdict = Verdict {
                ok: true,
                code: "LOCK_OK",
                votes: Vec::new(),
                block_hash: None,
                height: None,
                depth: 0,
                tip_max: match get(vd, "tip_max")? {
                    Value::Null => None,
                    t => Some(t.as_u64().ok_or(BAD)?),
                },
            };
            deadlines::may_claim(&p, &verdict, num(v, "t_btx")?)?;
            Ok(ok())
        }

        // Rescue file v2, step 1: {terms, secret, btc_refund_pub, btc_refund_key_ref,
        // btx_claim_pub, claim_key_ref, key_profile?, chain_state?}. `secret` comes from the
        // wallet's CSPRNG (crypto.getRandomValues); `btc_refund_pub` is the wallet's own key, which
        // the wallet finds again by `btc_refund_key_ref`. The private key never comes here.
        // `key_profile` and `chain_state` as in p2mr_htlc (since 0.2.5), for the maker's BTX lock.
        "rescue_create" => {
            let profile = key_profile(v)?;
            let t = get(v, "terms")?;
            let terms = Terms {
                chain: text(t, "chain")?.to_owned(),
                maker_btc_claim_pub: bytes(t, "maker_btc_claim_pub")?,
                maker_btx_refund_pub: bytes(t, "maker_btx_refund_pub")?,
                btc_refund_height: num32(t, "btc_refund_height")?,
                btx_refund_height: num32(t, "btx_refund_height")?,
                sats: amount(t, "sats")?,
                atoms: amount(t, "atoms")?,
                min_depth: num(t, "min_depth")?,
            };
            let mut secret = bytes32(v, "secret")?;
            let made = (|| {
                // Read before the create, used only after it (Rescue::create_with checks the
                // profile's keys before the guard, so earlier refusals keep their codes).
                let cs = chain_state(v);
                let r = Rescue::create_with(
                    &terms,
                    secret,
                    &bytes(v, "btc_refund_pub")?,
                    text(v, "btc_refund_key_ref")?,
                    &bytes(v, "btx_claim_pub")?,
                    text(v, "claim_key_ref")?,
                    profile,
                    None,
                )?;
                match profile {
                    KeyProfile::MlDsa44 => {
                        let cs = cs?.ok_or(cutoff::CHAIN_STATE_REQUIRED)?;
                        cutoff::check_new_lock(cs.as_ref(), u64::from(r.btx_refund_height()))?;
                    }
                    KeyProfile::SlhDsa128s => {
                        cs?;
                    }
                }
                Ok(r)
            })();
            secret.zeroize();
            let r = made?;
            Ok(json!({"file": r.to_json(), "summary": summary(&r)}))
        }

        // Load = verify: {file} -> summary (no secret, no key).
        "rescue_load" => Ok(summary(&rescue(v)?)),

        // Read-back check before paying: {file, read_back}.
        "rescue_confirm" => {
            rescue(v)?.confirm_written(text(v, "read_back")?)?;
            Ok(ok())
        }

        // After the BTC payment was seen: {file, txid, vout, value} -> new file.
        "rescue_with_funding" => {
            let r = rescue(v)?.with_funding(
                text(v, "txid")?,
                num32(v, "vout")?,
                amount(v, "value")?,
            )?;
            Ok(json!({"file": r.to_json()}))
        }

        // After the maker reported its BTX lock: {file, txid, vout} -> new file.
        "rescue_with_lock" => {
            let r = rescue(v)?.with_lock(text(v, "txid")?, num32(v, "vout")?)?;
            Ok(json!({"file": r.to_json()}))
        }

        // May the wallet claim now? {file, answers, quorum, params, t_btx?, chain_state?}. The
        // request comes from the rescue file (the script the wallet derived), never from the
        // caller, and so does T_btx (since 0.2.3): a `t_btx` in the request must repeat the
        // file's, else RESCUE_T_BTX. Since 0.2.5 a lock with an ML-DSA key needs `chain_state`
        // (or null): the claim shows the secret, so once the next block plus the margin reaches
        // the switch-off window the answer is `claim: false`, reason MLDSA_CUTOFF, and the wallet
        // takes its BTC back by its refund. The tip is the higher of chain_state's and the
        // verdict's.
        "rescue_claim_check" => {
            let r = rescue(v)?;
            let t_btx = u64::from(r.btx_refund_height());
            if v.get("t_btx").is_some() && num(v, "t_btx")? != t_btx {
                return Err(Reject("RESCUE_T_BTX"));
            }
            // Some(None): an ML-DSA lock and the caller's explicit null, or an SLH-DSA lock: no guard.
            let cs = if r.btx_lock_has_mldsa() {
                Some(required_chain_state(v)?)
            } else {
                chain_state(v)?.map(|_| None)
            };
            let req = r.lock_request()?;
            let verdict = decide(&req, &answers(v)?, quorum(v)?)?;
            Ok(verdict_and_claim(
                &params(v)?,
                &verdict,
                t_btx,
                cs.flatten().as_ref(),
            ))
        }

        // The wallet's BTC refund, step 1: {file, destination, fee} -> {sighash}. The wallet signs
        // it (ECDSA secp256k1, low S) with the key named by `btc_refund_key_ref`.
        "rescue_btc_refund_sighash" => {
            let digest =
                rescue(v)?.btc_refund_sighash(&bytes(v, "destination")?, amount(v, "fee")?)?;
            Ok(json!({"sighash": hex(&digest)}))
        }

        // Step 2: {file, destination, fee, signature} -> {tx}. `signature` is strict DER without
        // the hash type byte; the core verifies it against the refund pub (`BTC_SIGNATURE`).
        "rescue_btc_refund_finish" => {
            let raw = rescue(v)?.btc_refund_finish(
                &bytes(v, "destination")?,
                amount(v, "fee")?,
                &bytes(v, "signature")?,
            )?;
            Ok(json!({"tx": hex(&raw)}))
        }

        _ => Err(UNKNOWN),
    }
}

fn btc_claim(v: &Value) -> Result<btc::ClaimTx, Reject> {
    btc::ClaimTx::new(
        text(v, "txid")?,
        num32(v, "vout")?,
        amount(v, "value")?,
        amount(v, "fee")?,
        &bytes(v, "destination")?,
        &bytes(v, "script")?,
    )
}

fn btc_refund(v: &Value) -> Result<btc::ScriptRefundTx, Reject> {
    btc::ScriptRefundTx::new(
        text(v, "txid")?,
        num32(v, "vout")?,
        amount(v, "value")?,
        amount(v, "fee")?,
        &bytes(v, "destination")?,
        &bytes(v, "script")?,
    )
}

fn answers(v: &Value) -> Result<Vec<btx_swap_core::quorum::Answer>, Reject> {
    get(v, "answers")?
        .as_array()
        .ok_or(BAD)?
        .iter()
        .map(json::answer)
        .collect()
}

/// `usize` is 32 bits in WebAssembly and 64 bits natively. A quorum too big for it can never be
/// met, so it saturates to `usize::MAX` and the core refuses it the same way on both
/// (`INDEX_QUORUM_CONFIG`). Found by test/diff.mjs.
fn quorum(v: &Value) -> Result<usize, Reject> {
    let q = match v.get("quorum") {
        None | Some(Value::Null) => 2,
        Some(q) => q.as_u64().ok_or(BAD)?,
    };
    Ok(usize::try_from(q).unwrap_or(usize::MAX))
}

/// The reject codes are `&'static str` in the core. A verdict code handed back in by JS is
/// mapped onto the known set; anything else is refused.
fn static_code(code: &str) -> Result<&'static str, Reject> {
    const KNOWN: &[&str] = &[
        "LOCK_OK",
        "LOCK_DISAGREE",
        "LOCK_INDEX_INVALID",
        "LOCK_NOT_CONFIRMED",
        "LOCK_QUORUM",
        "LOCK_SPENT",
        "LOCK_TOO_SHALLOW",
        "LOCK_UNAVAILABLE",
        "LOCK_UNPROVEN",
        "LOCK_WRONG_OUTPUT",
    ];
    KNOWN
        .iter()
        .find(|k| **k == code)
        .copied()
        .ok_or(Reject("CLAIM_UNKNOWN_CODE"))
}

/// The one entry point: a JSON request in, a JSON object out (never panics on bad input).
pub fn call(input: &str) -> String {
    let answer = match json::parse(input) {
        Some(v) => run_cmd(&v),
        None => Err(BAD),
    };
    match answer {
        Ok(v) => v.to_string(),
        Err(e) => {
            let mut m = Map::new();
            m.insert("error".into(), Value::String(e.0.into()));
            Value::Object(m).to_string()
        }
    }
}

// ---------- the WebAssembly surface (no unsafe: JS writes into and reads from these buffers) ----------

static IN: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static OUT: Mutex<Vec<u8>> = Mutex::new(Vec::new());

fn wipe(buf: &mut Vec<u8>) {
    buf.zeroize(); // zeroes the whole capacity, then clears
}

/// Largest request `input` accepts: room for several index answers with transaction hex up to
/// 8 MB (`tx::MAX_TX_BYTES`). Parsing grows memory with the request's structure: 32 MiB of nested
/// empty arrays took about 780 MiB on Node (28.11.2026); real requests are a few kB plus the hex.
pub const MAX_INPUT: usize = 32 << 20;

/// Make room for `len` input bytes and return where JS writes them, or 0 (never a valid buffer
/// address) if `len` is above [`MAX_INPUT`] or the memory cannot grow. Until 0.2.1 a huge `len`
/// aborted the module (a trap) with `IN` still locked, so even `clear()` aborted afterwards
/// (bonuz review, 28.11.2026); now the request is refused and the module stays usable.
#[allow(unsafe_code)] // `no_mangle` only fixes the export name; there is no unsafe block
#[no_mangle]
pub extern "C" fn input(len: u32) -> u32 {
    let Ok(mut buf) = IN.lock() else { return 0 };
    wipe(&mut buf);
    let Ok(len) = usize::try_from(len) else {
        return 0;
    };
    if len > MAX_INPUT || buf.try_reserve_exact(len).is_err() {
        return 0;
    }
    buf.resize(len, 0);
    buf.as_mut_ptr() as usize as u32
}

/// Run the request JS wrote (its first `len` bytes) and return the answer's length.
#[allow(unsafe_code)] // `no_mangle` only fixes the export name; there is no unsafe block
#[no_mangle]
pub extern "C" fn run(len: u32) -> u32 {
    let (Ok(inp), Ok(mut out)) = (IN.lock(), OUT.lock()) else {
        return 0;
    };
    let len = usize::try_from(len).unwrap_or(0);
    let answer = match inp.get(..len).map(std::str::from_utf8) {
        Some(Ok(s)) => call(s),
        _ => r#"{"error":"JS_INPUT"}"#.to_owned(),
    };
    wipe(&mut out);
    out.extend_from_slice(answer.as_bytes());
    let mut answer = answer;
    answer.zeroize();
    u32::try_from(out.len()).unwrap_or(0)
}

/// Where the last answer is.
#[allow(unsafe_code)] // `no_mangle` only fixes the export name; there is no unsafe block
#[no_mangle]
pub extern "C" fn output() -> u32 {
    OUT.lock().map_or(0, |b| b.as_ptr() as usize as u32)
}

/// Wipe both buffers (they may have held a secret or a refund key).
#[allow(unsafe_code)] // `no_mangle` only fixes the export name; there is no unsafe block
#[no_mangle]
pub extern "C" fn clear() {
    if let Ok(mut b) = IN.lock() {
        wipe(&mut b);
    }
    if let Ok(mut b) = OUT.lock() {
        wipe(&mut b);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    fn lock_ok(tip: u64) -> Verdict {
        Verdict {
            ok: true,
            code: "LOCK_OK",
            votes: Vec::new(),
            block_hash: None,
            height: None,
            depth: 0,
            tip_max: Some(tip),
        }
    }

    // The reveal guard of rescue_claim_check (0.2.5): D 1500 (window 540), margin 144, so a claim is
    // refused from tip 395 on. The deadline rule ('lab', margin 10) passes for T 2000 at these tips.
    #[test]
    fn claim_check_reveal_guard() {
        let p = Params::LAB;
        let cs = |tip| ChainState::new(tip, Some(1500), None).unwrap();
        let claim = |v: &Verdict, r: Option<&ChainState>| {
            let a = verdict_and_claim(&p, v, 2000, r);
            (
                a["claim"].as_bool().unwrap(),
                a["reason"].as_str().map(str::to_owned),
            )
        };
        assert_eq!(claim(&lock_ok(394), None), (true, None));
        assert_eq!(claim(&lock_ok(394), Some(&cs(394))), (true, None));
        let cut = (false, Some("MLDSA_CUTOFF".to_owned()));
        assert_eq!(claim(&lock_ok(395), Some(&cs(395))), cut);
        // The higher tip counts: the verdict's, or the chain state's.
        assert_eq!(claim(&lock_ok(395), Some(&cs(100))), cut);
        assert_eq!(claim(&lock_ok(100), Some(&cs(395))), cut);
        // No disable height: no guard.
        let none = ChainState::new(395, None, None).unwrap();
        assert_eq!(claim(&lock_ok(395), Some(&none)), (true, None));
        // The deadline rule keeps its own code first.
        let late = verdict_and_claim(&p, &lock_ok(1995), 2000, Some(&cs(1995)));
        assert_eq!(late["reason"], "CLAIM_DEADLINE");
    }
}
