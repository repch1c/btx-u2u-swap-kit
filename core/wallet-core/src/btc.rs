//! The BTC leg: the HTLC the user pays into, as SwapNet builds it
//! (`contrib/swapnet/swapnet/bitcoin.py`, `htlc_script` and `p2wsh_address`).
//!
//! ```text
//! IF SIZE <32> EQUALVERIFY SHA256 <H> EQUALVERIFY <maker_claim_pub> CHECKSIG
//! ELSE <refund_height> CHECKLOCKTIMEVERIFY DROP <refund_pub> CHECKSIG ENDIF
//! ```
//!
//! Keys are 33-byte compressed secp256k1 keys. This module checks the encoding (prefix 02/03) and,
//! with the `secp256k1` feature (default), that the point is on the curve.

use sha2::{Digest, Sha256};

use crate::Reject;

/// Largest block height a CLTV refund may use (500,000,000 and above are times).
pub const MAX_REFUND_HEIGHT: u32 = 499_999_999;
/// 21 million BTC in sats.
pub const MAX_MONEY: u64 = 21_000_000 * 100_000_000;

/// Bech32 HRP of the Bitcoin network that goes with a BTX chain name.
pub fn hrp(chain: &str) -> Option<&'static str> {
    match chain {
        "main" => Some("bc"),
        "test" => Some("tb"),
        "regtest" => Some("bcrt"),
        _ => None,
    }
}

/// A compressed secp256k1 public key (encoding only).
pub fn check_pubkey(key: &[u8]) -> Result<[u8; 33], Reject> {
    let key: [u8; 33] = key.try_into().map_err(|_| Reject("BTC_KEY"))?;
    if !matches!(key.first(), Some(2 | 3)) {
        return Err(Reject("BTC_KEY"));
    }
    #[cfg(feature = "secp256k1")]
    if !crate::secp::is_point(&key) {
        return Err(Reject("BTC_KEY")); // not on the curve
    }
    Ok(key)
}

fn push_small(out: &mut Vec<u8>, data: &[u8]) -> Result<(), Reject> {
    let n = u8::try_from(data.len())
        .ok()
        .filter(|n| *n <= 75)
        .ok_or(Reject("SCRIPT_SIZE"))?;
    out.push(n);
    out.extend_from_slice(data);
    Ok(())
}

fn scriptnum(out: &mut Vec<u8>, n: u32) -> Result<(), Reject> {
    if !(1..=MAX_REFUND_HEIGHT).contains(&n) {
        return Err(Reject("BTC_REFUND_HEIGHT"));
    }
    if n <= 16 {
        out.push(0x50u8.wrapping_add(n.to_le_bytes()[0]));
        return Ok(());
    }
    let mut bytes = n.to_le_bytes().to_vec();
    while bytes.last() == Some(&0) {
        bytes.pop();
    }
    if bytes.last().is_some_and(|b| b & 0x80 != 0) {
        bytes.push(0);
    }
    push_small(out, &bytes)
}

/// The BTC HTLC witness script.
pub fn htlc_script(
    hash32: &[u8; 32],
    maker_claim_pub: &[u8],
    refund_pub: &[u8],
    refund_height: u32,
) -> Result<Vec<u8>, Reject> {
    let claim = check_pubkey(maker_claim_pub)?;
    let refund = check_pubkey(refund_pub)?;
    if claim == refund {
        return Err(Reject("KEY_REUSE"));
    }
    let mut s = vec![0x63, 0x82, 0x01, 0x20, 0x88, 0xA8];
    push_small(&mut s, hash32)?;
    s.push(0x88);
    push_small(&mut s, &claim)?;
    s.extend_from_slice(&[0xAC, 0x67]);
    scriptnum(&mut s, refund_height)?;
    s.extend_from_slice(&[0xB1, 0x75]);
    push_small(&mut s, &refund)?;
    s.extend_from_slice(&[0xAC, 0x68]);
    Ok(s)
}

