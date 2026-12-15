//! The BTX P2MR HTLC a light wallet locks against, derived without a node.
//!
//! ```text
//! mr(htlc_sha256(<H>,<claim key>),refund(<T>,<sender key>))
//! ```
//!
//! as btxd v0.34.16 builds it (src/script/pqm.cpp, src/script/descriptor.cpp, src/key_io.cpp):
//!   - claim leaf:  OP_SIZE <32> OP_EQUALVERIFY OP_SHA256 <H> OP_EQUALVERIFY <key> OP_CHECKSIG_x
//!   - refund leaf: <T> OP_CHECKLOCKTIMEVERIFY OP_DROP <key> OP_CHECKSIG_x
//!     (<key>: ML-DSA-44, 1312 bytes, OP_PUSHDATA2, OP_CHECKSIG_MLDSA 0xbb; or SLH-DSA-128s,
//!     32 bytes, direct push, OP_CHECKSIG_SLHDSA 0xbc; numbers as CScript pushes, 1..16 as
//!     OP_1..OP_16)
//!   - leaf hash:   TaggedHash("P2MRLeaf")(0xc2 || CompactSize(len) || script)
//!   - root:        TaggedHash("P2MRBranch")(min(a, b) || max(a, b)) of the two leaf hashes
//!   - output:      OP_2 <root>  (witness v2), address bech32m with the chain's HRP
//!   - descriptor:  the canonical text plus the BIP 380 checksum

use sha2::{Digest, Sha256};

use crate::Reject;

/// ML-DSA-44 public key size.
pub const MLDSA_SIZE: usize = 1312;
/// SLH-DSA-128s public key size.
pub const SLH_SIZE: usize = 32;
const LEAF_VERSION: u8 = 0xC2;
const OP_SIZE: u8 = 0x82;
const OP_EQUALVERIFY: u8 = 0x88;
const OP_SHA256: u8 = 0xA8;
const OP_CLTV: u8 = 0xB1;
const OP_DROP: u8 = 0x75;
const OP_2: u8 = 0x52;

/// Bech32m HRPs per chain (src/kernel/chainparams.cpp).
pub fn hrp(chain: &str) -> Option<&'static str> {
    match chain {
        "main" => Some("btx"),
        "regtest" => Some("btxrt"),
        "test" => Some("tbtx"),
        _ => None,
    }
}

