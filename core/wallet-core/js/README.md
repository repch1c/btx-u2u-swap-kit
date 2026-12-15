# btx-swap-core for JavaScript

Status: version 0.2.5 (protocol 2), 6 December 2026. Not audited. Not for use with real funds.

Changes in 0.2.5 (BTX's swap lock; qID 0.7 spec revision 7 builds the same lock with the same guard):
- **BTX's ML-DSA-44 lock again, on request.** BTX decided (btxchain/btx issue 1042, 5 December 2026)
  that a BTX swap lock holds ML-DSA-44 keys: `mr(htlc_sha256(<H>,<claim>),refund(<T>,<refund>))`
  plus the checksum, raw 1312-byte keys. `p2mr_htlc` and `rescue_create` build it with
  `key_profile: "ml-dsa-44"`: both keys ML-DSA-44 and `T` a block height, else `HTLC_KEY_PROFILE`.
  Without `key_profile` (or with `"slh-dsa-128s"`) everything answers as in 0.2.4.
- **The switch-off guard.** `"ml-dsa-44"` needs `chain_state: {tip_height, mldsa_disable_height,
  margin_blocks?}` (`CHAIN_STATE_REQUIRED` if absent; `null` says there is none and refuses
  nothing). If BTX ever sets a disable height `D`, btxd's mempool refuses ML-DSA spends once the next
  block reaches `max(0, D - 960)`, and such a lock could then neither be claimed nor refunded. So:
  - a new lock is refused (`MLDSA_CUTOFF`) when `max(T, tip) + 1 + margin` reaches that window;
  - `rescue_claim_check` on a lock with an ML-DSA key needs `chain_state` too, and answers
    `claim: false`, reason `MLDSA_CUTOFF`, once `tip + 1 + margin` reaches it (tip: the higher of
    the chain state's and the verdict's). The secret stays hidden; the wallet takes its BTC back by
    its refund;
  - a spend of an open lock is never held back.
  `margin_blocks` defaults to 144 (max 10000). `mldsa_disable_height` is `null` today on every
  network; btxd's `getblockchaininfo.pq_signing.mldsa_disable_height` appears only when one is set.
- **New command `mldsa_guard`** (`act: "new_lock"` with `refund_height`, or `"reveal"`): the guard
  alone, e.g. before showing an offer.
- **Order of checks:** the profile name first, then every check of 0.2.4, then the profile's key rule,
  then the chain state, then the guard. Protocol 2 and rescue file v2 are unchanged; a file with
  ML-DSA keys loads as before.
- Vectors: `mldsa44` on each P2MR case btxd accepts (16 ML-DSA locks build again, byte for byte as
  btxd wrote them); `create_mldsa44` in the rescue vectors (13 requests); the new shared
  `tests/lightwallet/mldsa_guard_vectors.json`, made from the rule (qual/mldsa_fixture_025.py), not
  from this core.

Changes in 0.2.4 (agreed with the qID side; qID 0.7 applies the same rule):
- **SLH-DSA keys only in a new BTX lock.** `p2mr_htlc` and `rescue_create` refuse an ML-DSA-44 key
  (1312 bytes) for the claim key or the maker's refund key: `P2MR_KEY_MLDSA`. Once BTX switches
  ML-DSA off, the mempool refuses ML-DSA spends from 960 blocks before the disable height and blocks
  refuse them from that height on, so such a lock could neither be claimed nor refunded.
- **The new check runs last.** Every input that 0.2.3 refused keeps its code.
- **Reading stays open.** `rescue_load`, `rescue_with_funding`, `rescue_with_lock`,
  `rescue_claim_check` and the two `rescue_btc_refund` steps keep accepting a rescue file that 0.2.3
  wrote with ML-DSA keys, so an open swap keeps its way back to the BTC refund.
- No opt-in, no new command or field; protocol 2 and rescue file v2 are unchanged. Addresses,
  descriptors and scripts for SLH-DSA keys are byte-identical to 0.2.3. The lock is
  `mr(htlc_sha256(<H>,pk_slh(<claim>)),refund(<T>,pk_slh(<refund>)))` plus the checksum.
- Vectors: the 21 ML-DSA cases btxd accepts carry `p2mr_htlc_error`; 17 new SLH-DSA cases (the same
  locktime edges) come from btxd v0.34.16; the rescue case "test, ML-DSA keys" is load-only
  (`create_error`), and `create_refused` has an ML-DSA claim key and an ML-DSA maker refund key.

Changes in 0.2.3 (found while checking qID 0.4.1 against this core):
- **`rescue_claim_check` takes `T_btx` from the rescue file.** Until 0.2.2 it used the request's
  `t_btx`, so a wrong number from the caller (for example the offer's instead of the height the lock
  was derived with) could allow a claim after the deadline. `t_btx` is now optional; if given, it must
  equal the file's `btx.refund_height`, else `RESCUE_T_BTX`.
- **Heights only.** `plan` and `may_claim` refuse a `T` of 500,000,000 or more (a unix time to the
  node): `PLAN_DEADLINES`, `CLAIM_DEADLINE`. `rescue_create` already refused such heights
  (`RESCUE_HEIGHT`).
- **`claim_margin` at least 1.** With custom params, a margin of 0 allowed a claim at
  `tip == T_btx`, where the maker's refund is already accepted. It is refused now (`PLAN_DEADLINES`,
  `CLAIM_DEADLINE`). `'proposed_mainnet'` (60) and `'lab'` (10) are unchanged.

