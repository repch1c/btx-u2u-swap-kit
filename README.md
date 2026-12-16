# User-to-user BTX/BTC swap on regtest: rerun kit

> **WARNING: NOT AUDITED. TEST NETWORK (REGTEST) ONLY. NOT A RELEASE. DO NOT USE WITH REAL COINS.**
>
> This kit and the swap core inside it are published for review and for rerunning the demo. The core has not been audited. Its release comes only after an audit. Nothing here is meant for mainnet, testnet funds of value, or any wallet that holds real coins.

A regtest demo of the light-wallet path from btxchain/btx#706. Two app users swap BTX and BTC through two HTLCs, in both directions, and neither of them runs a node. Only the two watchtowers run nodes. It needs no change to btxd: it uses `release-0.34.18` at b8f522e3 as it is. (b8f522e3 contains the consumer reference `fdffc118`. The later commits up to 93e13515 change nothing on the swap path: a macOS build fix in `src/modelnet/supervisor.cpp`, a cryptography bump, Atlas and test changes.)

Results of the runs behind the write-up in #706 are in `RESULTS.md` and `results/`.

The rules for wallets and watchtowers (when to reveal the secret, when no claim may be stopped, what a watchtower does) are in `SWAP_RULES.md`.

How this relates to SwapNet's consumer v1 (`doc/swapnet/CONSUMER_V1.md`): there the phone is the taker, the maker is always on, and towers come in v2. This demo covers both: the towers with refund (J1 to J7) are v2 evidence; J8 is the v1 always-on maker; I1 is the index quorum. Where this demo and CONSUMER_V1 differ (for example the key and secret derivation), CONSUMER_V1 is the reference.

```
./run.sh <dir with btxd> <dir with bitcoind> <btx source tree at b8f522e3> [python]
```

**Needs:**
- btxd built from `release-0.34.18` (b8f522e3 or later on the swap path), with modelnet on: the kit starts btxd with `-modelnet=0`, and a build without modelnet refuses that flag;
- the `cryptography` package also in the Python that btxd embeds for its SwapNet engine (the one btxd is linked against), not only in the Python that runs the demo. Without it btxd stops with "SwapNet engine error: import (ModuleNotFoundError)";
- Bitcoin Core 32.1 `bitcoind`;
- Rust (cargo);
- Python 3.11 or newer with the `cryptography` package;
- optional: Node and binaryen's `wasm2js` for the JS tests.

The btx source tree is read for SwapNet's own BTC code (`contrib/swapnet/swapnet/bitcoin.py`). Nodes run on regtest, on loopback only. They stop through RPC at the end. Each run writes `out/<time>/` with `summary.json`, `SUMMARY.md` and the logs. If a node does not start, the error names its log, `<scratch>/<node>/btxd.log`, and shows its last lines; the scratch folder is the `/tmp/u2u.*` folder that `run.sh` prints.

## What is in here

| Path | What |
|---|---|
| `demo/u2u_demo.py` | the demo: offer, handshake, both locks, presign, claims, refunds, watchtowers, reorgs, 62 cases |
| `demo/labkit.py` | regtest helpers (nodes, RPC, processes, a small Esplora server over btxd) |
| `pylib/btx_swap/btxindex` | the BTX index quorum the wallets read through (Python reference) |
| `core/wallet-core` | the light-wallet swap core (Rust, and its JS build). New here: the BTC claim, also presigned, and the refund of an exact script, in `src/btc.rs` (`ClaimTx`, `PresignGuard`, `ScriptRefundTx`, `parse_htlc_script`); JS calls `btc_htlc_parse`, `btc_claim_sighash`, `btc_claim_finish`, `btc_refund_sighash`, `btc_refund_finish` |
| `core/tests` | test vectors. `lightwallet/btc_claim_vectors.json` was made with SwapNet's own `build_spend` (`core/wallet-core/tools/make_btc_claim_vectors.py`) |

## What it shows

