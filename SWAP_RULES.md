# Swap rules for wallets and watchtowers (BTX/BTC, SwapNet)

> **WARNING: NOT AUDITED. TEST NETWORK (REGTEST) ONLY. NOT A RELEASE. DO NOT USE WITH REAL COINS.**

This page says when a wallet may reveal the secret, when it must not stop a claim, and what a watchtower does. It covers both legs of a swap.

The rules come from two places:
- the regtest demo in this kit (`demo/u2u_demo.py`; the case names below are its cases);
- SwapNet's consumer reference in btxchain/btx, `contrib/swapnet/swapnet/consumer.py`.

Where the two differ, the consumer reference and `doc/swapnet/CONSUMER_V1.md` are the reference.

qID 0.8.0 is planned and not yet tagged; its option names below follow its draft. btxd and qID check only the numbers a wallet gives them. Which call gets which number, and when, is the wallet's job and is written down here. The demo's numbers are scaled down for regtest. The consumer reference's numbers are named where they exist.

## Roles

- The **taker** makes the secret and locks first, on the **long leg**.
- The **maker** locks the **short leg** with the same hash.
- The taker claims the short leg. That claim **reveals the secret**.
- The maker, or a watchtower for the maker, uses the secret to claim the long leg.
- Each side can refund its own lock after its timer: the maker after the short timer, the taker after the long timer.

## 1. Timers, before anyone locks

Check these before the taker locks and again before the maker locks:
- **Order of the timers.** The long leg must outlast the short leg by the maker's window: the time the maker needs between the secret going public and the long-leg refund. The two chains count in different blocks, so compare in seconds, using each chain's slowest and fastest block times. The demo uses a 1 hour window. The consumer reference uses `settlement_margin_seconds` 7200 plus `planning_headroom_seconds` 600.
- **Room on the short leg.** The short leg must leave room for the depth the taker waits for on the maker's lock plus the taker's claim margin.

## 2. Locking

- **Taker first.** The taker locks the long leg first (S3: if the maker never locks, the taker refunds after the long timer).
- **Maker waits for depth.** The maker locks only after the taker's lock has the required depth, seen through independent sources that agree. The demo uses 2 confirmations on BTC and 3 on BTX, scaled down for regtest. The depth must be deeper than any reorg the taker can afford (R5: a taker that rolls back its own lock and spends the coins elsewhere takes the maker's side).
- **Presign without the secret.** Before the maker sends its lock, it presigns its claim of the long leg without the secret, with a margin to the long-leg refund. A refusal here only means: do not lock.
  - btxd: `walletprocesspsbt` with `htlc_presign` and `min_refund_margin`.
  - qID 0.8.0: `htlcPresign`, with a fixed floor of more than 40 blocks (or 3600 seconds). It also refuses a fee below 6 sat/vB (`presign_fee_low`) and funding below `minConfirmations`.
- **Towers before the lock.** With watchtowers, the maker presigns its claim and the refund of its own lock, each at a few fee levels. It locks only after enough towers have confirmed that they hold both (J6). The demo needs two. With qID, the lowest level of the fee ladder must be 6 sat/vB or more, because qID does not presign below that.

## 3. The claim that reveals the secret (taker, short leg)

The taker checks three things at signing, again at the finish step, and once more right before the first broadcast, each time with a fresh tip:
- **Margin.** Strictly more than the margin is left before the short-leg refund. The consumer reference uses 40 blocks on BTX and 12 on BTC.
  - btxd: `buildhtlcclaim` with `min_refund_margin`.
  - qID 0.8.0: `claimCutoff.minRefundMargin`. It has no default: the wallet must write it (40 on BTX). Left out or 0 is refused.
  - The margin must also be longer than any run of blocks the maker can mine on its own (R4: a miner working with the maker rolls back the taker's claim, mines up to the refund height without it, then mines the maker's refund).
- **Funding depth.** The maker's lock has the required depth. Otherwise the maker can replace its lock after seeing the secret.
  - btxd: `buildhtlcclaim` refuses unconfirmed funding by default (`min_confirmations` 1).
  - The consumer reference checks the depth of both locks right before the reveal: 20 confirmations on BTX, 6 on BTC.
  - qID 0.8.0: `claimCutoff.fundingConfirmations` (required, one number per input) and `claimCutoff.minConfirmations` (default 1). To get the consumer reference's depth from qID, pass `minConfirmations: 20` on BTX.
- **The lock itself.** The lock is the one agreed on: script, amount and outpoint, seen through sources that agree (S5, S7, I1).

A margin is not a promise. A claim sent with the margin left can still wait in the mempool past the refund height. That is case J3:
- In J3 the taker's claim, sent with the margin left, confirmed only after the short refund opened.
- If nobody refunded, it still confirmed and both sides were paid.
- When a watchtower that could not see the mempool refunded, the refund replaced the claim on the BTX short leg, and the taker lost its side.

