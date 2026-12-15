"""Differential test: Rust core vs. the Python reference on mutated index answers (19.11.2026).

Takes the 29 cases of tests/btxindex/vectors.json, mutates the answers at random (types, values,
missing fields, flipped hex, positions, heights) and feeds the same input to
`btx_swap.btxindex.quorum.decide` and to the Rust binary `quorum_json`. Every field of the verdict
must match: ok, code, depth, block_hash, height, tip_max and every vote's outcome, tip, detail and
proven flag.

Run from the devtree:  .venv/bin/python wallet-core/tools/diff_python.py [N] [SEED]
"""

from __future__ import annotations

import copy
import json
from pathlib import Path
import random
import subprocess
import sys
from typing import Any

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "src"))

from btx_swap.btxindex.quorum import Observation, Unavailable, decide, LockRequest  # noqa: E402
from btx_swap.protocol import ProtocolError  # noqa: E402

VEC = json.loads((ROOT / "tests/btxindex/vectors.json").read_text())
FIELDS = ["tip_height", "tx_hex", "status", "outspend", "merkle", "header_hex", "hash_at_height"]


def resolve(v: Any) -> Any:
    if isinstance(v, str) and v.startswith("@"):
        return VEC["blobs"][v[1:]]
    if isinstance(v, list):
        return [resolve(x) for x in v]
    if isinstance(v, dict):
        return {k: resolve(x) for k, x in v.items()}
    return v


def flip_hex(s: str, rng: random.Random) -> str:
    if not s:
        return "0"
    i = rng.randrange(len(s))
    return s[:i] + rng.choice("0123456789abcdefA") + s[i + 1 :]


def junk(rng: random.Random, like: Any) -> Any:
    choices: list[Any] = [None, True, False, 0, -1, 1.0, 2**31, 2**31 + 1, 2**63, "", "zz", [], {}]
    if isinstance(like, int) and not isinstance(like, bool):
        choices += [like - 1, like + 1, like - 3, like + 50, float(like)]
    if isinstance(like, str):
        choices += [flip_hex(like, rng), like[:-2], like + "00", like.upper()]
    return rng.choice(choices)


def mutate(case: dict[str, Any], rng: random.Random) -> dict[str, Any]:
    case = copy.deepcopy(case)
    for _ in range(rng.randint(1, 3)):
        answers = case["answers"]
        a = rng.choice(answers)
        if "unavailable" in a:
            continue
        roll = rng.random()
        if roll < 0.08 and len(answers) > 1:
            a.clear()
            a.update(
                {
                    "operator": answers[0]["operator"] if a is not answers[0] else "x",
                    "unavailable": "down",
                }
            )
            continue
        field = rng.choice(FIELDS)
        val = a.get(field)
        if isinstance(val, dict) and val and rng.random() < 0.7:
            k = rng.choice(sorted(val))
            if k == "merkle" and isinstance(val[k], list) and val[k] and rng.random() < 0.5:
                j = rng.randrange(len(val[k]))
                cur = val[k][j]
                if isinstance(cur, str):
                    val[k][j] = rng.choice([flip_hex(cur, rng), None, cur.upper()])
                if rng.random() < 0.3:
                    val[k].pop()
            elif rng.random() < 0.15:
                del val[k]
            else:
                val[k] = junk(rng, val[k])
        elif rng.random() < 0.1:
            a.pop(field, None)
        else:
            a[field] = junk(rng, val)
    return case


def python_side(case: dict[str, Any]) -> dict[str, Any]:
    r = case["request"]
    try:
        req = LockRequest(r["txid"], r["vout"], r["script_hex"], r["min_value"], r["min_depth"])
        answers = [
            Unavailable(a["operator"], a["unavailable"])
            if "unavailable" in a
            else Observation(a["operator"], **{f: a.get(f) for f in FIELDS})
            for a in case["answers"]
        ]
        v = decide(req, answers, case["quorum"])
    except ProtocolError as e:
        return {"error": str(e)}
    return {
        "ok": v.ok,
        "code": v.code,
        "depth": v.depth,
        "block_hash": v.block_hash,
        "height": v.height,
        "tip_max": v.tip_max,
        "votes": [
            {
                "operator": x.operator,
                "outcome": x.outcome,
                "tip": x.tip,
                "block_hash": x.block_hash,
                "height": x.height,
                "detail": x.detail,
                "proven": x.proven,
            }
            for x in v.votes
        ],
    }


def main() -> int:
    n = int(sys.argv[1]) if len(sys.argv) > 1 else 5000
    rng = random.Random(int(sys.argv[2]) if len(sys.argv) > 2 else 20261119)
    base = [resolve(c) for c in VEC["cases"]]
    cases = base + [mutate(rng.choice(base), rng) for _ in range(n)]
    lines = "\n".join(
        json.dumps({k: c[k] for k in ("request", "answers", "quorum")}) for c in cases
    )
    exe = ROOT / "wallet-core/target/debug/quorum_json"
    out = subprocess.run([exe], input=lines + "\n", capture_output=True, text=True, check=True)
    rust = [json.loads(x) for x in out.stdout.splitlines()]
    assert len(rust) == len(cases)
    bad, codes = 0, {}
    for c, r in zip(cases, rust):
        p = python_side(c)
        codes[p.get("code", p.get("error"))] = codes.get(p.get("code", p.get("error")), 0) + 1
        if p != r:
            bad += 1
            if bad <= 5:
                print("MISMATCH", json.dumps(c)[:600], "\n  py:", p, "\n  rs:", r)
    print(f"{len(cases)} cases, {bad} mismatches; codes: {dict(sorted(codes.items()))}")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
