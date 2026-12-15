# btx-swap-core

Status: first port, 19 November 2026. Not audited. Not for use with real funds.

A small Rust library for the BTX side of a light-wallet atomic swap (the #706 flow, see
`docs/lightwallet/RESCUE_AND_DEADLINES.md`). It is written once for two wallets:

| Wallet | Stack | How it uses this crate |
|---|---|---|
| PQ Wallet | Tauri, Rust | as a normal Rust dependency |
| bonuz | React Native | as a plain JS package built from this crate (`js/`, wasm2js, no native code) |

One implementation means one code base to audit.

## What it does

The crate is sans-IO: it never opens a socket, reads a file or looks at the clock. The wallet fetches the Esplora
bodies itself and passes them in, and the crate decides.

| Module | Purpose | Python reference |
|---|---|---|
| `tx` | parse a raw BTX transaction, compute its txid (shielded bundle included, witness excluded) | `btx_swap.btxindex.tx` |
| `proof` | 182-byte BTX header hash, merkle branch check | `btx_swap.btxindex.proof` |
| `quorum` | judge each index operator's answer, then decide whether a BTX lock may be claimed | `btx_swap.btxindex.quorum` |
| `p2mr` | derive the P2MR HTLC (descriptor with checksum, output script, bech32m address) without a node | `btx_swap.lightwallet.p2mr` |
| `json` | the quorum as one JSON-in, JSON-out call (`decide_json`), for bindings | (vector file format) |
| `btc` | the BTC leg's HTLC script and P2WSH address; the wallet's refund transaction (BIP143 sighash, strict-DER low-S check) | SwapNet `bitcoin.htlc_script`, `p2wsh_address`, `build_spend` |
| `rescue` | rescue file v2 (no private key): create, write back, load = verify (`RESCUE_INVALID`, `RESCUE_MISMATCH`); the BTC refund as sighash out, wallet signature in | `qual/lightwallet_706_lab.py` (`Wallet`) |
| `secp` | secp256k1 from RustCrypto's `k256` 0.13 (feature `secp256k1`, default): point check and signature verification only; the crate never signs | `cryptography` (cross-checked) |
| `deadlines` | `plan` (`PLAN_DEADLINES`) before paying, `may_claim` (`CLAIM_DEADLINE`, uses `tip_max`) | same |

The rules are specified in `docs/btxindex/SPEC.md` and in the module docs. In short: a lock is claimable only if at
least two different operators confirm the same block at the same height, no index that has reached that height
contradicts them, at least one of them proves the inclusion with a header and merkle branch, and the smallest
reported depth reaches `min_depth`. `Verdict::tip_max` is the highest tip any index reported; the deadline rule must
use it.

## The contract

The Rust crate and the Python reference must give the same answers. Three things check this:

1. **Shared vectors.** `tests/vectors.rs` runs both vector files unchanged:
   - `tests/btxindex/vectors.json`: 29 quorum cases built from real regtest btxd data;
   - `tests/lightwallet/p2mr_btxd_vectors.json`: 25 P2MR cases checked against btxd v0.34.16 (22 derivations over
     every CScriptNum edge with ML-DSA-44 and SLH-DSA-128s keys, 3 refusals).
   Since 0.2.5 `tests/cutoff.rs` also runs `tests/lightwallet/mldsa_guard_vectors.json`, the ML-DSA switch-off
   guard of BTX's swap lock at its edges. Those vectors come from the rule (BTX_SwapNet_lab
   `qual/mldsa_fixture_025.py`), not from this crate, and qID 0.7 passes them too; each P2MR case btxd accepts
   carries `mldsa44`, its answer under the `"ml-dsa-44"` key profile.
2. **Differential tests against Python** (`tools/`):
   - `diff_python.py`: mutated index answers (wrong types, floats, missing fields, flipped hex, shifted heights).
     Every verdict field and every vote must match.
   - `diff_python_tx_p2mr.py`: random and corrupted transactions, and random HTLC terms around every edge.
3. **Rule tests** (`tests/rules.rs`): ported from the Python unit tests. Each rule was checked by a mutation, and
   the tests fail when that rule is removed.

The first differential run found one difference: the Python reference accepted a float merkle height (`111.0` for
`111`). Python is now strict as well, with a regression test in `tests/btxindex/test_btxindex.py`.

