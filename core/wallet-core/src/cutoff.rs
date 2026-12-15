//! The ML-DSA switch-off guard for BTX's swap lock (since 0.2.5), as qID 0.7 spec 7.6 and 7.7.
//!
//! BTX's swap nodes lock with ML-DSA-44 keys only (btxchain/btx issue 1042, 5 December 2026):
//! `mr(htlc_sha256(<H>,<claim>),refund(<T>,<refund>))`. If BTX ever switches ML-DSA off at a
//! disable height `D`, btxd's mempool refuses ML-DSA spends once the next block reaches
//! `max(0, D - 960)` (`IsMLDSADisallowedForMempool`), and blocks refuse them from `D` on. A lock
//! with ML-DSA keys has no other path, so after that window nobody can claim or refund it.
//!
//! The guard therefore stands where a party can still decline, and nowhere else:
//! - a new lock: its refund, first mined in block `max(T, tip) + 1`, plus a margin must stay
//!   below the window;
//! - the reveal (the wallet's claim shows the secret): `tip + 1 + margin` must stay below it.
//!
//! A spend of a lock that is already open is never held back here: refusing it would only leave
//! the coins stuck. Without a disable height (`null`, today on every network) nothing is refused.

use crate::p2mr::MLDSA_SIZE;
use crate::Reject;

/// btxd's `MLDSA_EMERGENCY_RELAY_WINDOW_BLOCKS`.
pub const MLDSA_RELAY_WINDOW_BLOCKS: u64 = 960;
/// The margin when the caller gives none (qID 0.7's default).
pub const DEFAULT_MARGIN_BLOCKS: u32 = 144;
/// Largest accepted margin.
pub const MAX_MARGIN_BLOCKS: u32 = 10_000;
/// Largest tip height (btxd heights are `int32_t`).
pub const MAX_TIP_HEIGHT: u32 = 0x7fff_ffff;
/// Largest disable height. btxd stores "no disable height" as `INT32_MAX`; pass `None` for that.
pub const MAX_DISABLE_HEIGHT: u32 = 0x7fff_fffe;
/// From here on a locktime is a unix time, which the switch-off (counted in blocks) cannot judge.
pub const LOCKTIME_THRESHOLD: u64 = 500_000_000;

/// A new lock or a reveal that reaches the ML-DSA switch-off window.
pub const MLDSA_CUTOFF: Reject = Reject("MLDSA_CUTOFF");
/// A chain state outside its ranges.
pub const BAD_CHAIN_STATE: Reject = Reject("BAD_CHAIN_STATE");
/// An ML-DSA lock without a chain state (pass `null` to say there is none).
pub const CHAIN_STATE_REQUIRED: Reject = Reject("CHAIN_STATE_REQUIRED");
/// An unknown key profile, keys that do not fit it, or a unix time in an ML-DSA lock.
pub const HTLC_KEY_PROFILE: Reject = Reject("HTLC_KEY_PROFILE");

/// Which keys a new BTX lock holds. The caller names it; the core never takes it from the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyProfile {
    /// SLH-DSA-SHAKE-128s on both sides (0.2.4's only lock; the default).
    SlhDsa128s,
    /// ML-DSA-44 on both sides, a block height as locktime: BTX's swap lock.
    MlDsa44,
}

impl KeyProfile {
    /// `"slh-dsa-128s"` or `"ml-dsa-44"`; anything else is `HTLC_KEY_PROFILE`.
    pub fn parse(name: &str) -> Result<Self, Reject> {
        match name {
            "slh-dsa-128s" => Ok(KeyProfile::SlhDsa128s),
            "ml-dsa-44" => Ok(KeyProfile::MlDsa44),
            _ => Err(HTLC_KEY_PROFILE),
        }
    }
}

/// The chain as the wallet's backend reports it (`getblockchaininfo`: `blocks` and
/// `pq_signing.mldsa_disable_height`, which btxd shows only when one is set).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChainState {
    tip_height: u32,
    mldsa_disable_height: Option<u32>,
    margin_blocks: u32,
}

