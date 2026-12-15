//! BTX block header and merkle branch.
//!
//! btxd (`src/primitives/block.h`): the header is a fixed 182 bytes,
//!   nVersion(4) hashPrevBlock(32) hashMerkleRoot(32) nTime(4) nBits(4) nNonce64(8)
//!   matmul_digest(32) matmul_dim(2) seed_a(32) seed_b(32),
//! the block hash is SHA256d of those 182 bytes, and the merkle tree is Bitcoin's
//! (`src/consensus/merkle.cpp`, SHA256d of pairs, the last one doubled).
//!
//! Esplora's /tx/:txid/merkle-proof gives the sibling hashes in display (reversed) hex and the
//! transaction's position in the block. Whether the header is on the heaviest chain is left to
//! the quorum (proof of work is not checked).

use crate::tx::{display, sha256d};
use crate::Reject;

/// Size of a BTX block header.
pub const HEADER_SIZE: usize = 182;
/// Longest merkle branch accepted.
pub const MAX_BRANCH: usize = 32;
const MERKLE_ROOT: std::ops::Range<usize> = 36..68;

const HEADER_FORMAT: Reject = Reject("INDEX_HEADER_FORMAT");
const MERKLE_FORMAT: Reject = Reject("INDEX_MERKLE_FORMAT");

/// Display hex of a 32-byte hash in display hex, back to internal order.
pub(crate) fn internal(display_hex: &str) -> Result<[u8; 32], Reject> {
    let bytes = decode_hex(display_hex).ok_or(MERKLE_FORMAT)?;
    let mut out: [u8; 32] = bytes.try_into().map_err(|_| MERKLE_FORMAT)?;
    out.reverse();
    Ok(out)
}

/// Lowercase or uppercase hex to bytes; `None` on odd length or a non-hex character.
pub(crate) fn decode_hex(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    if b.len() % 2 != 0 {
        return None;
    }
    b.chunks_exact(2)
        .map(|p| {
            let hi = char::from(*p.first()?).to_digit(16)?;
            let lo = char::from(*p.get(1)?).to_digit(16)?;
            u8::try_from(hi.checked_mul(16)?.checked_add(lo)?).ok()
        })
        .collect()
}

/// The block hash (display hex) of a 182-byte header.
pub fn header_hash(header: &[u8]) -> Result<String, Reject> {
    if header.len() != HEADER_SIZE {
        return Err(HEADER_FORMAT);
    }
    Ok(display(&sha256d(header)))
}

fn pair(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    let mut buf = [0u8; 64];
    let (left, right) = buf.split_at_mut(32);
    left.copy_from_slice(a);
    right.copy_from_slice(b);
    sha256d(&buf)
}

/// The merkle root (internal byte order) a branch leads to from a txid (display hex).
/// `pos` must be below `2^len(branch)` and below `2^32`.
pub fn branch_root(txid: &str, branch: &[String], pos: i128) -> Result<[u8; 32], Reject> {
    if branch.len() > MAX_BRANCH
        || pos < 0
        || pos >= (1i128 << branch.len())
        || pos >= (1i128 << 32)
    {
        return Err(MERKLE_FORMAT);
    }
    let mut pos = pos;
    let mut h = internal(txid)?;
    for sibling in branch {
        let s = internal(sibling)?;
        h = if pos & 1 == 1 {
            pair(&s, &h)
        } else {
            pair(&h, &s)
        };
        pos >>= 1;
    }
    Ok(h)
}

/// Esplora-style branch for `txids[pos]` of a block's txid list (labs and test vectors).
pub fn make_branch(txids: &[String], pos: usize) -> Result<Vec<String>, Reject> {
    if pos >= txids.len() {
        return Err(MERKLE_FORMAT);
    }
    let mut level = txids
        .iter()
        .map(|t| internal(t))
        .collect::<Result<Vec<_>, _>>()?;
    let mut pos = pos;
    let mut branch = Vec::new();
    while level.len() > 1 {
        if level.len() % 2 == 1 {
            let last = *level.last().ok_or(MERKLE_FORMAT)?;
            level.push(last);
        }
        branch.push(display(level.get(pos ^ 1).ok_or(MERKLE_FORMAT)?));
        level = level
            .chunks_exact(2)
            .map(|p| match p {
                [a, b] => pair(a, b),
                _ => [0u8; 32], // unreachable: chunks_exact(2) on an even-length list
            })
            .collect();
        pos >>= 1;
    }
    Ok(branch)
}

/// Does the branch lead from `txid` to the merkle root in `header`?
pub fn in_block(txid: &str, branch: &[String], pos: i128, header: &[u8]) -> Result<bool, Reject> {
    if header.len() != HEADER_SIZE {
        return Err(HEADER_FORMAT);
    }
    let root = header.get(MERKLE_ROOT).ok_or(HEADER_FORMAT)?;
    Ok(branch_root(txid, branch, pos)?.as_slice() == root)
}