Changes in 0.2.2 (from the bonuz review of 0.2.1; the commands and their answers are unchanged):
- **No key twice.** Every JSON input (the request, the rescue file, the index answers) is refused if an
  object has the same key twice, at any depth (`JS_INPUT`, `RESCUE_INVALID`). Until 0.2.1 the last one
  won, so a file with a second `secret` in front loaded, and other JSON readers would have read the
  first one.
- **Read-back byte for byte.** `rescue_confirm` requires `read_back` to be exactly the text the core
  wrote (`RESCUE_MISMATCH` otherwise). Until 0.2.1 an equal but differently written file passed.
- **Too large is a refusal, not a trap.** A request over 32 MiB (UTF-8) gives
  `{error: "JS_INPUT_TOO_LARGE"}` and the module stays usable. Until 0.2.1 a huge size request
  aborted the module with its input buffer locked, so even `clear()` aborted afterwards. If the
  module ever traps anyway (a bug), every later call throws `Error("CORE_BROKEN")` (the trap is its
  `cause`); only a new JS context loads a fresh module.
- The vectors name the BTC refund key `wallet:swap-refund/<n>` instead of a BIP84 receive path: the
  refund key is a key of its own for each swap (RESCUE_AND_DEADLINES.md §3.2 rule 6).

The Rust core (`../`) as a plain JavaScript package for bonuz (React Native). Rust is compiled to
WebAssembly and then to JavaScript with binaryen's `wasm2js`. The package has no native module, no
WebAssembly at runtime (Hermes has none), no `TextDecoder` and no dependencies. bonuz needs no Rust
toolchain and no change to its iOS or Android build: it is an npm package.

There is still only one implementation to audit: the Rust crate. This binding adds one JSON
dispatcher (`src/lib.rs`), and its tests show that the JS output equals the native Rust output on
Node and on Hermes.

## What the core does and does not do

- **It never signs and never makes random bytes.** The module imports nothing: no clock, no random
  source, no network (`build.sh` refuses to build otherwise). The wallet passes in the swap secret
  (from its CSPRNG) and its own BTC refund public key. For the BTC refund the core returns the BIP143
  sighash; the wallet signs it with its own key and passes the signature back; the core verifies it
  against the refund key and returns the transaction.
- **The rescue file holds no private key** (format v2). The wallet names its refund key with
  `btc_refund_key_ref` (for example a derivation path), as qID's claim key is named with
  `claim_key_ref`. A restore needs the rescue file and the wallet's own key backup.
