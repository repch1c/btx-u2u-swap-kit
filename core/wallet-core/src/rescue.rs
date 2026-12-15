//! Rescue file v2 (RESCUE_AND_DEADLINES.md §3).
//!
//! Everything the wallet needs to finish or refund a swap after a restart, together with the
//! wallet's own keys. The file holds the swap secret but no private key: the BTC refund key stays in
//! the wallet (the file names it with `refund_key_ref`, as it names the qID claim key with
//! `claim_key_ref`). Treat the file as secret anyway, never send it to a maker or an index, never
//! log it. This type's `Debug` output hides the secret.
//!
//! The core never signs and never makes random bytes (v2, 27.11.2026): the wallet passes in the
//! secret, gets the BTC refund's sighash ([`Rescue::btc_refund_sighash`]), signs it with its own
//! key and passes the signature back ([`Rescue::btc_refund_finish`]).
//!
//! The crate is sans-IO, so the wallet does the file system part of §3.2:
//!   1. `Rescue::create`, then write [`Rescue::to_json`] to a temporary file with mode 0600 and
//!      rename it over the old one (in production: encrypted with the wallet's key);
//!   2. read the file back and call [`Rescue::confirm_written`] (the bytes must be unchanged); only
//!      on `Ok` show the BTC address;
//!   3. on every start, [`Rescue::load`] (any failure is `RESCUE_INVALID`);
//!   4. write again after [`Rescue::with_funding`] and [`Rescue::with_lock`].
//!
//! Load = verify: the text is strict JSON (no key twice, [`crate::json::parse`]), the secret hashes
//! to the hash, the refund pub is a valid point, every field is in range, no field is missing or
//! unknown, and the derived scripts, addresses and descriptor are derived again and must match byte
//! for byte.

use std::fmt;

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::cutoff::{self, ChainState, KeyProfile};
use crate::quorum::{LockRequest, MAX_DEPTH};
use crate::{btc, p2mr, Reject};

const INVALID: Reject = Reject("RESCUE_INVALID");
const MISMATCH: Reject = Reject("RESCUE_MISMATCH");
const MAX_KEY_REF: usize = 200;

/// Where the BTC payment landed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outpoint {
    /// Display hex.
    pub txid: String,
    /// Output index.
    pub vout: u32,
}

/// The maker's offer, as the wallet accepted it (all untrusted until derived and checked).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Terms {
    /// Network of both legs.
    pub chain: String,
    /// The maker's compressed secp256k1 key that claims the BTC.
    pub maker_btc_claim_pub: Vec<u8>,
    /// The maker's PQ key that refunds the BTX.
    pub maker_btx_refund_pub: Vec<u8>,
    /// `T_btc`.
    pub btc_refund_height: u32,
    /// `T_btx`.
    pub btx_refund_height: u32,
    /// What the user pays.
    pub sats: u64,
    /// What the maker locks.
    pub atoms: u64,
    /// Depth the BTX lock must reach.
    pub min_depth: u64,
}

/// A verified rescue file.
#[derive(Clone, PartialEq, Eq)]
pub struct Rescue {
    chain: String,
    hash: [u8; 32],
    secret: Zeroizing<[u8; 32]>,
    maker_btc_claim_pub: [u8; 33],
    btc_refund_pub: [u8; 33],
    btc_refund_key_ref: String,
    btc_refund_height: u32,
    sats: u64,
    funding: Option<(Outpoint, u64)>,
    btx_claim_pub: Vec<u8>,
    claim_key_ref: String,
    maker_btx_refund_pub: Vec<u8>,
    btx_refund_height: u32,
    atoms: u64,
    min_depth: u64,
    lock: Option<Outpoint>,
    // derived
    btc_script: Vec<u8>,
    btc_address: String,
    btx_descriptor: String,
    btx_address: String,
    btx_script: Vec<u8>,
}

impl fmt::Debug for Rescue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Rescue")
            .field("chain", &self.chain)
            .field("btc_address", &self.btc_address)
            .field("btx_address", &self.btx_address)
            .field("secret", &"<hidden>")
            .finish_non_exhaustive()
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.bytes().any(|c| !matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
        return None; // lowercase only, as written
    }
    crate::proof::decode_hex(s)
}

fn bytes32(s: &str) -> Option<[u8; 32]> {
    unhex(s)?.try_into().ok()
}

fn hrps(chain: &str) -> Result<(&'static str, &'static str), Reject> {
    match (btc::hrp(chain), p2mr::hrp(chain)) {
        (Some(b), Some(x)) => Ok((b, x)),
        _ => Err(Reject("RESCUE_CHAIN")),
    }
}