## 4. Once the secret is public, no claim is stopped

**When the secret is public:** from the moment a transaction or PSBT that contains it leaves the wallet, to any node, peer, service or co-signer. This holds whether or not that node accepted it. If the wallet does not know whether the first broadcast went out (a crash, a timeout), the secret counts as public. The consumer reference is stricter: it records the secret as exposed before it calls the signer, and never takes that back. For the maker and a watchtower the secret is always public, because they only have it after it was revealed.

From then on no margin and no cutoff stops a claim:
- a fee raise of the taker's claim;
- sending the taker's claim again after a reorg dropped it (R1, the same bytes again);
- the maker's claim of the long leg;
- a watchtower finishing the maker's presigned claim.

The reason: a late claim can still win the race against the refund, and a refused claim loses for certain. Once the maker has the secret it can claim the long leg, so the taker gains nothing by holding back either.

How this looks in the calls:
- **btxd.** A watchtower finishes with `finalizepsbt` and `preimages`, which has no margin option. `buildhtlcclaim` refuses a claim on a final refund by default. Pass `allow_late_claim` only in this case, once the secret is public, never before the reveal.
- **qID.** Leave `claimCutoff` out. It is off unless given. `checkHtlcTerms` with `before: 'reveal'` is a check before the reveal, not a gate afterwards.
- **ML-DSA switch-off.** qID's ML-DSA switch-off rule (`mldsa_cutoff`) is separate from `claimCutoff`. qID never refuses the claim or the refund of an open swap lock (the two-leaf lock `buildHtlc` builds) because of it. It refuses only a new lock, or a presign, whose refund comes too close to the switch-off. Today no switch-off height is set. If one is set, nodes stop relaying ML-DSA spends 960 blocks before it, so plan the timers of a swap with ML-DSA keys to end well before that.

## 5. Watchtowers

This is the minimal watchtower proposed by jpp in the #706 group.

**What it holds:** the maker's presigned claims and refunds at a few fee levels, plus the hashlock, both outpoints and both timers. It holds no key and no money, and it cannot redirect anything, because the signatures fix the inputs, outputs and fees (S2E).

**What it does:**
- **Secret seen** (the maker's lock spent with the preimage, mempool included): it finishes the claim on the other chain at once and steps the fee up until the claim confirms (J2, J4).
- **Short timer reached, the maker's lock unspent, no secret seen:** it sends the maker's refund on the same fee ladder (J1).
- **Never a refund once it has seen the secret.** This holds even if a reorg then removes the block where it saw it (J3, part 3).
- **Never waits for another tower** (J5: one tower down).

**Watch the mempool.** A tower that sees only blocks can refund over a taker's claim that is still waiting in the mempool (J3, part 2).

**An always-on maker without towers** follows the same rules itself (J8).

## 6. Where the numbers come from

The tip, the confirmations and the median time past are only as good as their source. Take them from the wallet's own node, or from several independent sources that must agree, and never from the counterparty.
- S5 runs a lying index or BTC service on each side.
- I1 runs three indexes, of which two must agree.
- The consumer reference asks a quorum of independent index operators and refuses when they disagree.

The time form needs the median time past of the tip, as the node reports it (`getblockchaininfo` `mediantime`). It is never a device clock and never the tip block's own timestamp. A wallet whose chain source does not give that value must not use the time form. As of 16 December 2026, EasyNode's witness does not serve it yet. It serves what height locks need.

## 7. Height locks and time locks

SwapNet v1 uses height locks on BTX. The two kinds follow the same rules, with these differences, which are also btxd's (`src/wallet/htlc_claim_policy.h`):

| | Height lock | Time lock |
|---|---|---|
| The refund is final when | refund height <= tip height | locktime < median time past of the tip (`getblockchaininfo` `mediantime`) |
| A margin M allows signing while | refund height - tip height > M blocks | locktime - median time past > M seconds |

Two rules hold for both kinds:
- A margin is never converted between blocks and seconds.
- Time means the chain's median time past, never a device clock.

## Summary

| Rule | btxd | qID | Demo case |
|---|---|---|---|
| Maker locks only on a deep enough taker lock | (wallet rule) | (wallet rule) | R5, S5, I1 |
| Presign without the secret only with margin | `walletprocesspsbt` `htlc_presign`, `min_refund_margin` | `htlcPresign` | S2, J6 |
| Reveal only with margin and funding depth | `buildhtlcclaim` `min_refund_margin`, `min_confirmations` | `claimCutoff` | S8, R4 |
| Nothing stops a claim once the secret is public | `finalizepsbt` `preimages`; `allow_late_claim` | no `claimCutoff` | R1, R2, J3 |
| Tower: claim on the secret, refund only without it | (tower) | (tower) | J1 to J5, J8 |