- **Amounts are decimal strings**, in and out (`sats`, `atoms`, `value`, `fee`, `min_value`): a JS
  number is exact only up to 2^53 - 1, so a number is refused with `JS_AMOUNT`. Inside, the core
  computes with exact 64-bit integers (wasm2js lowers 64-bit arithmetic to exact 32-bit pairs, no
  floating point). Heights, depths, output indexes and times stay JSON numbers, all far below 2^53.
  There is no 256-bit amount in the core today (it has no EVM leg); one would also be a decimal
  string.
- **The rescue file is opaque text** to the wallet: store and pass back exactly the text the core
  returned. Do not `JSON.parse` and re-serialize it (that can round large numbers, and since 0.2.2
  `rescue_confirm` refuses any read-back that is not byte for byte the core's text).

## Use

```js
import { call } from 'btx-swap-core';

// before payment: plan, create, write, read back, confirm
const made = call({ cmd: 'rescue_create', terms, secret, btc_refund_pub, btc_refund_key_ref,
                    btx_claim_pub, claim_key_ref });
// ... write made.file, read it back as text ...
call({ cmd: 'rescue_confirm', file: made.file, read_back });   // { ok: true } or { error }

// BTC refund after T_btc
const { sighash } = call({ cmd: 'rescue_btc_refund_sighash', file, destination, fee: '2000' });
const signature = wallet.signEcdsaLowS(btc_refund_key_ref, sighash);   // strict DER, no 01 byte
const { tx } = call({ cmd: 'rescue_btc_refund_finish', file, destination, fee: '2000', signature });
```

Commands: `version`, `decide`, `p2mr_htlc`, `btc_htlc`, `plan`, `may_claim`, `rescue_create`,
`rescue_load`, `rescue_confirm`, `rescue_with_funding`, `rescue_with_lock`, `rescue_claim_check`,
`rescue_btc_refund_sighash`, `rescue_btc_refund_finish`. Types: `pkg/index.d.ts`. Each command is
described in `src/lib.rs`. Refusals are `{ error: CODE }` with the core's codes (`RESCUE_INVALID`,
`BTC_SIGNATURE`, `LOCK_TOO_SHALLOW`, ...) or the binding's (`JS_INPUT`, `JS_AMOUNT`, `JS_COMMAND`,
`JS_INPUT_TOO_LARGE`). `call` throws only `Error("CORE_BROKEN")`, after a trap inside the module.

Memory: a request is parsed into a JSON tree inside the module, and WebAssembly memory never shrinks.
A 32 MiB request made only of nested empty arrays grew the memory to about 780 MiB on Node; real
requests are a few kB, plus the transaction hex (at most 8 MB per index answer).

## How the JavaScript is made (reproducible)

**Canonical build: `build-container.sh`** (podman or docker). It runs `build.sh` in one pinned Linux
container: `rust:1.97.1-slim-bookworm` for linux/amd64 by platform digest, binaryen 133 by SHA-256,
crates by `Cargo.lock`. Only these downloads use the network; the build itself is offline. The
release hashes come from this build.

Why a container: cargo mixes the full `rustc -vV` output, including the `host:` line, into its crate
hashes (`-C metadata`). On 28 November 2026 the same source built with `build.sh` gave different
bytes on macOS (aarch64-apple-darwin) and Linux (aarch64-unknown-linux-gnu): other symbol hashes and
type ids, so another layout. Both passed all 210 vector checks. A plain `build.sh` is therefore
reproducible only on the same host type.

`build.sh`, offline; the package lands in `target/pkg/` (`pkg/` holds only the hand-written files):

1. `cargo build --profile js --target wasm32-unknown-unknown` with Rust 1.97.1 (pinned in
   `rust-toolchain.toml`). The core and the binding are one cargo workspace, so cargo hashes the
   sources relative to it; `--remap-path-prefix` removes every machine path; symbols are stripped.
2. Refuse the module if it imports anything or still contains a local path.
3. binaryen 133: `wasm-opt` lowers bulk memory and non-trapping float conversions, `wasm2js -O2`
   translates the module to `target/pkg/core.mjs`.