/// OP_0 <sha256(script)>.
pub fn p2wsh_script_pubkey(script: &[u8]) -> Vec<u8> {
    let mut out = vec![0x00, 0x20];
    out.extend_from_slice(&Sha256::digest(script));
    out
}

/// The P2WSH address of a witness script.
pub fn p2wsh_address(script: &[u8], hrp: &str) -> String {
    crate::bech32::segwit_address(0, &Sha256::digest(script), hrp)
}

// ---------- the wallet's refund transaction (SwapNet `build_spend`, refund branch) ----------

/// Smallest value the refund output may keep after the fee (SwapNet's rule).
pub const MIN_OUTPUT: u64 = 1_000;
const SEQUENCE: u32 = 0xFFFF_FFFD; // final enough for CLTV, signals replacement
const HALF_ORDER: [u8; 32] = [
    0x7F, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    0x5D, 0x57, 0x6E, 0x73, 0x57, 0xA4, 0x50, 0x1D, 0xDF, 0xE9, 0x2F, 0x46, 0x68, 0x1B, 0x20, 0xA0,
];

fn sha256d(data: &[u8]) -> [u8; 32] {
    Sha256::digest(Sha256::digest(data)).into()
}

fn compact(out: &mut Vec<u8>, n: usize) -> Result<(), Reject> {
    match u16::try_from(n) {
        Ok(small @ 0..=0xFC) => out.push(small.to_le_bytes()[0]),
        Ok(mid) => {
            out.push(0xFD);
            out.extend_from_slice(&mid.to_le_bytes());
        }
        Err(_) => return Err(Reject("TX_SIZE")),
    }
    Ok(())
}

fn vector(out: &mut Vec<u8>, data: &[u8]) -> Result<(), Reject> {
    compact(out, data.len())?;
    out.extend_from_slice(data);
    Ok(())
}

/// One HTLC input, one output, version 2, the input's sequence 0xFFFFFFFD (SwapNet's `TxInput`).
/// Refund and claim differ only in nLockTime and the witness.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Spend {
    outpoint: [u8; 36],
    amount: u64,
    output_value: u64,
    destination: Vec<u8>,
    script: Vec<u8>,
    locktime: u32,
}

