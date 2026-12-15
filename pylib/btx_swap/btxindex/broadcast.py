"""Send a signed BTX transaction through several independent indexes (rule 2 of the #706 comment,
17.11.2026).

A claim carries the swap secret. Sent only to an index the maker controls, the maker could learn
the secret, drop the claim and take the other leg. So the wallet sends it ONLY after the index
quorum allowed the lock, and then to EVERY configured index (Esplora `POST /tx`, body: raw hex),
never to a single endpoint and never to one the maker named. The txid is computed here from the
raw transaction; an index that answers another txid is noted, not believed.

`accepted` means: at least one index answered the computed txid or said it already knows the
transaction. Whether it confirms is the quorum's question again (`quorum.decide` on the claim).
"""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass
import re
import urllib.error
import urllib.request

from btx_swap.btxindex.esplora import USER_AGENT, EsploraIndex
from btx_swap.btxindex.tx import parse_tx
from btx_swap.protocol import reject

HEX = re.compile(r"(?:[0-9a-f]{2})+")
HEX64 = re.compile(r"[0-9a-f]{64}")
ANSWER_MAX = 4096
ALREADY = (
    "already in block chain",
    "txn-already-known",
    "txn-already-in-mempool",
    "already known",
)


@dataclass(frozen=True)
class Sent:
    operator: str
    outcome: str  # ACCEPTED KNOWN REFUSED WRONG_TXID UNAVAILABLE
    detail: str = ""  # short; never the index's text beyond a status code


@dataclass(frozen=True)
class Broadcast:
    txid: str
    accepted: bool
    results: tuple[Sent, ...]


def _post(ix: EsploraIndex, raw_hex: str, txid: str) -> Sent:
    req = urllib.request.Request(
        ix.base + "/tx",
        data=raw_hex.encode("ascii"),
        headers={"User-Agent": USER_AGENT, "Content-Type": "text/plain"},
        method="POST",
    )
    try:
        with ix.opener.open(req, timeout=ix.timeout) as resp:
            body: bytes = resp.read(ANSWER_MAX)
    except urllib.error.HTTPError as e:
        text = e.read(ANSWER_MAX).decode("ascii", "replace").lower()
        if any(a in text for a in ALREADY):
            return Sent(ix.operator, "KNOWN", f"HTTP {e.code}")
        if e.code in (408, 425, 429) or e.code >= 500:
            return Sent(ix.operator, "UNAVAILABLE", f"HTTP {e.code}")
        return Sent(ix.operator, "REFUSED", f"HTTP {e.code}")
    except (urllib.error.URLError, OSError, ValueError):
        return Sent(ix.operator, "UNAVAILABLE", "unreachable")
    answer = body.decode("ascii", "replace").strip().lower()
    if answer == txid:
        return Sent(ix.operator, "ACCEPTED")
    if HEX64.fullmatch(answer):
        return Sent(ix.operator, "WRONG_TXID")
    return Sent(ix.operator, "REFUSED", "no txid")


def broadcast(indexes: Sequence[EsploraIndex], raw_hex: str) -> Broadcast:
    """Send to every index, in the given order, without stopping at the first that took it."""
    operators = [ix.operator for ix in indexes]
    if len(indexes) < 2 or len(set(operators)) != len(operators):
        reject("INDEX_QUORUM_CONFIG")
    if not HEX.fullmatch(raw_hex):
        reject("INDEX_TX_FORMAT")
    txid = parse_tx(bytes.fromhex(raw_hex)).txid
    results = tuple(_post(ix, raw_hex, txid) for ix in indexes)
    accepted = any(r.outcome in ("ACCEPTED", "KNOWN") for r in results)
    return Broadcast(txid, accepted, results)