impl ChainState {
    /// Checked: `tip_height` in `0..=2^31-1`, `mldsa_disable_height` in `1..=2^31-2` or `None`,
    /// `margin_blocks` in `0..=10000` (`None`: 144). Anything else is `BAD_CHAIN_STATE`.
    pub fn new(
        tip_height: u64,
        mldsa_disable_height: Option<u64>,
        margin_blocks: Option<u64>,
    ) -> Result<Self, Reject> {
        let tip = u32::try_from(tip_height)
            .ok()
            .filter(|t| *t <= MAX_TIP_HEIGHT)
            .ok_or(BAD_CHAIN_STATE)?;
        let disable = match mldsa_disable_height {
            None => None,
            Some(d) => Some(
                u32::try_from(d)
                    .ok()
                    .filter(|d| (1..=MAX_DISABLE_HEIGHT).contains(d))
                    .ok_or(BAD_CHAIN_STATE)?,
            ),
        };
        let margin = match margin_blocks {
            None => DEFAULT_MARGIN_BLOCKS,
            Some(m) => u32::try_from(m)
                .ok()
                .filter(|m| *m <= MAX_MARGIN_BLOCKS)
                .ok_or(BAD_CHAIN_STATE)?,
        };
        Ok(ChainState {
            tip_height: tip,
            mldsa_disable_height: disable,
            margin_blocks: margin,
        })
    }

    /// The tip height.
    pub fn tip_height(&self) -> u32 {
        self.tip_height
    }

    /// The ML-DSA disable height, if the network has one.
    pub fn mldsa_disable_height(&self) -> Option<u32> {
        self.mldsa_disable_height
    }

    /// The margin in blocks.
    pub fn margin_blocks(&self) -> u32 {
        self.margin_blocks
    }

    /// The first height of btxd's relay window, `max(0, D - 960)`; `None` without a disable height.
    pub fn window_start(&self) -> Option<u64> {
        self.mldsa_disable_height
            .map(|d| u64::from(d).saturating_sub(MLDSA_RELAY_WINDOW_BLOCKS))
    }

    /// The same state with a later tip (the highest tip the caller has seen).
    pub fn with_tip_at_least(&self, tip: u64) -> Self {
        let t = u32::try_from(tip)
            .unwrap_or(MAX_TIP_HEIGHT)
            .min(MAX_TIP_HEIGHT);
        ChainState {
            tip_height: self.tip_height.max(t),
            ..*self
        }
    }
}

/// A new ML-DSA lock with refund locktime `t` (a block height): refused (`MLDSA_CUTOFF`) when its
/// refund, first mined in block `max(t, tip) + 1`, plus the margin reaches the window.
/// `None` (the caller passed an explicit null): no refusal.
pub fn check_new_lock(cs: Option<&ChainState>, t: u64) -> Result<(), Reject> {
    let Some(cs) = cs else { return Ok(()) };
    let Some(window) = cs.window_start() else {
        return Ok(());
    };
    let first = t.max(u64::from(cs.tip_height)).saturating_add(1);
    if first.saturating_add(u64::from(cs.margin_blocks)) >= window {
        return Err(MLDSA_CUTOFF);
    }
    Ok(())
}

/// Before the reveal of an ML-DSA lock: refused (`MLDSA_CUTOFF`) when the next block plus the
/// margin reaches the window, so a claim might not confirm before it. The caller can still stop
/// and take its own coins back by its refund. `None`: no refusal.
pub fn check_reveal(cs: Option<&ChainState>) -> Result<(), Reject> {
    let Some(cs) = cs else { return Ok(()) };
    let Some(window) = cs.window_start() else {
        return Ok(());
    };
    let next = u64::from(cs.tip_height).saturating_add(1);
    if next.saturating_add(u64::from(cs.margin_blocks)) >= window {
        return Err(MLDSA_CUTOFF);
    }
    Ok(())
}

/// The key rules of a new lock under `profile`, run after the lock's derivation succeeded (so every
/// input an earlier version refused keeps its code):
/// - `SlhDsa128s`: no ML-DSA key on either side (`P2MR_KEY_MLDSA`, as 0.2.4);
/// - `MlDsa44`: ML-DSA-44 on both sides and `t` a block height (`HTLC_KEY_PROFILE`): no mixed lock,
///   and no unix time, which cannot be held against a switch-off counted in blocks.
pub fn check_lock_profile(
    profile: KeyProfile,
    claim_pubkey: &[u8],
    refund_pubkey: &[u8],
    t: u64,
) -> Result<(), Reject> {
    match profile {
        KeyProfile::SlhDsa128s => crate::p2mr::check_new_lock_keys(claim_pubkey, refund_pubkey),
        KeyProfile::MlDsa44 => {
            if claim_pubkey.len() != MLDSA_SIZE || refund_pubkey.len() != MLDSA_SIZE {
                return Err(HTLC_KEY_PROFILE);
            }
            if t >= LOCKTIME_THRESHOLD {
                return Err(HTLC_KEY_PROFILE);
            }
            Ok(())
        }
    }
}

/// Whether a lock (read back, e.g. from a rescue file) holds an ML-DSA key on either side.
pub fn lock_has_mldsa(claim_pubkey: &[u8], refund_pubkey: &[u8]) -> bool {
    claim_pubkey.len() == MLDSA_SIZE || refund_pubkey.len() == MLDSA_SIZE
}