fn check_height(h: u32) -> Result<u32, Reject> {
    if (1..=btc::MAX_REFUND_HEIGHT).contains(&h) {
        Ok(h)
    } else {
        Err(Reject("RESCUE_HEIGHT"))
    }
}

fn check_txid(txid: &str) -> Result<(), Reject> {
    bytes32(txid).map(|_| ()).ok_or(Reject("RESCUE_TXID"))
}

impl Rescue {
    /// Build the rescue state for an accepted offer. `secret` comes from the wallet's random
    /// source. `btc_refund_pub` is the wallet's own secp256k1 key for the BTC refund and
    /// `btc_refund_key_ref` how the wallet finds that key again (e.g. its derivation path); the
    /// private key never enters this crate. `btx_claim_pub` and `claim_key_ref` come from qID.
    /// Fails on any invalid term (including `PLAN_DEADLINES` checks done by the caller beforehand:
    /// this function does not look at current heights).
    pub fn create(
        terms: &Terms,
        secret: [u8; 32],
        btc_refund_pub: &[u8],
        btc_refund_key_ref: &str,
        btx_claim_pub: &[u8],
        claim_key_ref: &str,
    ) -> Result<Self, Reject> {
        Self::create_with(
            terms,
            secret,
            btc_refund_pub,
            btc_refund_key_ref,
            btx_claim_pub,
            claim_key_ref,
            KeyProfile::SlhDsa128s,
            None,
        )
    }

    /// As [`Rescue::create`], with the BTX lock's key profile (since 0.2.5). `MlDsa44` is BTX's
    /// swap lock: ML-DSA-44 keys on both sides, and the lock is refused (`MLDSA_CUTOFF`) when its
    /// refund, first mined in block `max(btx_refund_height, tip) + 1`, plus the margin reaches the
    /// ML-DSA switch-off window of `chain_state` (see [`crate::cutoff`]). `chain_state: None` is
    /// the caller's explicit "no chain state": no refusal. `SlhDsa128s` ignores `chain_state`.
    #[allow(clippy::too_many_arguments)]
    pub fn create_with(
        terms: &Terms,
        secret: [u8; 32],
        btc_refund_pub: &[u8],
        btc_refund_key_ref: &str,
        btx_claim_pub: &[u8],
        claim_key_ref: &str,
        profile: KeyProfile,
        chain_state: Option<&ChainState>,
    ) -> Result<Self, Reject> {
        let secret = Zeroizing::new(secret);
        let btc_refund_pub = btc::check_pubkey(btc_refund_pub)?;
        let mut r = Rescue {
            chain: terms.chain.clone(),
            hash: Sha256::digest(*secret).into(),
            secret,
            maker_btc_claim_pub: btc::check_pubkey(&terms.maker_btc_claim_pub)?,
            btc_refund_pub,
            btc_refund_key_ref: btc_refund_key_ref.to_owned(),
            btc_refund_height: check_height(terms.btc_refund_height)?,
            sats: terms.sats,
            funding: None,
            btx_claim_pub: btx_claim_pub.to_vec(),
            claim_key_ref: claim_key_ref.to_owned(),
            maker_btx_refund_pub: terms.maker_btx_refund_pub.clone(),
            btx_refund_height: check_height(terms.btx_refund_height)?,
            atoms: terms.atoms,
            min_depth: terms.min_depth,
            lock: None,
            btc_script: Vec::new(),
            btc_address: String::new(),
            btx_descriptor: String::new(),
            btx_address: String::new(),
            btx_script: Vec::new(),
        };
        r.check_ranges()?;
        r.derive()?;
        // Since 0.2.4: the key rule of a new lock, after every other check (`load` keeps reading
        // old files). Since 0.2.5 under the caller's profile: SLH-DSA only by default, or
        // BTX's ML-DSA-44 lock with the switch-off guard.
        let t = u64::from(r.btx_refund_height);
        cutoff::check_lock_profile(profile, &r.btx_claim_pub, &r.maker_btx_refund_pub, t)?;
        if profile == KeyProfile::MlDsa44 {
            cutoff::check_new_lock(chain_state, t)?;
        }
        Ok(r)
    }