The flow:
1. The maker posts an offer.
2. The taker accepts, makes the secret and writes its state file before paying.
3. The taker locks first, on the long leg.
4. The maker sees that lock through two sources that must agree, then locks the short leg.
5. Before it sends its own lock, the maker presigns its long-leg claim and the refund of its own lock, each at three fee levels. Two watchtowers confirm they hold both, and only then does the maker send the lock.
6. The taker claims the short leg, which reveals the secret.
7. The maker, or a watchtower if the maker is offline, claims the long leg. A watchtower that sees the secret, mempool included, claims and steps the fee up until the claim confirms. If the short timer passes with the maker's lock unspent and no secret seen, it sends the maker's refund. It never sends a refund once it saw the secret.

The two legs:
- BTX: the standard P2MR HTLC with ML-DSA-44 keys.
- BTC: SwapNet's template.

Calls used on the BTX side:
- `buildhtlcclaim` and `buildhtlcrefund`;
- `walletprocesspsbt` with `htlc_presign` and `min_refund_margin`;
- `finalizepsbt` with `preimages`.

The claim cutoff is checked twice on the BTX leg: by the wallet, and natively by btxd's `min_refund_margin` (on `buildhtlcclaim` for the taker's claim, on `walletprocesspsbt` for the maker's presign). The native rule is refund_height - tip > margin; the wallet's rule "at least CLAIM_MARGIN blocks left" is the same with margin CLAIM_MARGIN - 1.

Cases, each in both directions:
- S0: checks before paying
- S1: all online
- S2: maker offline, two watchtowers
- S2E: a watchtower rewrites the output
- S2M: maker offline, no watchtower (control)
- S3: maker never locks
- S4: taker never claims
- S5: a lying index or BTC service on each side, including a false secret
- S6: both apps restart between every step
- S7: maker locks too little
- S8: the taker would claim too late; on the BTX leg btxd's `min_refund_margin` alone refuses it as well
- R1, R2: a reorg rolls back the taker's or the maker's claim; it is sent again and mined again
- R3: a reorg rolls back the taker's lock before the maker locks; the maker waits
- R4 (control, attack on the taker): a miner working with the maker rolls back the taker's claim and mines every block up to the refund height without it, then mines the maker's refund. The taker loses its side, so the claim margin must be longer than any stretch of blocks a maker can control.
- R5 (control, attack on the maker): the taker rolls back its own lock and spends the coins elsewhere. The maker loses its side, so the maker's confirmations rule must be deeper than any reorg a taker can afford.

- J1 to J7 (the tower cases proposed in the #706 group):
  - J1: the taker skips its claim, refunds, then claims the maker's lock; the towers' refund stops it. J1M: the same with claim-only towers, where the maker loses.
  - J2: secret only in the mempool.
  - J3: the short timer passes before the taker's claim confirms; a tower blind to the mempool refunds (best effort); towers that saw the secret in a block that a reorg then removes send no refund.
  - J4: fee ladder with replacement.
  - J5: J1 to J4 with one tower down.
  - J6: a tower does not confirm, so the maker does not lock.
  - J7: the maker bumps its lock; the wallet refuses, or signs the refund again.
  - J8: an always-on maker without towers refunds its own lock after the short timer, so the J1 attack fails. J8M: a maker that only claims loses.
- I1: three indexes, two must agree, one down for the whole swap; the swap completes. I1M: two indexes, one down; the maker does not lock and the taker refunds.

Every case checks the exact amounts that arrive. Demo mutants: `U2U_MUTANT=tower_off`, `claim_rules_off`, `maker_hash_off`, `maker_conf_off`, `tower_no_refund`, `tower_refund_after_secret`, `tower_no_bump`, `no_ack_check` or `allow_bump` make exactly the dependent cases fail.

## Stand-ins

- All BTX signatures come from a btxd wallet that holds only that user's swap keys. This stands in for the PQ wallet's own signer (qID), which does not yet have an opt-in presign mode.
- The two BTX index operators are two small Esplora servers over one regtest btxd.
- The two BTC services are two RPC views of one regtest bitcoind.
- Offers and messages are passed in memory.
- Blocks are mined by hand, and time is modelled by the nominal spacing.
- The core is not audited and not for real funds.

## License

MIT for the whole kit, see `LICENSE` (the same text is in `core/LICENSE`). Third-party reference source keeps its upstream license.