impl Spend {
    fn new(
        txid: &str,
        vout: u32,
        amount: u64,
        fee: u64,
        destination: &[u8],
        script: &[u8],
        locktime: u32,
    ) -> Result<Self, Reject> {
        let mut id: [u8; 32] = crate::proof::decode_hex(txid)
            .filter(|_| txid.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')))
            .and_then(|b| b.try_into().ok())
            .ok_or(Reject("BTC_TXID"))?;
        id.reverse();
        if !(1..=MAX_MONEY).contains(&amount) || fee == 0 || fee >= amount {
            return Err(Reject("FEE"));
        }
        let output_value = amount.checked_sub(fee).ok_or(Reject("FEE"))?;
        if output_value < MIN_OUTPUT || destination.is_empty() || destination.len() > 10_000 {
            return Err(Reject("DUST"));
        }
        let mut outpoint = [0u8; 36];
        let (left, right) = outpoint.split_at_mut(32);
        left.copy_from_slice(&id);
        right.copy_from_slice(&vout.to_le_bytes());
        Ok(Self {
            outpoint,
            amount,
            output_value,
            destination: destination.to_vec(),
            script: script.to_vec(),
            locktime,
        })
    }

    fn output(&self) -> Result<Vec<u8>, Reject> {
        let mut o = self.output_value.to_le_bytes().to_vec();
        vector(&mut o, &self.destination)?;
        Ok(o)
    }

    /// BIP143 SIGHASH_ALL digest of the only input. The witness is not part of it.
    fn sighash(&self) -> Result<[u8; 32], Reject> {
        let mut d = 2u32.to_le_bytes().to_vec();
        d.extend_from_slice(&sha256d(&self.outpoint));
        d.extend_from_slice(&sha256d(&SEQUENCE.to_le_bytes()));
        d.extend_from_slice(&self.outpoint);
        vector(&mut d, &self.script)?;
        d.extend_from_slice(&self.amount.to_le_bytes());
        d.extend_from_slice(&SEQUENCE.to_le_bytes());
        d.extend_from_slice(&sha256d(&self.output()?));
        d.extend_from_slice(&self.locktime.to_le_bytes());
        d.extend_from_slice(&1u32.to_le_bytes());
        Ok(sha256d(&d))
    }

    /// `witness`: the stack items before the witness script, which is always last.
    fn encode(&self, witness: Option<&[&[u8]]>) -> Result<Vec<u8>, Reject> {
        let mut t = 2u32.to_le_bytes().to_vec();
        if witness.is_some() {
            t.extend_from_slice(&[0x00, 0x01]);
        }
        t.push(1);
        t.extend_from_slice(&self.outpoint);
        t.push(0); // empty scriptSig
        t.extend_from_slice(&SEQUENCE.to_le_bytes());
        t.push(1);
        t.extend_from_slice(&self.output()?);
        if let Some(items) = witness {
            compact(&mut t, items.len().checked_add(1).ok_or(Reject("TX_SIZE"))?)?;
            for item in items {
                vector(&mut t, item)?;
            }
            vector(&mut t, &self.script)?;
        }
        t.extend_from_slice(&self.locktime.to_le_bytes());
        Ok(t)
    }

    fn txid(&self) -> Result<String, Reject> {
        Ok(crate::tx::display(&sha256d(&self.encode(None)?)))
    }
}

/// The BTC refund: one HTLC input, one output, nLockTime = refund height, version 2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefundTx(Spend);

impl RefundTx {
    /// `txid` in display hex; `amount` is the funded value; the output keeps `amount - fee`.
    pub fn new(
        txid: &str,
        vout: u32,
        amount: u64,
        fee: u64,
        destination: &[u8],
        script: &[u8],
        refund_height: u32,
    ) -> Result<Self, Reject> {
        let spend = Spend::new(txid, vout, amount, fee, destination, script, refund_height)?;
        if !(1..=MAX_REFUND_HEIGHT).contains(&refund_height) {
            return Err(Reject("BTC_REFUND_HEIGHT"));
        }
        Ok(Self(spend))
    }

    /// BIP143 SIGHASH_ALL digest of the only input.
    pub fn sighash(&self) -> Result<[u8; 32], Reject> {
        self.0.sighash()
    }

    /// The txid (display hex). It does not depend on the signature.
    pub fn txid(&self) -> Result<String, Reject> {
        self.0.txid()
    }

    /// The signed transaction, given a strict-DER, low-S ECDSA signature with SIGHASH_ALL (0x01)
    /// appended. The signature itself is checked by the wallet's secp256k1, not here.
    pub fn finish(&self, signature: &[u8]) -> Result<Vec<u8>, Reject> {
        check_signature(signature)?;
        // [signature, empty (ELSE branch), witness script]
        self.0.encode(Some(&[signature, &[]]))
    }
}

// ---------- the maker's claim (SwapNet `build_spend`, claim branch), also presigned ----------

/// The parts of an exact SwapNet BTC HTLC script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HtlcParts {
    /// SHA256 of the 32-byte secret.
    pub hash: [u8; 32],
    /// The key that may claim with the secret.
    pub claim_pub: [u8; 33],
    /// The key that may refund after `refund_height`.
    pub refund_pub: [u8; 33],
    /// The CLTV height of the refund branch.
    pub refund_height: u32,
}