## Build and test (offline)

```
cd wallet-core
cargo test --offline
cargo clippy --offline --all-targets
cargo build --offline   # also builds tools' helper binaries quorum_json and refcheck
cd .. && .venv/bin/python wallet-core/tools/diff_python.py 20000 1
.venv/bin/python wallet-core/tools/diff_python_tx_p2mr.py 10000 1
```

Dependencies: `sha2`, `serde_json`, `zeroize` (the secret is wiped on drop) and, with the default
feature `secp256k1`, RustCrypto's `k256` 0.13 (ECDSA verification only). Licences of the whole tree: MIT, Apache-2.0, BSD-3-Clause
(`subtle`), BSL-1.0 (`ryu`). `hex` is for tests only. A wallet that brings its own secp256k1 can build with
`--no-default-features` and verify the refund signature itself; the tests pass both ways. `unsafe` is forbidden. In library code,
clippy denies `unwrap`, `expect`, `panic` and unchecked indexing.

The rescue file and deadline rules are checked against `tests/lightwallet/rescue_vectors.json` (`tests/rescue.rs`):
4 valid files that load and are written back byte for byte, 39 tampered files that must be refused (v1 files among them), 20 BTC scripts
from SwapNet (every CScriptNum edge and 6 refused inputs), 4 BTC refunds built and signed by SwapNet's `build_spend`
(same sighash, and the same final transaction from SwapNet's signature), 28 plan and 16 claim cases. With `k256`,
SwapNet's signatures verify, and 40 refunds that the test tool `refcheck` signs with `k256` (as a wallet would) verify
with SwapNet's decoder and `cryptography` (`tools/check_k256_refunds.py`).

The file system part of the rescue rules (temporary file, mode 0600, rename, encryption) belongs to the wallet; see
the module docs of `rescue`.

## BTC claim, also presigned (branch btc-claim-presign, 11.12.2026, not released)

`btc::ClaimTx` builds the maker's claim of the BTC leg exactly like SwapNet's `build_spend` with a secret
(nLockTime 0, sequence 0xFFFFFFFD, witness `[sig, secret, 0x01, script]`). Its BIP143 sighash does not need
the secret, so a wallet can sign it before the secret is public and hand it to watchtowers; whoever sees the
secret calls `finish`. Signature, input, output and fee are fixed by the signature, so presign a few fee levels.
A digest to sign comes only through `presign_sighash` (the rules of btxd's `htlc_presign`: funding at least
`min_depth` deep, more than `margin_blocks` left before the refund height; `PRESIGN_FUNDING_DEPTH`,
`PRESIGN_REFUND_NEAR`) or `claim_sighash` (the secret must match). In JS, `btc_claim_sighash` needs exactly
one of `presign` and `secret` (`PRESIGN_GUARD_REQUIRED`).

Since 14.12.2026 also `btc::ScriptRefundTx`: the refund of an exact HTLC script, height and key read from the
script, nLockTime = the refund height. A maker presigns it for its own lock before it sends that lock, and hands
it to watchtowers with its claim (Jpp's tower rule: refund only after the short timer, lock unspent, no secret
seen). JS: `btc_refund_sighash`, `btc_refund_finish` (the signature is checked against the script's refund key).
13 refunds from SwapNet's own `build_spend` in `btc_claim_vectors.json`; 3 mutants caught.
`btc::parse_htlc_script` reads a script back (only SwapNet's exact template). JS commands: `btc_htlc_parse`,
`btc_claim_sighash`, `btc_claim_finish`. Tests: `tests/btc_claim.rs` against
`tests/lightwallet/btc_claim_vectors.json` (13 claims and 13 refused scripts from SwapNet's own code,
`tools/make_btc_claim_vectors.py`), `js/test/claim.mjs` (vectors, reject codes, JS vs native on seeded
mutations). Used by the regtest demo in the lab (`swap_nutzer_zu_nutzer_20261211/demo`).

## Not yet in this crate

- the BTX claim transaction: qID builds and signs claim and refund of the BTX HTLC (Mende, 27.11.2026); the BTC
  refund is built here, signed by the wallet with its own key, and checked here against the refund key;
- BTC-side checks of the user's payment and the refund broadcast (a BTC quorum, spec §6.4);
- (the JS package for React Native is in `js/`: wasm2js, no native code, reproducible build).
