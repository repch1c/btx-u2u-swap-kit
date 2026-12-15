"""BTX block header and merkle branch (17.11.2026).

btxd (`src/primitives/block.h`): the header is a fixed 182 bytes,
  nVersion(4) hashPrevBlock(32) hashMerkleRoot(32) nTime(4) nBits(4) nNonce64(8)
  matmul_digest(32) matmul_dim(2) seed_a(32) seed_b(32),
the block hash is SHA256d of those 182 bytes, and the merkle tree is Bitcoin's
(`src/consensus/merkle.cpp`, SHA256d of pairs, the last one doubled).

Esplora's /tx/:txid/merkle-proof gives the sibling hashes in display (reversed) hex and the
transaction's position in the block. This module checks a branch against a header; whether the
header is on the heaviest chain is left to the quorum (proof of work is not checked).
"""

from __future__ import annotations

from collections.abc import Sequence

from btx_swap.btxindex.tx import display, sha256d
from btx_swap.protocol import reject

HEADER_SIZE = 182
MERKLE_ROOT = slice(36, 68)
MAX_BRANCH = 32


def header_hash(header: bytes) -> str:
    if len(header) != HEADER_SIZE:
        reject("INDEX_HEADER_FORMAT")
    return display(sha256d(header))


def branch_root(txid: str, branch: Sequence[str], pos: int) -> bytes:
    """The merkle root (internal byte order) a branch leads to from a txid (display hex)."""
    if len(branch) > MAX_BRANCH or not 0 <= pos < 2 ** len(branch) or pos >= 2**32:
        reject("INDEX_MERKLE_FORMAT")
    h = bytes.fromhex(txid)[::-1]
    for sibling in branch:
        s = bytes.fromhex(sibling)[::-1]
        h = sha256d(s + h) if pos & 1 else sha256d(h + s)
        pos >>= 1
    return h


def make_branch(txids: Sequence[str], pos: int) -> list[str]:
    """Esplora-style branch for txids[pos] of a block's txid list (labs and test vectors)."""
    if not 0 <= pos < len(txids):
        reject("INDEX_MERKLE_FORMAT")
    level = [bytes.fromhex(t)[::-1] for t in txids]
    branch = []
    while len(level) > 1:
        if len(level) % 2:
            level.append(level[-1])
        branch.append(display(level[pos ^ 1]))
        level = [sha256d(level[i] + level[i + 1]) for i in range(0, len(level), 2)]
        pos >>= 1
    return branch


def in_block(txid: str, branch: Sequence[str], pos: int, header: bytes) -> bool:
    if len(header) != HEADER_SIZE:
        reject("INDEX_HEADER_FORMAT")
    return branch_root(txid, branch, pos) == header[MERKLE_ROOT]