/// Read an HTLC script back (SwapNet's `parse_htlc_script`): only the exact template, minimal
/// height, valid distinct keys, nothing after it. Anything else is `SCRIPT_SHAPE` (or the reject
/// code of `htlc_script` for a bad key or height).
pub fn parse_htlc_script(script: &[u8]) -> Result<HtlcParts, Reject> {
    const BAD: Reject = Reject("SCRIPT_SHAPE");
    if !(110..=160).contains(&script.len()) {
        return Err(BAD);
    }
    let take = |from: usize, len: usize| -> Result<&[u8], Reject> {
        script
            .get(from..from.checked_add(len).ok_or(BAD)?)
            .ok_or(BAD)
    };
    if take(0, 7)? != [0x63, 0x82, 0x01, 0x20, 0x88, 0xA8, 0x20] {
        return Err(BAD);
    }
    let hash: [u8; 32] = take(7, 32)?.try_into().map_err(|_| BAD)?;
    if take(39, 2)? != [0x88, 0x21] {
        return Err(BAD);
    }
    let claim_pub: [u8; 33] = take(41, 33)?.try_into().map_err(|_| BAD)?;
    if take(74, 2)? != [0xAC, 0x67] {
        return Err(BAD);
    }
    let op = *script.get(76).ok_or(BAD)?;
    let (refund_height, next) = match op {
        0x51..=0x60 => (u32::from(op.wrapping_sub(0x50)), 77usize),
        1..=5 => {
            let raw = take(77, usize::from(op))?;
            if raw.last().is_some_and(|b| b & 0x80 != 0) {
                return Err(BAD); // negative
            }
            let mut wide = [0u8; 8];
            wide.get_mut(..raw.len()).ok_or(BAD)?.copy_from_slice(raw);
            let h = u32::try_from(u64::from_le_bytes(wide)).map_err(|_| BAD)?;
            (h, 77usize.checked_add(usize::from(op)).ok_or(BAD)?)
        }
        _ => return Err(BAD),
    };
    if take(next, 3)? != [0xB1, 0x75, 0x21] {
        return Err(BAD);
    }
    let refund_pub: [u8; 33] = take(next.checked_add(3).ok_or(BAD)?, 33)?
        .try_into()
        .map_err(|_| BAD)?;
    // Rebuilding the canonical script checks the rest: the tail, minimal height, keys, key reuse.
    if htlc_script(&hash, &claim_pub, &refund_pub, refund_height)? != script {
        return Err(BAD);
    }
    Ok(HtlcParts {
        hash,
        claim_pub,
        refund_pub,
        refund_height,
    })
}

/// When a claim may be presigned (see [`ClaimTx::presign_sighash`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresignGuard {
    /// Confirmations of the funding output, as the wallet's sources agree on them.
    pub funding_depth: u32,
    /// The least depth the wallet accepts (at least 1).
    pub min_depth: u32,
    /// The highest tip the wallet's sources report.
    pub tip_height: u32,
    /// Blocks that must be left before the refund height (at least 1).
    pub margin_blocks: u32,
}

impl PresignGuard {
    fn check(&self, refund_height: u32) -> Result<(), Reject> {
        if self.min_depth == 0 || self.margin_blocks == 0 {
            return Err(Reject("PRESIGN_GUARD"));
        }
        if self.funding_depth < self.min_depth {
            return Err(Reject("PRESIGN_FUNDING_DEPTH"));
        }
        let left = refund_height.saturating_sub(self.tip_height);
        if left <= self.margin_blocks {
            return Err(Reject("PRESIGN_REFUND_NEAR"));
        }
        Ok(())
    }
}

/// The maker's BTC claim: one HTLC input, one output, nLockTime 0, version 2, the same shape as
/// SwapNet's `build_spend` with a secret.
///
/// It can be signed before the secret is known: BIP143 does not cover the witness, so the
/// signature over [`ClaimTx::sighash`] stays valid when the secret is put in later. A wallet that
/// goes offline hands `(txid, vout, amount, fee, destination, script, signature)` to watchtowers;
/// whoever sees the secret on the BTX chain calls [`ClaimTx::finish`]. The output, the fee and the
/// input are fixed by the signature, so a watchtower can only send the claim or not send it. The
/// fee is fixed too: a wallet presigns a few fee levels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimTx {
    spend: Spend,
    parts: HtlcParts,
}

