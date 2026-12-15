"""BTX index quorum (Richtung A, step A2, 17.11.2026).

A light wallet without its own BTX node (PQ Wallet, bonuz) learns about the maker's BTX lock from
Esplora index servers. Its claim carries the swap secret, so a claim built on a lie hands the
secret to the maker for nothing. This package decides whether a BTX lock is real enough to claim:

  - every answer is checked on its own first (`quorum.judge`): the raw transaction must hash to the
    requested txid, the output must be the expected script and at least the expected value, the
    block header must hash to the reported block hash, and the merkle branch must lead from the
    txid to that header's merkle root;
  - then the answers of different OPERATORS are compared (`quorum.decide`): at least `quorum` (>= 2)
    operators must confirm the same block at the same height, no answering index that has reached
    that height may contradict it, and the smallest depth among them must reach `min_depth`.

A lying or broken index can delay a claim (the wallet then waits or refunds after its deadline),
but it cannot make the wallet claim alone. What stays trusted: that `quorum` operators do not
collude, and that none of them is the maker. Proof of work is not checked (MatMul).

Pure functions in `tx`, `proof` and `quorum`; network access only in `esplora`.
"""
