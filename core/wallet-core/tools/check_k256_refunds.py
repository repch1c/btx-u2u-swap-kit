"""Cross-check: refunds built by the crate and signed with k256 must verify with SwapNet + cryptography
(19.11.2026; since 27.11. the crate only gives the sighash, refcheck signs as the wallet would).

For every refund case in tests/lightwallet/rescue_vectors.json and some extra fees and destinations,
the Rust binary `refcheck` builds and signs the refund with k256. Python then decodes it with SwapNet's
Transaction, recomputes the BIP143 sighash, and verifies the signature with `cryptography`.

Run with the lab venv (it has cryptography):
  BTX_SwapNet_lab/.venv/bin/python -I wallet-core/tools/check_k256_refunds.py <devtree> <lab>
"""

from __future__ import annotations

import json
from pathlib import Path
import random
import subprocess
import sys

DEVTREE, LAB = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
sys.path.insert(0, str(LAB / "btx" / "contrib" / "swapnet"))
from cryptography.exceptions import InvalidSignature  # noqa: E402
from cryptography.hazmat.primitives import hashes  # noqa: E402
from cryptography.hazmat.primitives.asymmetric import ec, utils  # noqa: E402
from swapnet import bitcoin as btc  # noqa: E402

vec = json.loads((DEVTREE / "tests/lightwallet/rescue_vectors.json").read_text())
files = {c["name"]: c["file"] for c in vec["valid"]}
keys = {k["pub"]: k["priv"] for k in vec["keys"]}  # the wallet's keys
rng = random.Random(7)
jobs = []
for c in vec["btc_refunds"]:
    for k in range(10):
        fee = c["fee"] if k == 0 else rng.randint(200, 20_000)
        dest = c["destination"] if k == 0 else (bytes([0, 20]) + rng.randbytes(20)).hex()
        f = files[c["file"]]
        jobs.append({"op": "refund", "file": f, "destination": dest, "fee": fee, "priv": keys[f["btc"]["refund_pub"]]})
exe = DEVTREE / "wallet-core/target/debug/refcheck"
out = subprocess.run(
    [exe],
    input="\n".join(json.dumps(j) for j in jobs) + "\n",
    capture_output=True,
    text=True,
    check=True,
).stdout.splitlines()
ok = bad = 0
for j, line in zip(jobs, out, strict=True):
    r = json.loads(line)
    b = j["file"]["btc"]
    tx = btc.Transaction.decode(bytes.fromhex(r["tx"]))
    sig, empty, script = tx.inputs[0].witness
    digest = btc.Transaction(tx.inputs, tx.outputs, tx.locktime, tx.version).sighash_all(
        0, bytes.fromhex(b["script"]), b["funding"]["value"]
    )
    pub = ec.EllipticCurvePublicKey.from_encoded_point(
        ec.SECP256K1(), bytes.fromhex(b["refund_pub"])
    )
    try:
        pub.verify(sig[:-1], digest, ec.ECDSA(utils.Prehashed(hashes.SHA256())))
        good = (
            sig[-1] == 1
            and empty == b""
            and script.hex() == b["script"]
            and tx.locktime == b["refund_height"]
            and tx.outputs[0].atoms == b["funding"]["value"] - j["fee"]
            and tx.outputs[0].script.hex() == j["destination"]
        )
    except InvalidSignature:
        good = False
    ok, bad = ok + good, bad + (not good)
print(f"{ok + bad} refunds signed by k256, {ok} verified by cryptography, {bad} failed")
sys.exit(1 if bad else 0)
