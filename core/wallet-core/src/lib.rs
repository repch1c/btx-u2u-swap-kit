//! Sans-IO core for BTX light-wallet atomic swaps (Richtung A, 19.11.2026).
//!
//! One implementation for both partner wallets: PQ Wallet (Tauri, Rust) links this crate
//! directly, bonuz (React Native) through the JS build in `js/` (wasm2js, no native code). The core never touches the network:
//! the wallet fetches the Esplora bodies and passes them in; the core decides.
//!
//! Ported from the Python reference in `src/btx_swap/btxindex/` and
//! `src/btx_swap/lightwallet/p2mr.py`. The contract between both is the pair of vector files
//! `tests/btxindex/vectors.json` and `tests/lightwallet/p2mr_btxd_vectors.json`.
//!
//! - [`btc`]: the BTC leg's HTLC script and P2WSH address (SwapNet's template); its refund, and since
//!   11.12.2026 the maker's claim, also presigned (sighash without the secret, secret added later)
//! - [`cutoff`]: key profiles of a new BTX lock and the ML-DSA switch-off guard (since 0.2.5)
//! - [`deadlines`]: may the wallet pay, may it claim (RESCUE_AND_DEADLINES.md §4)
//! - [`rescue`]: rescue file v2, write and verify (§3); the BTC refund as sighash out, signature in
//! - `secp` (feature `secp256k1`, default): `k256` for point and signature checks (never signs)
//! - [`tx`]: raw BTX transaction, txid and outputs
//! - [`proof`]: 182-byte block header and merkle branch
//! - [`quorum`]: is a BTX lock real enough to claim (one vote per index operator)
//! - [`json`]: the quorum as one JSON-in, JSON-out call (for bindings)
//! - [`p2mr`]: the P2MR HTLC the wallet locks against, without a node

pub mod btc;
pub mod cutoff;
pub mod deadlines;
pub mod json;
pub mod p2mr;
pub mod proof;
pub mod quorum;
pub mod rescue;
#[cfg(feature = "secp256k1")]
pub mod secp;
pub mod tx;

mod bech32;
mod error;
pub use error::Reject;
