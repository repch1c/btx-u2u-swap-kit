"""Differential test, part 2: transaction parser and P2MR derivation, Rust vs. Python (19.11.2026).

  - tx: the regtest transactions from tests/btxindex/vectors.json and tests built here (legacy,
    segwit, shielded flag), then random byte flips, inserts, deletes and truncations;
  - htlc: random hashes, ML-DSA-44 / SLH-DSA-128s sized keys (random bytes; derivation does not
    check the key, btxd does not either) and locktimes around every CScriptNum edge, plus bad sizes.

Run from the devtree:  .venv/bin/python wallet-core/tools/diff_python_tx_p2mr.py [N] [SEED]
"""

from __future__ import annotations

import json
from pathlib import Path
import random
import subprocess
import sys
from typing import Any

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "src"))

from btx_swap.btxindex.tx import parse_tx  # noqa: E402
from btx_swap.lightwallet.p2mr import htlc  # noqa: E402
from btx_swap.protocol import ProtocolError  # noqa: E402

VEC = json.loads((ROOT / "tests/btxindex/vectors.json").read_text())
EDGES = [
    1,
    16,
    17,
    127,
    128,
    255,
    256,
    32767,
    32768,
    65535,
    65536,
    8388607,
    8388608,
    2**31 - 1,
    2**31,
    2**32 - 1,
]


def cs(n: int) -> bytes:
    return bytes([n]) if n < 0xFD else b"\xfd" + n.to_bytes(2, "little")


def built(rng: random.Random) -> bytes:
    flags = rng.choice([0, 1, 2, 3])
    n_in, n_out = rng.randint(1, 3), rng.randint(0, 3)
    vin = cs(n_in) + b"".join(
        rng.randbytes(36) + cs(k := rng.randint(0, 5)) + rng.randbytes(k) + rng.randbytes(4)
        for _ in range(n_in)
    )
    vout = cs(n_out) + b"".join(
        rng.randint(0, 2**40).to_bytes(8, "little") + cs(k := rng.randint(0, 40)) + rng.randbytes(k)
        for _ in range(n_out)
    )
    wit = b"".join(
        cs(m := rng.randint(0, 2))
        + b"".join(cs(k := rng.randint(0, 9)) + rng.randbytes(k) for _ in range(m))
        for _ in range(n_in)
    )
    head = rng.randbytes(4) + (bytes([0, flags]) if flags else b"")
    return (
        head
        + vin
        + vout
        + (wit if flags & 1 else b"")
        + (rng.randbytes(rng.randint(1, 30)) if flags & 2 else b"")
        + rng.randbytes(4)
    )


def corrupt(raw: bytes, rng: random.Random) -> bytes:
    b = bytearray(raw)
    for _ in range(rng.randint(1, 3)):
        roll = rng.random()
        if not b:
            break
        i = rng.randrange(len(b))
        if roll < 0.5:
            b[i] = rng.randrange(256)
        elif roll < 0.7:
            b.insert(i, rng.randrange(256))
        elif roll < 0.85:
            del b[i]
        else:
            del b[i:]
    return bytes(b)


def py_tx(raw: bytes) -> dict[str, Any]:
    try:
        p = parse_tx(raw)
    except ProtocolError as e:
        return {"error": str(e)}
    return {
        "txid": p.txid,
        "stripped_size": p.stripped_size,
        "outputs": [[o.value, o.script.hex()] for o in p.outputs],
    }


def py_htlc(c: dict[str, Any]) -> dict[str, Any]:
    try:
        h = htlc(
            bytes.fromhex(c["hash"]),
            bytes.fromhex(c["claim"]),
            c["locktime"],
            bytes.fromhex(c["refund"]),
        )
    except ProtocolError as e:
        return {"error": str(e)}
    return {
        "descriptor": h.descriptor,
        "script_pubkey": h.script_pubkey.hex(),
        "address": h.address(c["hrp"]),
    }


def main() -> int:
    n = int(sys.argv[1]) if len(sys.argv) > 1 else 5000
    rng = random.Random(int(sys.argv[2]) if len(sys.argv) > 2 else 20261119)
    seeds = [bytes.fromhex(VEC["blobs"]["tx"]), bytes.fromhex(VEC["blobs"]["other_tx"])]
    jobs: list[dict[str, Any]] = []
    for i in range(n):
        base = rng.choice(seeds) if i % 2 else built(rng)
        raw = base if rng.random() < 0.2 else corrupt(base, rng)
        jobs.append({"op": "tx", "hex": raw.hex()})
    for _ in range(n // 5):
        size = lambda: rng.choice([1312, 1312, 32, 32, 0, 31, 33, 1311])  # noqa: E731
        claim = rng.randbytes(size())
        refund = claim if rng.random() < 0.03 else rng.randbytes(size())
        lt = rng.choice(EDGES + [0, 2**32, rng.randint(1, 2**32 - 1)])
        lt = max(0, lt + rng.choice([0, 0, 0, -1, 1]))
        jobs.append(
            {
                "op": "htlc",
                "hash": rng.randbytes(rng.choice([32, 32, 32, 31])).hex(),
                "claim": claim.hex(),
                "locktime": lt,
                "refund": refund.hex(),
                "hrp": rng.choice(["btx", "btxrt", "tbtx"]),
            }
        )
    exe = ROOT / "wallet-core/target/debug/refcheck"
    out = subprocess.run(
        [exe],
        input="\n".join(json.dumps(j) for j in jobs) + "\n",
        capture_output=True,
        text=True,
        check=True,
    ).stdout.splitlines()
    assert len(out) == len(jobs)
    bad, stats = 0, {"tx_ok": 0, "tx_err": 0, "htlc_ok": 0, "htlc_err": 0}
    for j, r in zip(jobs, out):
        p = py_tx(bytes.fromhex(j["hex"])) if j["op"] == "tx" else py_htlc(j)
        stats[j["op"] + ("_err" if "error" in p else "_ok")] += 1
        if p != json.loads(r):
            bad += 1
            if bad <= 5:
                print("MISMATCH", json.dumps(j)[:300], "\n  py:", p, "\n  rs:", r[:300])
    print(f"{len(jobs)} jobs, {bad} mismatches; {stats}")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
