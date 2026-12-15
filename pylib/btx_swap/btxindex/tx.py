"""Raw BTX transaction: txid and outputs, checked against btxd's serialization (17.11.2026).

btxd (`src/primitives/transaction.h`, SerializeTransaction) writes
  version(4) [0x00 flags] vin vout [witness if flags & 1] [shielded bundle if flags & 2] locktime(4)
and the txid is SHA256d of the same form without witness but WITH the shielded bundle
(`TX_NO_WITNESS_WITH_SHIELDED`): version [0x00 0x02 if a bundle] vin vout [bundle] locktime.
The bundle is not parsed; it is everything between the witness and the locktime.
"""

from __future__ import annotations

from dataclasses import dataclass
import hashlib

from btx_swap.protocol import reject

MAX_TX_BYTES = 4_000_000
MAX_ITEMS = 100_000


def sha256d(data: bytes) -> bytes:
    return hashlib.sha256(hashlib.sha256(data).digest()).digest()


def display(h: bytes) -> str:
    """Internal byte order to the hex form RPCs and indexes show (reversed)."""
    return h[::-1].hex()


@dataclass(frozen=True)
class TxOut:
    value: int
    script: bytes


@dataclass(frozen=True)
class ParsedTx:
    txid: str  # display hex
    outputs: tuple[TxOut, ...]
    stripped_size: int  # bytes hashed for the txid


class _Reader:
    def __init__(self, data: bytes) -> None:
        self.data, self.pos = data, 0

    def take(self, n: int) -> bytes:
        if n < 0 or self.pos + n > len(self.data):
            reject("INDEX_TX_FORMAT")
        out = self.data[self.pos : self.pos + n]
        self.pos += n
        return out

    def compact(self) -> int:
        first = self.take(1)[0]
        if first < 0xFD:
            return first
        size = {0xFD: 2, 0xFE: 4, 0xFF: 8}[first]
        value = int.from_bytes(self.take(size), "little")
        if value < {2: 0xFD, 4: 0x10000, 8: 0x100000000}[size]:
            reject("INDEX_TX_FORMAT")  # non-canonical length
        return value

    def count(self) -> int:
        n = self.compact()
        if n > MAX_ITEMS:
            reject("INDEX_TX_FORMAT")
        return n


def parse_tx(raw: bytes) -> ParsedTx:
    if not raw or len(raw) > MAX_TX_BYTES:
        reject("INDEX_TX_FORMAT")
    r = _Reader(raw)
    version = r.take(4)
    flags = 0
    if len(raw) > 6 and raw[4] == 0 and raw[5] != 0:
        r.take(2)
        flags = raw[5]
        if flags not in (1, 2, 3):
            reject("INDEX_TX_FORMAT")
    start_in = r.pos
    n_in = r.count()
    if n_in == 0:
        reject("INDEX_TX_FORMAT")
    for _ in range(n_in):
        r.take(36)
        r.take(r.count())
        r.take(4)
    n_out = r.count()
    outputs = []
    for _ in range(n_out):
        value = int.from_bytes(r.take(8), "little", signed=True)
        if value < 0:
            reject("INDEX_TX_FORMAT")
        outputs.append(TxOut(value, r.take(r.count())))
    body = raw[start_in : r.pos]
    if flags & 1:
        for _ in range(n_in):
            for _ in range(r.count()):
                r.take(r.count())
    if len(raw) - r.pos < 4:
        reject("INDEX_TX_FORMAT")
    bundle = raw[r.pos : len(raw) - 4]
    if bundle and not flags & 2:
        reject("INDEX_TX_FORMAT")  # trailing bytes
    if flags & 2 and not bundle:
        reject("INDEX_TX_FORMAT")
    locktime = raw[len(raw) - 4 :]
    stripped = version + (b"\x00\x02" if flags & 2 else b"") + body + bundle + locktime
    return ParsedTx(display(sha256d(stripped)), tuple(outputs), len(stripped))
