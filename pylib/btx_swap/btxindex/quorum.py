"""Is a BTX lock real enough to claim? One vote per index operator, then a strict quorum
(17.11.2026, PLAN_RICHTUNG_A A2; rule 1 of the #706 comment).

`judge` checks one operator's answer on its own. Every fact that can be proven is proven here:
  - the raw transaction hashes to the requested txid (else INVALID: the index lies or is broken);
  - its output `vout` pays exactly the expected script and at least `min_value` (else
    WRONG_OUTPUT: the transaction is authentic, so one index suffices to refuse the lock);
  - the output is not spent (SPENT: the maker may have refunded already);
  - a confirmation names a block, and the index's own block at that height is the same block (else
    STALE); an index that offers a proof (17.11.2026: not every index serves /merkle-proof and
    /header, e.g. the Byron Bay index) must offer a complete one: the 182-byte header hashes to the
    block hash and the merkle branch leads from the txid to its merkle root (else INVALID);
  - the index's tip is not below that block.
What cannot be proven without proof of work is that the block is on the heaviest chain and how
deep it is. `decide` takes that from at least `quorum` different operators:
  - any INVALID, WRONG_OUTPUT or SPENT vote refuses (a liar can delay, not steal);
  - all confirming operators must name the same block and height (else LOCK_DISAGREE);
  - an index that has reached that height but says "not found", "unconfirmed" or names another
    block there contradicts the others: LOCK_DISAGREE (an index below that height is behind and
    does not count);
  - at least `quorum` operators must confirm (LOCK_QUORUM), at least one of them with a valid proof
    of inclusion (LOCK_UNPROVEN): the proof fixes the transaction to the block, the other operators
    attest that this block is in their best chain at that height; and the SMALLEST depth among
    them must reach `min_depth` (LOCK_TOO_SHALLOW). An index that inflates its tip cannot deepen
    the lock.
Only LOCK_OK allows the claim. Every other code means: do not claim now, ask again later; the
wallet's refund deadline still protects the BTC.
"""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass, replace
import re
from typing import Any

from btx_swap.btxindex.proof import header_hash, in_block
from btx_swap.btxindex.tx import parse_tx
from btx_swap.protocol import ProtocolError, reject

HEX64 = re.compile(r"[0-9a-f]{64}")
HEX = re.compile(r"(?:[0-9a-f]{2})*")
MAX_DEPTH = 1_000_000


@dataclass(frozen=True)
class LockRequest:
    txid: str  # display hex, as the maker reported it (untrusted, only used to look up)
    vout: int
    script_hex: str  # the HTLC output script the wallet derived itself
    min_value: int  # atoms
    min_depth: int

    def __post_init__(self) -> None:
        if not HEX64.fullmatch(self.txid) or not HEX.fullmatch(self.script_hex):
            reject("INDEX_REQUEST")
        if not self.script_hex or type(self.vout) is not int or self.vout < 0:
            reject("INDEX_REQUEST")
        if type(self.min_value) is not int or self.min_value <= 0:
            reject("INDEX_REQUEST")
        if type(self.min_depth) is not int or not 1 <= self.min_depth <= MAX_DEPTH:
            reject("INDEX_REQUEST")


@dataclass(frozen=True)
class Observation:
    """What one operator's index answered, as fetched (Esplora JSON and text bodies).
    tx_hex None: the index does not know the transaction (HTTP 404)."""

    operator: str
    tip_height: Any
    tx_hex: Any = None
    status: Any = None  # /tx/:txid/status
    outspend: Any = None  # /tx/:txid/outspend/:vout
    merkle: Any = None  # /tx/:txid/merkle-proof
    header_hex: Any = None  # /block/:hash/header
    hash_at_height: Any = None  # /block-height/:height


@dataclass(frozen=True)
class Unavailable:
    operator: str
    reason: str  # short, never a URL or token


@dataclass(frozen=True)
class Vote:
    operator: str
    outcome: str  # CONFIRMED UNCONFIRMED NOT_FOUND SPENT WRONG_OUTPUT STALE INVALID UNAVAILABLE
    tip: int | None = None
    block_hash: str | None = None
    height: int | None = None
    detail: str = ""
    proven: bool = False  # this index proved the inclusion (header + merkle branch)


@dataclass(frozen=True)
class Verdict:
    ok: bool
    code: str
    votes: tuple[Vote, ...]
    block_hash: str | None = None
    height: int | None = None
    depth: int = 0
    # The HIGHEST tip any answering index reported (17.11.2026). A wallet's deadline rule uses this,
    # never the lowest: an index that under-reports the tip could make it claim too late.
    tip_max: int | None = None


def _height(value: Any) -> int | None:
    return value if type(value) is int and 0 <= value <= 2**31 else None