    fn check_ranges(&self) -> Result<(), Reject> {
        hrps(&self.chain)?;
        let ok = (1..=btc::MAX_MONEY).contains(&self.sats)
            && self.atoms >= 1
            && self.atoms <= i64::MAX as u64
            && (1..=MAX_DEPTH).contains(&self.min_depth)
            && !self.claim_key_ref.is_empty()
            && self.claim_key_ref.len() <= MAX_KEY_REF
            && !self.btc_refund_key_ref.is_empty()
            && self.btc_refund_key_ref.len() <= MAX_KEY_REF
            && self
                .funding
                .as_ref()
                .is_none_or(|(_, v)| *v >= 1 && *v <= btc::MAX_MONEY);
        if ok {
            Ok(())
        } else {
            Err(Reject("RESCUE_RANGE"))
        }
    }

    fn derive(&mut self) -> Result<(), Reject> {
        let (btc_hrp, btx_hrp) = hrps(&self.chain)?;
        let script = btc::htlc_script(
            &self.hash,
            &self.maker_btc_claim_pub,
            &self.btc_refund_pub,
            self.btc_refund_height,
        )?;
        self.btc_address = btc::p2wsh_address(&script, btc_hrp);
        self.btc_script = script;
        let h = p2mr::htlc(
            &self.hash,
            &self.btx_claim_pub,
            u64::from(self.btx_refund_height),
            &self.maker_btx_refund_pub,
        )?;
        self.btx_address = h.address(btx_hrp);
        self.btx_descriptor = h.descriptor;
        self.btx_script = h.script_pubkey;
        Ok(())
    }

    /// The file content (JSON, version 2). Contains the secret (no private key).
    pub fn to_json(&self) -> String {
        let funding = self
            .funding
            .as_ref()
            .map(|(o, v)| json!({"txid": o.txid, "vout": o.vout, "value": v}));
        let lock = self
            .lock
            .as_ref()
            .map(|o| json!({"txid": o.txid, "vout": o.vout}));
        json!({
            "version": 2,
            "chain": self.chain,
            "hash": hex(&self.hash),
            "secret": hex(self.secret.as_ref()),
            "btc": {
                "maker_claim_pub": hex(&self.maker_btc_claim_pub),
                "refund_pub": hex(&self.btc_refund_pub),
                "refund_key_ref": self.btc_refund_key_ref,
                "refund_height": self.btc_refund_height,
                "sats": self.sats,
                "funding": funding,
                "script": hex(&self.btc_script),
                "address": self.btc_address,
            },
            "btx": {
                "claim_pub": hex(&self.btx_claim_pub),
                "claim_key_ref": self.claim_key_ref,
                "maker_refund_pub": hex(&self.maker_btx_refund_pub),
                "refund_height": self.btx_refund_height,
                "atoms": self.atoms,
                "min_depth": self.min_depth,
                "lock": lock,
                "descriptor": self.btx_descriptor,
                "address": self.btx_address,
                "script_hex": hex(&self.btx_script),
            },
        })
        .to_string()
    }

    /// Load and verify a rescue file. Every failure is `RESCUE_INVALID`.
    pub fn load(text: &str) -> Result<Self, Reject> {
        Self::parse(text).map_err(|_| INVALID)
    }

    /// The read-back step before payment: the text read back must be byte for byte the text this
    /// file writes ([`Rescue::to_json`]), and it must load and equal `self`. Otherwise
    /// `RESCUE_MISMATCH`, and the wallet shows no BTC address. Byte equality (since 0.2.2) also
    /// refuses a read-back that would load the same but reads differently elsewhere, for example
    /// with a second `secret` field in front.
    pub fn confirm_written(&self, read_back: &str) -> Result<Self, Reject> {
        let written = Zeroizing::new(self.to_json());
        if read_back != written.as_str() {
            return Err(MISMATCH);
        }
        match Self::load(read_back) {
            Ok(again) if again == *self => Ok(again),
            _ => Err(MISMATCH),
        }
    }