`build.sh` alone gave the same SHA-256 in different checkout folders on one host type (27 November
2026, macOS, Apple Silicon), not across host types (see above). `docs/lightwallet/FETCHING.md` says
how the wallet turns index HTTP answers into `decide` input.
`release.sh <out-dir> [commit]` makes a release folder from a committed state: it exports the
source of that commit, builds from the export with `build-container.sh`, and writes the package, the wasm, the vectors, the
source archive and `SHA256SUMS`.

## Test (offline)

```
cd wallet-core
cargo build --offline && cargo build --offline --release -p btx-swap-core-js   # refcheck + native runner
js/build.sh
node js/test/vectors.mjs            # shared vector files: quorum, P2MR vs btxd, rescue v2, BTC leg, deadlines
node js/test/broken.mjs             # index.mjs around a module that refuses or traps
node js/test/diff.mjs 24000 1125    # JS vs native Rust, byte for byte, seeded mutations, real wallet signatures
DUMP=/tmp/v.json node js/test/vectors.mjs
DUMP=/tmp/d.json node js/test/diff.mjs 6000 1125
node js/test/hermes.mjs <hermes> /tmp/v.json /tmp/d.json   # replay on Hermes
node js/test/hermes_paths.mjs <hermes>   # size limit and CORE_BROKEN on Hermes (not in the dumps)
```

Results on 27 November 2026 (protocol 2): 210 vector checks pass on Node; 52,000 differential
cases (seeds 1125 and 2026; per 6,000 cases about 360 refunds with valid wallet signatures and 140
with wrong ones) show 0 differences; on Hermes (`hermes-engine-cli` 0.12.0, macOS) 6,701 recorded
answers are reproduced byte for byte. The first differential run (25.11.) found one difference: a
huge `quorum` gave `JS_INPUT` in wasm (32-bit `usize`) and `INDEX_QUORUM_CONFIG` natively. It is the
same on both since then.

Results for 0.2.2 (28 November 2026, canonical container build): 250 vector checks and 17 checks of
`broken.mjs` pass on Node; 56,333 differential cases (seeds 1125 and 2026) show 0 differences. Not
yet replayed on Hermes for 0.2.2.

Results for 0.2.3 (29 November 2026): 278 vector checks (20 of the new ones fail against 0.2.2)
and 17 checks of `broken.mjs` pass on Node; 6,500 differential cases (seed 1125) show 0
differences; Rust 37 tests; the full devtree suite 3355 passed. On Hermes (`hermes-engine-cli` 0.12.0,
macOS arm64), with the released `core.mjs` `38252a8f…`: 13,263 recorded answers (vectors and 2 × 6,500
differential cases) reproduced byte for byte, and `test/hermes_paths.mjs` 25 checks (the size limit
with the real core; `CORE_BROKEN` around stand-in modules that trap, as `broken.mjs`); 17 of those 25
fail against 0.2.1.

Speed on that Hermes (an interpreter): `rescue_btc_refund_finish` 102 ms (signature check),
`rescue_btc_refund_sighash` 22 ms, `rescue_create` 13 ms, `rescue_load` 11 ms, `p2mr_htlc` 24 ms,
`decide` 10 ms, `plan` and `may_claim` 3 ms. A phone may take a few times longer; run these off the
UI thread or show progress.

BTC claim (branch btc-claim-presign, 12.12.2026): on the same Hermes CLI 0.12.0 (npm integrity
`sha512-72a5yvwS…`), `DUMP=… node js/test/claim.mjs 5000 1125` and `… 5000 2026` (2 × 5,065 requests:
the claim vectors, the presign rules, the reject codes and seeded mutations, each with the native Rust
answer), the vectors (530) and `diff.mjs 6000 1125` (6,500): 17,160 answers reproduced byte for byte;
`hermes_paths.mjs` 25 checks. Speed: `btc_claim_finish` up to 93 ms when it verifies a signature,
`btc_claim_sighash` up to 10 ms, `btc_htlc_parse` under 10 ms.

## Not done yet

- Run inside a real React Native app on a phone (Hermes CLI 0.12 is older than the Hermes in
  current React Native).
- Secrets pass through JS strings (the swap secret, the rescue file). The module wipes its own
  buffers after every call (`clear`), but JS strings cannot be wiped.
