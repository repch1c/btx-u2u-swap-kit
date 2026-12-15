"""Differential test (core 0.2.5): the Python reference's key profile and ML-DSA switch-off guard
(btx_swap.lightwallet.p2mr) against the native Rust binding (target/release/call_native), on random
chain states, refund heights and keys around every edge. Same answer, or the same refusal code.

Run from the devtree (after cargo build --release -p btx-swap-core-js in wallet-core):
  .venv/bin/python wallet-core/tools/diff_python_guard.py [count] [seed]
"""

from __future__ import annotations

import json
import random
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "src"))

from btx_swap.lightwallet import p2mr  # noqa: E402
from btx_swap.protocol import ProtocolError  # noqa: E402

NATIVE = ROOT / "wallet-core" / "target" / "release" / "call_native"


def code(f) -> str:
    try:
        f()
    except ProtocolError as e:
        return str(e)
    return "OK"


def main() -> int:
    count = int(sys.argv[1]) if len(sys.argv) > 1 else 20000
    rnd = random.Random(int(sys.argv[2]) if len(sys.argv) > 2 else 1125)
    vec = json.loads((ROOT / "tests" / "lightwallet" / "p2mr_btxd_vectors.json").read_text())
    keys = [(c["claim_pubkey"], c["refund_pubkey"], c["hash"]) for c in vec["cases"] if "error" not in c]

    def state():
        r = rnd.random()
        if r < 0.1:
            return None
        if r < 0.15:
            return rnd.choice(["x", 1, [], {"tip_height": 1}, {"tipHeight": 1, "mldsa_disable_height": None},
                               {"tip_height": 1, "mldsa_disable_height": None, "margin_blocks": None}])
        d = rnd.choice([None, None, 1, 959, 960, 961, rnd.randrange(1000, 6000), 2**31 - 2, 2**31 - 1, 0])
        s = {"tip_height": rnd.choice([0, rnd.randrange(6000), 2**31 - 1, 2**31]),
             "mldsa_disable_height": d}
        if rnd.random() < 0.5:
            s["margin_blocks"] = rnd.choice([0, 1, 144, 10000, 10001, rnd.randrange(400)])
        return s

    reqs, want = [], []
    for _ in range(count):
        cs = state()
        if rnd.random() < 0.5:
            act = rnd.choice(["new_lock", "reveal"])
            t = rnd.choice([1, rnd.randrange(1, 6000), 499_999_999, 500_000_000])
            reqs.append({"cmd": "mldsa_guard", "act": act, "refund_height": t, "chain_state": cs})

            def py(cs=cs, act=act, t=t):
                s = p2mr.ChainState.from_json(cs)
                (p2mr.check_new_lock(s, t) if act == "new_lock" else p2mr.check_reveal(s))
            want.append(code(py))
        else:
            claim, refund, h = rnd.choice(keys)
            prof = rnd.choice(["ml-dsa-44", "ml-dsa-44", "slh-dsa-128s", "mldsa"])
            t = rnd.choice([rnd.randrange(1, 6000), 499_999_999, 500_000_000, 2**32 - 1])
            reqs.append({"cmd": "p2mr_htlc", "chain": "regtest", "hash": h, "claim_pub": claim, "refund_locktime": t,
                         "refund_pub": refund, "key_profile": prof, "chain_state": cs})

            def py(cs=cs, prof=prof, t=t, claim=claim, refund=refund, h=h):
                if prof not in p2mr.KEY_PROFILES:
                    p2mr.reject("HTLC_KEY_PROFILE")
                p2mr.htlc(bytes.fromhex(h), bytes.fromhex(claim), t, bytes.fromhex(refund))
                p2mr.check_lock_profile(prof, bytes.fromhex(claim), bytes.fromhex(refund), t)
                s = p2mr.ChainState.from_json(cs)  # the core reads a given chain state for either profile
                if prof == "ml-dsa-44":
                    p2mr.check_new_lock(s, t)
            want.append(code(py))
    out = subprocess.run([str(NATIVE)], input="\n".join(json.dumps(r) for r in reqs) + "\n",
                         capture_output=True, text=True, check=True).stdout.split("\n")
    diff, tally = 0, {}
    for r, w, o in zip(reqs, want, out):
        a = json.loads(o)
        got = a.get("error", "OK")
        tally[f"{r['cmd']}:{got}"] = tally.get(f"{r['cmd']}:{got}", 0) + 1
        if got != w:
            diff += 1
            if diff <= 5:
                print("DIFF", json.dumps(r)[:200], "python", w, "rust", got)
    print(f"{count} cases, {diff} differences")
    print(json.dumps(tally, sort_keys=True))
    return 1 if diff else 0


if __name__ == "__main__":
    sys.exit(main())