    fn parse(text: &str) -> Result<Self, Reject> {
        let v = crate::json::parse(text).ok_or(INVALID)?;
        let top = exact(&v, &["version", "chain", "hash", "secret", "btc", "btx"])?;
        if top.get("version").and_then(Value::as_u64) != Some(2) {
            return Err(INVALID);
        }
        let b = exact(
            field(top, "btc")?,
            &[
                "maker_claim_pub",
                "refund_pub",
                "refund_key_ref",
                "refund_height",
                "sats",
                "funding",
                "script",
                "address",
            ],
        )?;
        let x = exact(
            field(top, "btx")?,
            &[
                "claim_pub",
                "claim_key_ref",
                "maker_refund_pub",
                "refund_height",
                "atoms",
                "min_depth",
                "lock",
                "descriptor",
                "address",
                "script_hex",
            ],
        )?;
        let secret = Zeroizing::new(bytes32(text_of(top, "secret")?).ok_or(INVALID)?);
        let hash = bytes32(text_of(top, "hash")?).ok_or(INVALID)?;
        if <[u8; 32]>::from(Sha256::digest(*secret)) != hash {
            return Err(INVALID);
        }
        let refund_pub = btc::check_pubkey(&unhex(text_of(b, "refund_pub")?).ok_or(INVALID)?)?;
        let funding = match field(b, "funding")? {
            Value::Null => None,
            f => {
                let f = exact(f, &["txid", "vout", "value"])?;
                let o = outpoint(f)?;
                Some((o, number(f, "value")?))
            }
        };
        let lock = match field(x, "lock")? {
            Value::Null => None,
            l => Some(outpoint(exact(l, &["txid", "vout"])?)?),
        };
        let height = |m: &Map<String, Value>| -> Result<u32, Reject> {
            let h = u32::try_from(number(m, "refund_height")?).map_err(|_| INVALID)?;
            check_height(h)
        };
        let mut r = Rescue {
            chain: text_of(top, "chain")?.to_owned(),
            hash,
            secret,
            maker_btc_claim_pub: btc::check_pubkey(
                &unhex(text_of(b, "maker_claim_pub")?).ok_or(INVALID)?,
            )?,
            btc_refund_pub: refund_pub,
            btc_refund_key_ref: text_of(b, "refund_key_ref")?.to_owned(),
            btc_refund_height: height(b)?,
            sats: number(b, "sats")?,
            funding,
            btx_claim_pub: unhex(text_of(x, "claim_pub")?).ok_or(INVALID)?,
            claim_key_ref: text_of(x, "claim_key_ref")?.to_owned(),
            maker_btx_refund_pub: unhex(text_of(x, "maker_refund_pub")?).ok_or(INVALID)?,
            btx_refund_height: height(x)?,
            atoms: number(x, "atoms")?,
            min_depth: number(x, "min_depth")?,
            lock,
            btc_script: Vec::new(),
            btc_address: String::new(),
            btx_descriptor: String::new(),
            btx_address: String::new(),
            btx_script: Vec::new(),
        };
        r.check_ranges()?;
        r.derive()?;
        let stored_ok = text_of(b, "script")? == hex(&r.btc_script)
            && text_of(b, "address")? == r.btc_address
            && text_of(x, "descriptor")? == r.btx_descriptor
            && text_of(x, "address")? == r.btx_address
            && text_of(x, "script_hex")? == hex(&r.btx_script);
        if !stored_ok {
            return Err(INVALID);
        }
        Ok(r)
    }

    /// The state after the BTC payment was seen (write the file again).
    pub fn with_funding(&self, txid: &str, vout: u32, value: u64) -> Result<Self, Reject> {
        check_txid(txid)?;
        let mut r = self.clone();
        r.funding = Some((
            Outpoint {
                txid: txid.to_owned(),
                vout,
            },
            value,
        ));
        r.check_ranges()?;
        Ok(r)
    }

    /// The state after the maker reported its BTX lock (write the file again).
    pub fn with_lock(&self, txid: &str, vout: u32) -> Result<Self, Reject> {
        check_txid(txid)?;
        let mut r = self.clone();
        r.lock = Some(Outpoint {
            txid: txid.to_owned(),
            vout,
        });
        Ok(r)
    }

    /// What to ask the index quorum: the lock the maker reported, the script the wallet derived.
    pub fn lock_request(&self) -> Result<LockRequest, Reject> {
        let lock = self.lock.as_ref().ok_or(Reject("RESCUE_NO_LOCK"))?;
        LockRequest::new(
            &lock.txid,
            u64::from(lock.vout),
            &hex(&self.btx_script),
            self.atoms,
            self.min_depth,
        )
    }

    fn refund_tx(&self, destination: &[u8], fee: u64) -> Result<btc::RefundTx, Reject> {
        let (outpoint, value) = self.funding.as_ref().ok_or(Reject("RESCUE_NO_FUNDING"))?;
        btc::RefundTx::new(
            &outpoint.txid,
            outpoint.vout,
            *value,
            fee,
            destination,
            &self.btc_script,
            self.btc_refund_height,
        )
    }

    /// Step 1 of the wallet's BTC refund (valid from `T_btc`, paying `funding value - fee` to
    /// `destination`): the BIP143 SIGHASH_ALL digest the wallet signs with the key named by
    /// [`Rescue::btc_refund_key_ref`]. Needs the funding (`with_funding`).
    pub fn btc_refund_sighash(&self, destination: &[u8], fee: u64) -> Result<[u8; 32], Reject> {
        self.refund_tx(destination, fee)?.sighash()
    }

