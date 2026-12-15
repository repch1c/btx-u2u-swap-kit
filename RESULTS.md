# Rerun of the user-to-user swap kit on btxd b8f522e3

> **WARNING: NOT AUDITED. TEST NETWORK (REGTEST) ONLY. NOT A RELEASE. DO NOT USE WITH REAL COINS.**

This repo is the rerun kit (`README.md`, `run.sh`, `demo/`, `core/`, `pylib/`) and the results of rerunning it on 2026-12-14/15 (`results/`). The code is MIT (see `LICENSE`).

## Result

Everything is green.

| What | Result |
|---|---|
| Demo, run 1 | 62 of 62 cases pass |
| Demo, run 2 | 62 of 62 |
| Demo, run 3 (fresh copy) | 62 of 62 |
| Rust tests of the core, each run | 52 passed, 0 failed |
| JS claim test, JS vectors, JS vs native | 104 checks and 511 checks ok; 5091 claim requests, 0 JS vs native differences |
| qID 0.7.1 interop (lock, claim, refund, ML-DSA switch-off) | 28 of 28 in runs 2 and 3; see the note on run 1 below |
| Nine mutants | each fails exactly the cases it should, see below |
| Kit test: the kit copied fresh, `run.sh` run from that copy | 62 of 62, Rust 52/52, JS 104 and 511 checks ok |
| btxd functional tests `wallet_htlc_presign.py`, `wallet_htlc_fixes.py`, `wallet_htlc_review.py` | all pass on b8f522e3 |
| Independent rerun on a second Mac (own btxd build at b8f522e3, Python 3.12, one full run) | 62 of 62, Rust 52/52; JS tests skipped there (no wasm2js) |

## Versions

- btxd: btxchain/btx `release-0.34.18` at b8f522e3928b7c67143e80ce7f81fa2820990325, built on macOS.
  - btxd sha256 `2a608cd45405fbbc53e8d93ac12134217bd4b9957efe375628c81eefbba4bd56`
  - btx-cli sha256 `7436f6b831ae7830904447f9fccee7cedb833b134206d276df18e53b1b759412`
- b8f522e3 contains the consumer reference `fdffc118`; between the two only `src/wallet/test/bcp1_tests.cpp` changes in the wallet, RPC and SwapNet code.
- The later commits up to 93e13515 (2026-12-15) change nothing on the swap path: a macOS build fix in `src/modelnet/supervisor.cpp` (31f1f4c3 did not compile on macOS, which is why these runs use b8f522e3), a cryptography bump for SwapNet, Atlas and test changes.
- bitcoind: Bitcoin Core 32.1, sha256 `58f9e3b5b8cf0cecd268cc6bf02993f3244e1a93fe8d67949ced6b52c2fdd9fb`.
- Core JS package `core.mjs` sha256 `7033d101c7cde248beffeca7358193fef5bbda5ef75a836b7d7dd2dbda269958` (the same in the three runs and in the kit test).
- qID 0.7.1 at fceb3f4, bundle sha256 prefix `4f9c93083df4261a`.

## What changed since the previous kit

- btxd b8f522e3 instead of 7bb07f2c.
- The demo now passes btxd's own `min_refund_margin` as well as its own checks:
  - claim: `buildhtlcclaim` with `min_refund_margin` 9. btxd refuses when `refund_locktime - height <= margin`, so 9 there equals the demo's rule of 10.
  - presign: `walletprocesspsbt` with `htlc_presign` and `min_refund_margin` 40.
- S8 checks the native rule too: with the demo's own check switched off, btxd refuses the late BTX claim ("HTLC claim is inside min_refund_margin 9 (blocks)") in the direction where the taker claims BTX, and the late BTX presign ("inside min_refund_margin 40 (blocks)") in the direction where the maker presigns on BTX.
- License MIT instead of UNLICENSED.
- Since these runs, after the independent rerun: `README.md` names two build needs (btxd with modelnet on; `cryptography` also in the Python that btxd embeds), and a node that does not start now stops the run at once with the path and last lines of its log. This touches only the start-up error path; case S1 was rerun after it and passes.

## Mutants

Each mutant switches off one check (`U2U_MUTANT=<name>`) and runs only the cases that guard it. A mutant passes when those cases fail. The red cases are identical to the previous accepted run, case by case.

| Mutant | Red cases (each in both directions) |
|---|---|
| `tower_off` | S2, S2E, J1, J2, J3, J4, J5-1 to J5-4, J7 (22). Green as expected: S2M, J1M, J6, J8, J8M, I1, I1M, which do not depend on the towers |
| `claim_rules_off` | S5, S7, S8 |
| `maker_hash_off` | S5 |
| `maker_conf_off` | S5, R3 |
| `tower_no_refund` | J1, J5-1 (J1M stays green, as it should) |
| `tower_refund_after_secret` | J3, J5-3 |
| `tower_no_bump` | J4, J5-4 |
| `no_ack_check` | J6 |
| `allow_bump` | J7 |

## Note on the interop in run 1

In run 1 the qID interop did not start: "btxd did not come up in 120 s" (0 pass, 1 fail, `results/runs/lauf1/interop.out`). No test ran. The same interop passed 28 of 28 in runs 2 and 3, and three more times on its own right after the runs (`interop_nachlauf1.out` to `interop_nachlauf3.out`). A manual btxd start with the same config came up in about 6 s. I have not found the cause. I count it as a start failure of the test harness, not as a failed case, and I report it here rather than leave it out.

## Rerun

```
./run.sh <dir with btxd> <dir with bitcoind> <btx source tree at b8f522e3> [python]
```

See `README.md` for what it needs and what it writes.

## Files

| Path | What |
|---|---|
| `README.md`, `run.sh`, `demo/`, `core/`, `pylib/` | the rerun kit with the full core |
| `results/runs/lauf1`, `lauf2`, `lauf3_frische_kopie` | `run.log`, `summary.json`, `SUMMARY.md`, interop output of each run |
| `results/mutants/<name>/` | `summary.json` and `SUMMARY.md` of each mutant |
| `results/kit_test/` | the kit test from a fresh copy: `run_outer.log`, `run.log`, `summary.json`, `SUMMARY.md` |
| `results/functional_tests/` | logs of the three btxd functional tests |