impl ClaimTx {
    /// `txid` in display hex; `amount` is the funded value; the output keeps `amount - fee`;
    /// `script` must be an exact HTLC script (see [`parse_htlc_script`]).
    pub fn new(
        txid: &str,
        vout: u32,
        amount: u64,
        fee: u64,
        destination: &[u8],
        script: &[u8],
    ) -> Result<Self, Reject> {
        let parts = parse_htlc_script(script)?;
        let spend = Spend::new(txid, vout, amount, fee, destination, script, 0)?;
        Ok(Self { spend, parts })
    }

    /// The script's parts: the claim key that must sign, and the hash the secret must match.
    pub fn parts(&self) -> &HtlcParts {
        &self.parts
    }

    /// BIP143 SIGHASH_ALL digest, without any check. A wallet asks for it through
    /// [`ClaimTx::presign_sighash`] (no secret yet) or [`ClaimTx::claim_sighash`] (secret known).
    pub fn sighash(&self) -> Result<[u8; 32], Reject> {
        self.spend.sighash()
    }

    /// The digest to sign now and complete later (for watchtowers), only under the same rules as
    /// btxd's `htlc_presign`: the funding is at least `min_depth` (>= 1) blocks deep
    /// (`PRESIGN_FUNDING_DEPTH`), and the refund path is not near: more than `margin_blocks` (>= 1)
    /// blocks are left before `refund_height` at `tip_height` (`PRESIGN_REFUND_NEAR`). Both numbers
    /// come from the wallet's sources (the highest tip they report).
    pub fn presign_sighash(&self, guard: &PresignGuard) -> Result<[u8; 32], Reject> {
        guard.check(self.parts.refund_height)?;
        self.sighash()
    }

    /// The digest for a claim the wallet sends at once: `secret` must match the script's hash.
    pub fn claim_sighash(&self, secret: &[u8]) -> Result<[u8; 32], Reject> {
        let secret: [u8; 32] = secret.try_into().map_err(|_| Reject("PREIMAGE"))?;
        if <[u8; 32]>::from(Sha256::digest(secret)) != self.parts.hash {
            return Err(Reject("PREIMAGE"));
        }
        self.sighash()
    }

    /// The txid (display hex). It depends on neither the signature nor the secret.
    pub fn txid(&self) -> Result<String, Reject> {
        self.spend.txid()
    }

    /// Is `signature` (strict DER, low S, without the hash type byte) the claim key's signature
    /// over this claim? Needs the `secp256k1` feature; without it a caller verifies itself.
    #[cfg(feature = "secp256k1")]
    pub fn check_presigned(&self, signature: &[u8]) -> Result<(), Reject> {
        let mut sig = signature.to_vec();
        sig.push(0x01);
        check_signature(&sig)?;
        if !crate::secp::verify(&self.parts.claim_pub, &self.sighash()?, signature) {
            return Err(Reject("BTC_SIGNATURE"));
        }
        Ok(())
    }

    /// The signed claim: `signature` as for [`ClaimTx::check_presigned`], `secret` the 32 bytes
    /// whose SHA256 is the script's hash (`PREIMAGE` otherwise). Witness:
    /// `[signature || 0x01, secret, 0x01 (IF branch), script]`.
    pub fn finish(&self, signature: &[u8], secret: &[u8]) -> Result<Vec<u8>, Reject> {
        let secret: [u8; 32] = secret.try_into().map_err(|_| Reject("PREIMAGE"))?;
        if <[u8; 32]>::from(Sha256::digest(secret)) != self.parts.hash {
            return Err(Reject("PREIMAGE"));
        }
        #[cfg(feature = "secp256k1")]
        self.check_presigned(signature)?;
        let mut sig = signature.to_vec();
        sig.push(0x01); // SIGHASH_ALL
        check_signature(&sig)?;
        self.spend.encode(Some(&[&sig, &secret, &[0x01]]))
    }
}

// ---------- the refund of an exact HTLC script (a maker's presigned refund) ----------