    /// Step 2: the signed refund from the wallet's signature (strict DER, low S, without the hash
    /// type byte) over that digest, with the same `destination` and `fee`. With the `secp256k1`
    /// feature the signature is verified against the refund pub; without it the wallet must verify
    /// it itself. Returns the raw transaction; send it through several independent Bitcoin endpoints.
    pub fn btc_refund_finish(
        &self,
        destination: &[u8],
        fee: u64,
        signature: &[u8],
    ) -> Result<Vec<u8>, Reject> {
        let tx = self.refund_tx(destination, fee)?;
        #[cfg(feature = "secp256k1")]
        if !crate::secp::verify(&self.btc_refund_pub, &tx.sighash()?, signature) {
            return Err(Reject("BTC_SIGNATURE")); // another key, another digest, or not a signature
        }
        let mut sig = signature.to_vec();
        sig.push(0x01); // SIGHASH_ALL
        tx.finish(&sig) // strict DER, low S
    }

    /// The BTC address the user pays into.
    pub fn btc_address(&self) -> &str {
        &self.btc_address
    }
    /// The BTC witness script.
    pub fn btc_script(&self) -> &[u8] {
        &self.btc_script
    }
    /// The BTX lock address.
    pub fn btx_address(&self) -> &str {
        &self.btx_address
    }
    /// The BTX descriptor (for the claim).
    pub fn btx_descriptor(&self) -> &str {
        &self.btx_descriptor
    }
    /// The swap hash.
    pub fn hash(&self) -> &[u8; 32] {
        &self.hash
    }
    /// The swap secret, for the claim only. Never log or send it anywhere else.
    pub fn secret(&self) -> &[u8; 32] {
        &self.secret
    }
    /// `T_btc`.
    pub fn btc_refund_height(&self) -> u32 {
        self.btc_refund_height
    }
    /// `T_btx`.
    pub fn btx_refund_height(&self) -> u32 {
        self.btx_refund_height
    }
    /// What the user pays (sats).
    pub fn sats(&self) -> u64 {
        self.sats
    }
    /// What the maker locks (atoms).
    pub fn atoms(&self) -> u64 {
        self.atoms
    }
    /// The BTC refund public key (the wallet's own key).
    pub fn btc_refund_pub(&self) -> &[u8; 33] {
        &self.btc_refund_pub
    }
    /// How the wallet finds its BTC refund key (never the key).
    pub fn btc_refund_key_ref(&self) -> &str {
        &self.btc_refund_key_ref
    }
    /// The qID reference of the claim key.
    pub fn claim_key_ref(&self) -> &str {
        &self.claim_key_ref
    }
    /// The BTC payment, once seen.
    pub fn funding(&self) -> Option<&(Outpoint, u64)> {
        self.funding.as_ref()
    }
    /// The BTX lock's claim key (the wallet's).
    pub fn btx_claim_pub(&self) -> &[u8] {
        &self.btx_claim_pub
    }
    /// The BTX lock's refund key (the maker's).
    pub fn maker_btx_refund_pub(&self) -> &[u8] {
        &self.maker_btx_refund_pub
    }
    /// Whether the BTX lock holds an ML-DSA key on either side (BTX's swap lock, or a 0.2.3 file).
    pub fn btx_lock_has_mldsa(&self) -> bool {
        cutoff::lock_has_mldsa(&self.btx_claim_pub, &self.maker_btx_refund_pub)
    }
}

fn exact<'a>(v: &'a Value, keys: &[&str]) -> Result<&'a Map<String, Value>, Reject> {
    let m = v.as_object().ok_or(INVALID)?;
    if m.len() != keys.len() || !keys.iter().all(|k| m.contains_key(*k)) {
        return Err(INVALID);
    }
    Ok(m)
}

fn field<'a>(m: &'a Map<String, Value>, k: &str) -> Result<&'a Value, Reject> {
    m.get(k).ok_or(INVALID)
}

fn text_of<'a>(m: &'a Map<String, Value>, k: &str) -> Result<&'a str, Reject> {
    field(m, k)?.as_str().ok_or(INVALID)
}

fn number(m: &Map<String, Value>, k: &str) -> Result<u64, Reject> {
    field(m, k)?.as_u64().ok_or(INVALID)
}

fn outpoint(m: &Map<String, Value>) -> Result<Outpoint, Reject> {
    let txid = text_of(m, "txid")?;
    check_txid(txid)?;
    let vout = u32::try_from(number(m, "vout")?).map_err(|_| INVALID)?;
    Ok(Outpoint {
        txid: txid.to_owned(),
        vout,
    })
}
