//! Deadline rules for the light wallet (RESCUE_AND_DEADLINES.md §4).
//!
//! Before paying (`PLAN_DEADLINES`):
//! ```text
//! (T_btc − h_btc) · btc_spacing  ≥  (T_btx − h_btx) · btx_spacing + maker_window
//! T_btx − h_btx                  >  claim_margin + min_depth
//! ```
//! Before claiming: the quorum says LOCK_OK and `T_btx − tip_max ≥ claim_margin`, where `tip_max`
//! is the HIGHEST tip any index reported. Never claim once the refund path is reachable.
//!
//! Both refuse (since 0.2.3) a `T` that is not a block height (above `MAX_REFUND_HEIGHT`, i.e. a
//! unix time to the node) and a `claim_margin` of 0: at `tip == T_btx` the maker's refund is
//! already accepted, so at least one block must be left.

use crate::btc::MAX_REFUND_HEIGHT;
use crate::quorum::Verdict;
use crate::Reject;

/// The numbers the rules use. All values are proposals until measured (§4.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Params {
    /// Seconds per BTC block assumed for the BTC leg.
    pub btc_spacing_s: u64,
    /// Seconds per BTX block assumed for the BTX leg.
    pub btx_spacing_s: u64,
    /// Time the maker needs to claim the BTC after the BTX claim revealed the secret.
    pub maker_window_s: u64,
    /// The wallet claims only while at least this many BTX blocks remain before the refund.
    pub claim_margin: u64,
    /// Depth the BTX lock must reach before the claim.
    pub min_depth: u64,
}

impl Params {
    /// §4.3 proposed mainnet starting values (for discussion, not measured).
    pub const PROPOSED_MAINNET: Params = Params {
        btc_spacing_s: 600,
        btx_spacing_s: 90,
        maker_window_s: 43_200,
        claim_margin: 60,
        min_depth: 10,
    };
    /// The values of the regtest lab (`qual/lightwallet_706_lab.py`).
    pub const LAB: Params = Params {
        btc_spacing_s: 600,
        btx_spacing_s: 90,
        maker_window_s: 3_600,
        claim_margin: 10,
        min_depth: 3,
    };
}

const PLAN: Reject = Reject("PLAN_DEADLINES");
const DEADLINE: Reject = Reject("CLAIM_DEADLINE");

/// A refund deadline the rules can use: a block height, not a unix time.
fn is_height(t: u64) -> bool {
    t <= u64::from(MAX_REFUND_HEIGHT)
}

/// May the wallet show the BTC address for these refund heights? `h_*` are the current heights.
pub fn plan(p: &Params, h_btc: u64, t_btc: u64, h_btx: u64, t_btx: u64) -> Result<(), Reject> {
    if !is_height(t_btc) || !is_height(t_btx) || p.claim_margin == 0 {
        return Err(PLAN);
    }
    let btc_leg = t_btc.checked_sub(h_btc).ok_or(PLAN)?;
    let btx_leg = t_btx.checked_sub(h_btx).ok_or(PLAN)?; // a leg of 0 fails both rules below
    let btc_left = btc_leg.checked_mul(p.btc_spacing_s).ok_or(PLAN)?;
    let need = btx_leg
        .checked_mul(p.btx_spacing_s)
        .and_then(|s| s.checked_add(p.maker_window_s))
        .ok_or(PLAN)?;
    let floor = p.claim_margin.checked_add(p.min_depth).ok_or(PLAN)?;
    if btc_left >= need && btx_leg > floor {
        Ok(())
    } else {
        Err(PLAN)
    }
}

/// May the wallet claim the BTX now? `Ok(())` means claim; otherwise the reason to wait or stop:
/// the quorum's own code, `CLAIM_NO_TIP` or `CLAIM_DEADLINE` (too close to the maker's refund;
/// the wallet must not claim any more and refunds its BTC after `T_btc` instead).
pub fn may_claim(p: &Params, verdict: &Verdict, t_btx: u64) -> Result<(), Reject> {
    if !verdict.ok {
        return Err(Reject(verdict.code));
    }
    let tip = verdict.tip_max.ok_or(Reject("CLAIM_NO_TIP"))?;
    if !is_height(t_btx) || p.claim_margin == 0 {
        return Err(DEADLINE);
    }
    match t_btx.checked_sub(tip) {
        Some(left) if left >= p.claim_margin => Ok(()),
        _ => Err(DEADLINE),
    }
}