def judge(req: LockRequest, obs: Observation | Unavailable) -> Vote:
    op = obs.operator
    if isinstance(obs, Unavailable):
        return Vote(op, "UNAVAILABLE", detail=obs.reason[:80])
    tip = _height(obs.tip_height)
    if tip is None:
        return Vote(op, "INVALID", detail="tip")
    if obs.tx_hex is None:
        return Vote(op, "NOT_FOUND", tip)
    if not isinstance(obs.tx_hex, str) or not HEX.fullmatch(obs.tx_hex):
        return Vote(op, "INVALID", tip, detail="tx hex")
    try:
        tx = parse_tx(bytes.fromhex(obs.tx_hex))
    except ProtocolError:
        return Vote(op, "INVALID", tip, detail="tx format")
    if tx.txid != req.txid:
        return Vote(op, "INVALID", tip, detail="txid")
    if tx.stripped_size == 64:
        return Vote(op, "INVALID", tip, detail="64-byte tx")  # merkle ambiguity (CVE-2017-12842)
    if req.vout >= len(tx.outputs):
        return Vote(op, "WRONG_OUTPUT", tip, detail="no such output")
    out = tx.outputs[req.vout]
    if out.script.hex() != req.script_hex:
        return Vote(op, "WRONG_OUTPUT", tip, detail="script")
    if out.value < req.min_value:
        return Vote(op, "WRONG_OUTPUT", tip, detail="value")
    spend = obs.outspend
    if not isinstance(spend, dict) or type(spend.get("spent")) is not bool:
        return Vote(op, "INVALID", tip, detail="outspend")
    if spend["spent"]:
        return Vote(op, "SPENT", tip)
    status = obs.status
    if not isinstance(status, dict) or type(status.get("confirmed")) is not bool:
        return Vote(op, "INVALID", tip, detail="status")
    if not status["confirmed"]:
        return Vote(op, "UNCONFIRMED", tip)
    height, block = _height(status.get("block_height")), status.get("block_hash")
    if height is None or not isinstance(block, str) or not HEX64.fullmatch(block):
        return Vote(op, "INVALID", tip, detail="status")
    if tip < height:
        return Vote(op, "INVALID", tip, detail="tip below block")
    proven = obs.merkle is not None or obs.header_hex is not None
    if proven:
        vote = _proof(obs, tx.txid, tip, block, height)
        if vote is not None:
            return vote
    if obs.hash_at_height != block:
        return Vote(op, "STALE", tip, block, height)  # not in this index's own best chain
    return Vote(op, "CONFIRMED", tip, block, height, proven=proven)


def _proof(obs: Observation, txid: str, tip: int, block: str, height: int) -> Vote | None:
    """An index that offers a proof must offer a complete and valid one (else INVALID)."""
    op = obs.operator
    proof = obs.merkle
    # strict int (19.11.2026, Rust port): 111.0 or True must not pass as height 111 / 1
    if not isinstance(proof, dict) or _height(proof.get("block_height")) != height:
        return Vote(op, "INVALID", tip, detail="merkle")
    branch, pos = proof.get("merkle"), proof.get("pos")
    if not isinstance(branch, list) or not all(
        isinstance(b, str) and HEX64.fullmatch(b) for b in branch
    ):
        return Vote(op, "INVALID", tip, detail="merkle")
    if type(pos) is not int:
        return Vote(op, "INVALID", tip, detail="merkle")
    if not isinstance(obs.header_hex, str) or not HEX.fullmatch(obs.header_hex):
        return Vote(op, "INVALID", tip, detail="header")
    header = bytes.fromhex(obs.header_hex)
    try:
        if header_hash(header) != block or not in_block(txid, branch, pos, header):
            return Vote(op, "INVALID", tip, detail="proof")
    except ProtocolError:
        return Vote(op, "INVALID", tip, detail="proof")
    return None


def decide(
    req: LockRequest, answers: Sequence[Observation | Unavailable], quorum: int = 2
) -> Verdict:
    verdict = _decide(req, answers, quorum)
    tips = [v.tip for v in verdict.votes if v.tip is not None]
    return replace(verdict, tip_max=max(tips) if tips else None)


def _decide(req: LockRequest, answers: Sequence[Observation | Unavailable], quorum: int) -> Verdict:
    operators = [a.operator for a in answers]
    if quorum < 2 or len(set(operators)) != len(operators) or len(operators) < quorum:
        reject("INDEX_QUORUM_CONFIG")
    if not all(isinstance(o, str) and o for o in operators):
        reject("INDEX_QUORUM_CONFIG")
    votes = tuple(judge(req, a) for a in answers)
    kinds = {v.outcome for v in votes}
    for code, kind in (
        ("LOCK_INDEX_INVALID", "INVALID"),
        ("LOCK_WRONG_OUTPUT", "WRONG_OUTPUT"),
        ("LOCK_SPENT", "SPENT"),
    ):
        if kind in kinds:
            return Verdict(False, code, votes)
    confirmed = [v for v in votes if v.outcome == "CONFIRMED"]
    if not confirmed:
        code = "LOCK_UNAVAILABLE" if kinds == {"UNAVAILABLE"} else "LOCK_NOT_CONFIRMED"
        return Verdict(False, code, votes)
    blocks = {(v.block_hash, v.height) for v in confirmed}
    if len(blocks) != 1:
        return Verdict(False, "LOCK_DISAGREE", votes)
    ((block, height),) = blocks
    assert height is not None
    for v in votes:
        if v.outcome in ("NOT_FOUND", "UNCONFIRMED", "STALE") and v.tip is not None:
            if v.tip >= height:
                return Verdict(False, "LOCK_DISAGREE", votes, block, height)
    depth = min(v.tip for v in confirmed if v.tip is not None) - height + 1
    if len(confirmed) < quorum:
        return Verdict(False, "LOCK_QUORUM", votes, block, height, depth)
    if not any(v.proven for v in confirmed):
        return Verdict(False, "LOCK_UNPROVEN", votes, block, height, depth)
    if depth < req.min_depth:
        return Verdict(False, "LOCK_TOO_SHALLOW", votes, block, height, depth)
    return Verdict(True, "LOCK_OK", votes, block, height, depth)
