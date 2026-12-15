"""BTC claim vectors from SwapNet's own code (11.12.2026).

SwapNet's `build_spend` with a secret is the reference for the maker's BTC claim. This tool builds
claims with it from fixed keys, secrets, heights, fees and destinations, and writes
tests/lightwallet/btc_claim_vectors.json:
  claims:  script parts, funding, fee, destination, SwapNet's sighash, signature and raw claim tx;
  scripts_refused: scripts SwapNet's `parse_htlc_script` refuses (the crate must refuse them too).
Deterministic: fixed private keys; ECDSA nonces from `cryptography` are random, so the
signatures differ per run, but the crate must accept any valid one and rebuild the same tx.

  BTX_SwapNet_lab/.venv/bin/python -I wallet-core/tools/make_btc_claim_vectors.py <devtree> <btx tree>
"""
from __future__ import annotations

import hashlib
import json
from pathlib import Path
import sys

DEVTREE, BTX = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
sys.path.insert(0, str(BTX / "contrib" / "swapnet"))
from cryptography.hazmat.primitives.asymmetric import ec  # noqa: E402
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat  # noqa: E402
from swapnet import bitcoin as btc  # noqa: E402
from swapnet.errors import SwapError  # noqa: E402


def key(n: int):
    k = ec.derive_private_key(n, ec.SECP256K1())
    return k, k.public_key().public_bytes(Encoding.X962, PublicFormat.CompressedPoint)


def secret(n: int) -> bytes:
    return hashlib.sha256(b"btc-claim-vector-%d" % n).digest()


HEIGHTS = [1, 16, 17, 127, 128, 255, 256, 32767, 32768, 65535, 8388607, 8388608, 499999999]
FEES = [1, 141, 999, 5000]
DESTS = [
    bytes.fromhex("0014") + bytes(range(20)),                      # P2WPKH
    bytes.fromhex("0020") + bytes(range(32)),                      # P2WSH
    bytes.fromhex("5120") + bytes(range(1, 33)),                   # P2TR
    bytes.fromhex("76a914") + bytes(range(20)) + bytes.fromhex("88ac"),  # P2PKH
]
claims = []
for i, height in enumerate(HEIGHTS):
    claim_key, claim_pub = key(1000 + i)
    _, refund_pub = key(2000 + i)
    s = secret(i)
    h = hashlib.sha256(s).hexdigest()
    script = btc.htlc_script(h, claim_pub, refund_pub, height)
    txid = hashlib.sha256(b"funding-%d" % i).hexdigest()
    vout = [0, 1, 7, 4294967295][i % 4]
    amount = [1_000 + 5000 + 1, 10_000_000, 2_100_000_000_000_000, 123_456_789][i % 4]
    fee = FEES[i % 4]
    dest = DESTS[i % 4]
    tx = btc.build_spend(txid, vout, amount, fee, dest, script, claim_key, secret=s, expected_pubkey=claim_pub)
    sighash = btc.Transaction([btc.TxInput(txid, vout)], [btc.TxOutput(amount - fee, dest)], 0).sighash_all(0, script, amount)
    claims.append({
        "name": f"claim_h{height}",
        "hash": h, "claim_pub": claim_pub.hex(), "refund_pub": refund_pub.hex(), "refund_height": height,
        "script": script.hex(), "txid": txid, "vout": vout, "amount": str(amount), "fee": str(fee),
        "destination": dest.hex(), "secret": s.hex(), "sighash": sighash.hex(),
        "signature": tx.inputs[0].witness[0].hex(), "tx": tx.encode().hex(), "claim_txid": tx.txid,
    })

# refunds of the same scripts, SwapNet's build_spend with refund_height (the maker's refund of its lock)
refunds = []
for i, height in enumerate(HEIGHTS):
    c = claims[i]
    refund_key, refund_pub = key(2000 + i)
    script = bytes.fromhex(c["script"])
    amount, fee, dest = int(c["amount"]), int(FEES[(i + 1) % 4]), DESTS[(i + 1) % 4]
    tx = btc.build_spend(c["txid"], c["vout"], amount, fee, dest, script, refund_key, refund_height=height,
                         expected_pubkey=refund_pub)
    sighash = btc.Transaction([btc.TxInput(c["txid"], c["vout"])], [btc.TxOutput(amount - fee, dest)],
                              height).sighash_all(0, script, amount)
    refunds.append({"name": f"refund_h{height}", "script": c["script"], "refund_pub": refund_pub.hex(),
                    "refund_height": height, "txid": c["txid"], "vout": c["vout"], "amount": str(amount),
                    "fee": str(fee), "destination": dest.hex(), "sighash": sighash.hex(),
                    "signature": tx.inputs[0].witness[0].hex(), "tx": tx.encode().hex(), "refund_txid": tx.txid})

base = bytes.fromhex(claims[3]["script"])  # height 127, one-byte push
refused = {
    "empty": b"",
    "truncated": base[:-1],
    "trailing_byte": base + b"\x00",
    "wrong_first_op": b"\x64" + base[1:],
    "wrong_hash_op": base[:5] + b"\xa9" + base[6:],
    "nonminimal_height_push": base[:76] + b"\x02\x7f\x00" + base[78:],
    "negative_height": base[:76] + b"\x01\x80" + base[78:],
    "height_as_op0": base[:76] + b"\x00" + base[78:],
    "claim_key_prefix_04": base[:41] + b"\x04" + base[42:],
    "missing_cltv": base[:78] + b"\xb2" + base[79:],
    "wrong_end_op": base[:-1] + b"\x00",              # same length, only the rebuild sees it
    "refund_checksigverify": base[:-2] + b"\xad\x68",  # same length
}
refused["same_keys"] = base[:81] + base[41:74] + base[114:]  # claim key == refund key
out_refused = []
for name, raw in refused.items():
    try:
        btc.parse_htlc_script(raw)
        raise SystemExit(f"SwapNet accepts refused script {name}")
    except SwapError:
        pass
    out_refused.append({"name": name, "script": raw.hex()})

path = DEVTREE / "tests/lightwallet/btc_claim_vectors.json"
path.write_text(json.dumps({"source": "SwapNet contrib/swapnet/swapnet/bitcoin.py build_spend/parse_htlc_script",
                            "claims": claims, "refunds": refunds, "scripts_refused": out_refused}, indent=1) + "\n")
print(f"{len(claims)} claims, {len(refunds)} refunds, {len(out_refused)} refused scripts -> {path}")