fn tagged(tag: &str, parts: &[&[u8]]) -> [u8; 32] {
    let t = Sha256::digest(tag.as_bytes());
    let mut h = Sha256::new();
    h.update(t);
    h.update(t);
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

fn push(out: &mut Vec<u8>, data: &[u8]) -> Result<(), Reject> {
    match u16::try_from(data.len()) {
        Ok(n @ 0..=75) => out.extend_from_slice(&n.to_le_bytes()[..1]),
        Ok(n @ 76..=0xFF) => out.extend_from_slice(&[0x4C, n.to_le_bytes()[0]]),
        Ok(n) => {
            out.push(0x4D);
            out.extend_from_slice(&n.to_le_bytes());
        }
        Err(_) => return Err(Reject("P2MR_PUSH")),
    }
    out.extend_from_slice(data);
    Ok(())
}

/// CScript << int64 for a positive number: OP_1..OP_16 for 1..16, else a minimal CScriptNum push.
fn number(out: &mut Vec<u8>, n: u32) -> Result<(), Reject> {
    if (1..=16).contains(&n) {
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
    push(out, &bytes)
}

fn checksig(out: &mut Vec<u8>, pubkey: &[u8]) -> Result<(), Reject> {
    let op = match pubkey.len() {
        MLDSA_SIZE => 0xBB,
        SLH_SIZE => 0xBC,
        _ => return Err(Reject("P2MR_KEY")),
    };
    push(out, pubkey)?;
    out.push(op);
    Ok(())
}

/// The claim leaf: reveals the 32-byte preimage of `hash32` and checks the claim key.
pub fn claim_leaf(hash32: &[u8], claim_pubkey: &[u8]) -> Result<Vec<u8>, Reject> {
    if hash32.len() != 32 {
        return Err(Reject("P2MR_HASH"));
    }
    let mut s = vec![OP_SIZE];
    number(&mut s, 32)?;
    s.extend_from_slice(&[OP_EQUALVERIFY, OP_SHA256]);
    push(&mut s, hash32)?;
    s.push(OP_EQUALVERIFY);
    checksig(&mut s, claim_pubkey)?;
    Ok(s)
}

/// The refund leaf: after block height (or time) `locktime`, the refund key can spend.
/// `locktime` must be 1 to 2^32-1.
pub fn refund_leaf(locktime: u64, refund_pubkey: &[u8]) -> Result<Vec<u8>, Reject> {
    let lt = u32::try_from(locktime)
        .ok()
        .filter(|l| *l >= 1)
        .ok_or(Reject("P2MR_LOCKTIME"))?;
    let mut s = Vec::new();
    number(&mut s, lt)?;
    s.extend_from_slice(&[OP_CLTV, OP_DROP]);
    checksig(&mut s, refund_pubkey)?;
    Ok(s)
}

fn compact(n: usize) -> Vec<u8> {
    match u16::try_from(n) {
        Ok(small @ 0..=0xFC) => small.to_le_bytes()[..1].to_vec(),
        Ok(mid) => [&[0xFD][..], &mid.to_le_bytes()].concat(),
        Err(_) => {
            let big = u32::try_from(n).unwrap_or(u32::MAX); // scripts here are far below 4 GiB
            [&[0xFE][..], &big.to_le_bytes()].concat()
        }
    }
}

/// TaggedHash("P2MRLeaf")(0xc2 || CompactSize(len) || script).
pub fn leaf_hash(script: &[u8]) -> [u8; 32] {
    tagged(
        "P2MRLeaf",
        &[&[LEAF_VERSION], &compact(script.len()), script],
    )
}

/// TaggedHash("P2MRBranch")(min(a, b) || max(a, b)).
pub fn branch_hash(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    tagged("P2MRBranch", &[lo, hi])
}

// ---------- the descriptor checksum (BIP 380) ----------
use crate::bech32::charset;

/// Witness v2 program to a bech32m address.
pub fn address(program: &[u8], hrp: &str) -> String {
    crate::bech32::segwit_address(2, program, hrp)
}

const INPUT_CHARSET: &str = concat!(
    "0123456789()[],'/*abcdefgh@:$%{}",
    "IJKLMNOPQRSTUVWXYZ&+-.;<=>?!^_|~",
    "ijklmnopqrstuvwxyzABCDEFGH`#\"\\ ",
);

fn desc_polymod(c: u64, val: u64) -> u64 {
    const GEN: [u64; 5] = [
        0xF5_DEE5_1989,
        0xA9_FDCA_3312,
        0x1B_AB10_E32D,
        0x37_06B1_677A,
        0x64_4D62_6FFD,
    ];
    let c0 = c >> 35;
    let mut c = ((c & 0x7_FFFF_FFFF) << 5) ^ val;
    for (i, g) in GEN.iter().enumerate() {
        if (c0 >> i) & 1 == 1 {
            c ^= g;
        }
    }
    c
}

/// BIP 380 descriptor checksum (8 characters).
pub fn descriptor_checksum(desc: &str) -> Result<String, Reject> {
    let (mut c, mut cls, mut count) = (1u64, 0u64, 0u32);
    for ch in desc.chars() {
        let pos = INPUT_CHARSET.find(ch).ok_or(Reject("P2MR_DESCRIPTOR"))? as u64;
        c = desc_polymod(c, pos & 31);
        cls = cls.wrapping_mul(3).wrapping_add(pos >> 5);
        count = count.wrapping_add(1);
        if count == 3 {
            c = desc_polymod(c, cls);
            cls = 0;
            count = 0;
        }
    }
    if count > 0 {
        c = desc_polymod(c, cls);
    }
    for _ in 0..8 {
        c = desc_polymod(c, 0);
    }
    c ^= 1;
    Ok([35u64, 30, 25, 20, 15, 10, 5, 0]
        .iter()
        .map(|s| charset(((c >> s) & 31) as u8))
        .collect())
}

// ---------- the HTLC ----------

/// The BTX lock for one set of swap terms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Htlc {
    /// Canonical descriptor with `#checksum`.
    pub descriptor: String,
    /// OP_2 <root>.
    pub script_pubkey: Vec<u8>,
    /// The P2MR merkle root (witness program).
    pub merkle_root: [u8; 32],
    /// The claim leaf script.
    pub claim_leaf: Vec<u8>,
    /// The refund leaf script.
    pub refund_leaf: Vec<u8>,
}

impl Htlc {
    /// The bech32m address for a chain's HRP (see [`hrp`]).
    pub fn address(&self, hrp: &str) -> String {
        address(&self.merkle_root, hrp)
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn key_text(pubkey: &[u8]) -> String {
    if pubkey.len() == MLDSA_SIZE {
        hex(pubkey)
    } else {
        format!("pk_slh({})", hex(pubkey))
    }
}

/// Since 0.2.4: a new lock takes SLH-DSA-128s keys only. Once BTX switches ML-DSA off, the
/// mempool refuses ML-DSA spends from 960 blocks before the disable height and blocks refuse them
/// from that height on, so a lock with an ML-DSA-44 key could no longer be claimed (claim key) or
/// refunded (refund key). Callers run this after the derivation succeeded, so every input that
/// 0.2.3 refused keeps its code. Reading an existing lock (a rescue file from 0.2.3) does not
/// call it.
pub fn check_new_lock_keys(claim_pubkey: &[u8], refund_pubkey: &[u8]) -> Result<(), Reject> {
    if claim_pubkey.len() == MLDSA_SIZE || refund_pubkey.len() == MLDSA_SIZE {
        return Err(Reject("P2MR_KEY_MLDSA"));
    }
    Ok(())
}

/// The BTX lock for these terms. Claim and refund key must differ.
pub fn htlc(
    hash32: &[u8],
    claim_pubkey: &[u8],
    refund_locktime: u64,
    refund_pubkey: &[u8],
) -> Result<Htlc, Reject> {
    if claim_pubkey == refund_pubkey {
        return Err(Reject("P2MR_KEY_REUSE"));
    }
    let claim = claim_leaf(hash32, claim_pubkey)?;
    let refund = refund_leaf(refund_locktime, refund_pubkey)?;
    let root = branch_hash(&leaf_hash(&claim), &leaf_hash(&refund));
    let text = format!(
        "mr(htlc_sha256({},{}),refund({},{}))",
        hex(hash32),
        key_text(claim_pubkey),
        refund_locktime,
        key_text(refund_pubkey)
    );
    let checksum = descriptor_checksum(&text)?;
    let mut script_pubkey = vec![OP_2, 32];
    script_pubkey.extend_from_slice(&root);
    Ok(Htlc {
        descriptor: format!("{text}#{checksum}"),
        script_pubkey,
        merkle_root: root,
        claim_leaf: claim,
        refund_leaf: refund,
    })
}