/// A refund whose height and key come from an exact HTLC script (see [`parse_htlc_script`]).
///
/// A maker presigns it for its own lock before it broadcasts that lock (the funding txid is known
/// once the lock is signed) and hands it to watchtowers. They send it only after the refund height,
/// while the lock is unspent and no secret was seen. nLockTime is the script's refund height, so no
/// node takes it earlier. The wallet still checks the destination (its own) before it signs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptRefundTx {
    tx: RefundTx,
    parts: HtlcParts,
}

impl ScriptRefundTx {
    /// `txid` in display hex; `amount` is the funded value; the output keeps `amount - fee`.
    pub fn new(
        txid: &str,
        vout: u32,
        amount: u64,
        fee: u64,
        destination: &[u8],
        script: &[u8],
    ) -> Result<Self, Reject> {
        let parts = parse_htlc_script(script)?;
        let tx = RefundTx::new(
            txid,
            vout,
            amount,
            fee,
            destination,
            script,
            parts.refund_height,
        )?;
        Ok(Self { tx, parts })
    }

    /// The script's parts: the refund key that must sign, and the refund height (= nLockTime).
    pub fn parts(&self) -> &HtlcParts {
        &self.parts
    }

    /// BIP143 SIGHASH_ALL digest; the wallet signs it with the refund key.
    pub fn sighash(&self) -> Result<[u8; 32], Reject> {
        self.tx.sighash()
    }

    /// The txid (display hex). It does not depend on the signature.
    pub fn txid(&self) -> Result<String, Reject> {
        self.tx.txid()
    }

    /// The signed refund: `signature` is strict DER, low S, without the hash type byte. With the
    /// `secp256k1` feature it must verify against the script's refund key (`BTC_SIGNATURE`).
    pub fn finish(&self, signature: &[u8]) -> Result<Vec<u8>, Reject> {
        #[cfg(feature = "secp256k1")]
        if !crate::secp::verify(&self.parts.refund_pub, &self.sighash()?, signature) {
            return Err(Reject("BTC_SIGNATURE"));
        }
        let mut sig = signature.to_vec();
        sig.push(0x01); // SIGHASH_ALL
        self.tx.finish(&sig)
    }
}

/// BIP66 strict DER, low S (BIP146 / standardness), SIGHASH_ALL.
pub fn check_signature(sig: &[u8]) -> Result<(), Reject> {
    let bad = Reject("BTC_SIGNATURE");
    let (&hashtype, der) = sig.split_last().ok_or(bad)?;
    if hashtype != 0x01 || !(8..=72).contains(&der.len()) {
        return Err(bad);
    }
    let at = |i: usize| der.get(i).copied().ok_or(bad);
    if at(0)? != 0x30 || usize::from(at(1)?).checked_add(2) != Some(der.len()) || at(2)? != 0x02 {
        return Err(bad);
    }
    let len_r = usize::from(at(3)?);
    let r = der.get(4..4 + len_r).ok_or(bad)?;
    if at(4 + len_r)? != 0x02 {
        return Err(bad);
    }
    let len_s = usize::from(at(5 + len_r)?);
    let s = der.get(6 + len_r..).ok_or(bad)?;
    if s.len() != len_s {
        // s runs to the end, so this also checks that nothing trails
        return Err(bad);
    }
    for int in [r, s] {
        let (&first, rest) = int.split_first().ok_or(bad)?;
        if first & 0x80 != 0 || (first == 0 && rest.first().is_none_or(|b| b & 0x80 == 0)) {
            return Err(bad); // negative, or a needless leading zero
        }
    }
    let s = if s.first() == Some(&0) {
        s.get(1..).ok_or(bad)?
    } else {
        s
    };
    if s.len() > 32 || s.iter().all(|b| *b == 0) {
        return Err(bad);
    }
    let mut padded = [0u8; 32];
    padded
        .get_mut(32usize.checked_sub(s.len()).ok_or(bad)?..)
        .ok_or(bad)?
        .copy_from_slice(s);
    if padded > HALF_ORDER {
        return Err(bad); // high S
    }
    Ok(())
}
