//! Is a BTX lock real enough to claim? One vote per index operator, then a strict quorum.
//!
//! [`judge`] checks one operator's answer on its own. Every fact that can be proven is proven:
//!   - the raw transaction hashes to the requested txid (else INVALID: the index lies or is broken);
//!   - its output `vout` pays exactly the expected script and at least `min_value` (else
//!     WRONG_OUTPUT: the transaction is authentic, so one index suffices to refuse the lock);
//!   - the output is not spent (SPENT: the maker may have refunded already);
//!   - a confirmation names a block, and the index's own block at that height is the same block
//!     (else STALE); an index that offers a proof (not every index serves /merkle-proof and
//!     /header) must offer a complete one: the 182-byte header hashes to the block hash and the
//!     merkle branch leads from the txid to its merkle root (else INVALID);
//!   - the index's tip is not below that block.
//!
//! What cannot be proven without proof of work is that the block is on the heaviest chain and how
//! deep it is. [`decide`] takes that from at least `quorum` different operators:
//!   - any INVALID, WRONG_OUTPUT or SPENT vote refuses (a liar can delay, not steal);
//!   - all confirming operators must name the same block and height (else LOCK_DISAGREE);
//!   - an index that has reached that height but says "not found", "unconfirmed" or names another
//!     block there contradicts the others: LOCK_DISAGREE (an index below that height is behind and
//!     does not count);
//!   - at least `quorum` operators must confirm (LOCK_QUORUM), at least one of them with a valid
//!     proof of inclusion (LOCK_UNPROVEN), and the SMALLEST depth among them must reach
//!     `min_depth` (LOCK_TOO_SHALLOW). An index that inflates its tip cannot deepen the lock.
//!
//! Only LOCK_OK allows the claim. Every other code means: do not claim now, ask again later; the
//! wallet's refund deadline still protects the BTC.
//!
//! The index answers are taken as the parsed Esplora JSON bodies ([`serde_json::Value`]) so that
//! every type check happens here, inside the audited core, and not in the wallet.

use serde_json::Value;

use crate::proof::{decode_hex, header_hash, in_block};
use crate::tx::parse_tx;
use crate::Reject;

/// Largest `min_depth` a request may ask for.
pub const MAX_DEPTH: u64 = 1_000_000;
const MAX_HEIGHT: u64 = 1 << 31;

const REQUEST: Reject = Reject("INDEX_REQUEST");
const CONFIG: Reject = Reject("INDEX_QUORUM_CONFIG");

fn is_hex(s: &str) -> bool {
    s.len() % 2 == 0 && s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && is_hex(s)
}

/// The lock the wallet asks about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockRequest {
    txid: String,
    vout: u64,
    script: Vec<u8>,
    min_value: u64,
    min_depth: u64,
}

impl LockRequest {
    /// `txid`: display hex as the maker reported it (untrusted, only used to look up).
    /// `script_hex`: the HTLC output script the wallet derived itself (lowercase hex).
    /// `min_value`: atoms. `min_depth`: 1 to [`MAX_DEPTH`].
    pub fn new(
        txid: &str,
        vout: u64,
        script_hex: &str,
        min_value: u64,
        min_depth: u64,
    ) -> Result<Self, Reject> {
        if !is_hex64(txid) || !is_hex(script_hex) || script_hex.is_empty() {
            return Err(REQUEST);
        }
        if min_value == 0 || !(1..=MAX_DEPTH).contains(&min_depth) {
            return Err(REQUEST);
        }
        let script = decode_hex(script_hex).ok_or(REQUEST)?;
        Ok(Self {
            txid: txid.to_owned(),
            vout,
            script,
            min_value,
            min_depth,
        })
    }

    /// The requested txid (display hex).
    pub fn txid(&self) -> &str {
        &self.txid
    }
}

/// What one operator's index answered, as fetched (Esplora JSON and text bodies).
/// `Value::Null` stands for "not given"; for `tx_hex` it means the index does not know the
/// transaction (HTTP 404).
#[derive(Debug, Clone, PartialEq)]
pub struct Observation {
    /// Operator name; one vote per operator.
    pub operator: String,
    /// /blocks/tip/height
    pub tip_height: Value,
    /// /tx/:txid/hex
    pub tx_hex: Value,
    /// /tx/:txid/status
    pub status: Value,
    /// /tx/:txid/outspend/:vout
    pub outspend: Value,
    /// /tx/:txid/merkle-proof
    pub merkle: Value,
    /// /block/:hash/header
    pub header_hex: Value,
    /// /block-height/:height
    pub hash_at_height: Value,
}

/// One operator's answer: either what it said, or that it could not be reached.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// The index answered.
    Seen(Observation),
    /// The index was not reachable.
    Unavailable {
        /// Operator name.
        operator: String,
        /// Short reason, never a URL or token.
        reason: String,
    },
}

impl Answer {
    /// The operator this answer came from.
    pub fn operator(&self) -> &str {
        match self {
            Answer::Seen(o) => &o.operator,
            Answer::Unavailable { operator, .. } => operator,
        }
    }
}

/// How one operator's answer was judged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Outcome {
    /// Confirmed in the index's best chain.
    Confirmed,
    /// Known, not yet in a block.
    Unconfirmed,
    /// Not known to the index.
    NotFound,
    /// The lock output is already spent.
    Spent,
    /// The transaction is authentic but does not pay the expected lock.
    WrongOutput,
    /// The index names a block that is not its own block at that height.
    Stale,
    /// The answer is malformed or provably false.
    Invalid,
    /// The index was not reachable.
    Unavailable,
}

impl Outcome {
    /// The name the Python reference uses.
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Confirmed => "CONFIRMED",
            Outcome::Unconfirmed => "UNCONFIRMED",
            Outcome::NotFound => "NOT_FOUND",
            Outcome::Spent => "SPENT",
            Outcome::WrongOutput => "WRONG_OUTPUT",
            Outcome::Stale => "STALE",
            Outcome::Invalid => "INVALID",
            Outcome::Unavailable => "UNAVAILABLE",
        }
    }
}

/// One operator's vote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vote {
    /// Operator name.
    pub operator: String,
    /// The judgement.
    pub outcome: Outcome,
    /// The tip height the index reported, if it was a valid height.
    pub tip: Option<u64>,
    /// The block the index named (display hex).
    pub block_hash: Option<String>,
    /// The height the index named.
    pub height: Option<u64>,
    /// Short reason for INVALID / WRONG_OUTPUT / UNAVAILABLE.
    pub detail: String,
    /// This index proved the inclusion (header + merkle branch).
    pub proven: bool,
}

impl Vote {
    fn new(operator: &str, outcome: Outcome, tip: Option<u64>) -> Self {
        Self {
            operator: operator.to_owned(),
            outcome,
            tip,
            block_hash: None,
            height: None,
            detail: String::new(),
            proven: false,
        }
    }

    fn invalid(operator: &str, tip: Option<u64>, detail: &str) -> Self {
        Self {
            detail: detail.to_owned(),
            ..Self::new(operator, Outcome::Invalid, tip)
        }
    }

    fn wrong(operator: &str, tip: u64, detail: &str) -> Self {
        Self {
            detail: detail.to_owned(),
            ..Self::new(operator, Outcome::WrongOutput, Some(tip))
        }
    }
}

/// The quorum's decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    /// Only true for `LOCK_OK`.
    pub ok: bool,
    /// `LOCK_OK` or the reason not to claim now.
    pub code: &'static str,
    /// Every operator's vote, in answer order.
    pub votes: Vec<Vote>,
    /// The agreed block, once the confirming operators agree.
    pub block_hash: Option<String>,
    /// The agreed height.
    pub height: Option<u64>,
    /// The smallest depth among the confirming operators (0 if not computed).
    pub depth: u64,
    /// The HIGHEST tip any answering index reported. A wallet's deadline rule uses this, never
    /// the lowest: an index that under-reports the tip could make it claim too late.
    pub tip_max: Option<u64>,
}

fn height(value: &Value) -> Option<u64> {
    value.as_u64().filter(|h| *h <= MAX_HEIGHT)
}

/// Judge one operator's answer on its own.
pub fn judge(req: &LockRequest, answer: &Answer) -> Vote {
    let obs = match answer {
        Answer::Unavailable { operator, reason } => {
            return Vote {
                detail: reason.chars().take(80).collect(),
                ..Vote::new(operator, Outcome::Unavailable, None)
            };
        }
        Answer::Seen(obs) => obs,
    };
    let op = obs.operator.as_str();
    let Some(tip) = height(&obs.tip_height) else {
        return Vote::invalid(op, None, "tip");
    };
    let t = Some(tip);
    let tx_hex = match &obs.tx_hex {
        Value::Null => return Vote::new(op, Outcome::NotFound, t),
        Value::String(s) if is_hex(s) => s,
        _ => return Vote::invalid(op, t, "tx hex"),
    };
    let Some(Ok(tx)) = decode_hex(tx_hex).map(|raw| parse_tx(&raw)) else {
        return Vote::invalid(op, t, "tx format");
    };
    if tx.txid != req.txid {
        return Vote::invalid(op, t, "txid");
    }
    if tx.stripped_size == 64 {
        return Vote::invalid(op, t, "64-byte tx"); // merkle ambiguity (CVE-2017-12842)
    }
    let Some(out) = usize::try_from(req.vout)
        .ok()
        .and_then(|i| tx.outputs.get(i))
    else {
        return Vote::wrong(op, tip, "no such output");
    };
    if out.script != req.script {
        return Vote::wrong(op, tip, "script");
    }
    if out.value < req.min_value {
        return Vote::wrong(op, tip, "value");
    }
    let Some(spent) = obs.outspend.get("spent").and_then(Value::as_bool) else {
        return Vote::invalid(op, t, "outspend");
    };
    if spent {
        return Vote::new(op, Outcome::Spent, t);
    }
    let Some(confirmed) = obs.status.get("confirmed").and_then(Value::as_bool) else {
        return Vote::invalid(op, t, "status");
    };
    if !confirmed {
        return Vote::new(op, Outcome::Unconfirmed, t);
    }
    let h = obs.status.get("block_height").and_then(height);
    let block = obs
        .status
        .get("block_hash")
        .and_then(Value::as_str)
        .filter(|b| is_hex64(b));
    let (Some(h), Some(block)) = (h, block) else {
        return Vote::invalid(op, t, "status");
    };
    if tip < h {
        return Vote::invalid(op, t, "tip below block");
    }
    let proven = !obs.merkle.is_null() || !obs.header_hex.is_null();
    if proven {
        if let Some(vote) = check_proof(obs, &tx.txid, tip, block, h) {
            return vote;
        }
    }
    let mut vote = Vote::new(op, Outcome::Stale, t);
    vote.block_hash = Some(block.to_owned());
    vote.height = Some(h);
    if obs.hash_at_height.as_str() == Some(block) {
        vote.outcome = Outcome::Confirmed; // in this index's own best chain
        vote.proven = proven;
    }
    vote
}

/// An index that offers a proof must offer a complete and valid one (else INVALID).
fn check_proof(obs: &Observation, txid: &str, tip: u64, block: &str, h: u64) -> Option<Vote> {
    let op = obs.operator.as_str();
    let bad = |detail| Some(Vote::invalid(op, Some(tip), detail));
    let proof = match &obs.merkle {
        Value::Object(p) if p.get("block_height").and_then(Value::as_u64) == Some(h) => p,
        _ => return bad("merkle"),
    };
    let branch: Option<Vec<String>> = match proof.get("merkle") {
        Some(Value::Array(items)) => items
            .iter()
            .map(|b| b.as_str().filter(|s| is_hex64(s)).map(str::to_owned))
            .collect(),
        _ => None,
    };
    let Some(branch) = branch else {
        return bad("merkle");
    };
    let pos = proof.get("pos").and_then(|p| match p.as_i64() {
        Some(i) => Some(i128::from(i)),
        None => p.as_u64().map(i128::from),
    });
    let Some(pos) = pos else { return bad("merkle") };
    let header = match &obs.header_hex {
        Value::String(s) if is_hex(s) => decode_hex(s),
        _ => None,
    };
    let Some(header) = header else {
        return bad("header");
    };
    let hash_ok = header_hash(&header).map(|hh| hh == block);
    let in_ok = in_block(txid, &branch, pos, &header);
    match (hash_ok, in_ok) {
        (Ok(true), Ok(true)) => None,
        _ => bad("proof"),
    }
}

/// Decide over the answers of different operators. `quorum` must be at least 2, operators must be
/// distinct, non-empty, and at least `quorum` many (else `INDEX_QUORUM_CONFIG`).
pub fn decide(req: &LockRequest, answers: &[Answer], quorum: usize) -> Result<Verdict, Reject> {
    let ops: Vec<&str> = answers.iter().map(Answer::operator).collect();
    let distinct: std::collections::BTreeSet<&str> = ops.iter().copied().collect();
    if quorum < 2 || distinct.len() != ops.len() || ops.len() < quorum {
        return Err(CONFIG);
    }
    if ops.iter().any(|o| o.is_empty()) {
        return Err(CONFIG);
    }
    let votes: Vec<Vote> = answers.iter().map(|a| judge(req, a)).collect();
    let tip_max = votes.iter().filter_map(|v| v.tip).max();
    let mut verdict = Verdict {
        ok: false,
        code: "",
        votes,
        block_hash: None,
        height: None,
        depth: 0,
        tip_max,
    };
    verdict.code = rule(req, &mut verdict, quorum);
    verdict.ok = verdict.code == "LOCK_OK";
    Ok(verdict)
}

fn rule(req: &LockRequest, v: &mut Verdict, quorum: usize) -> &'static str {
    let has = |o: Outcome| v.votes.iter().any(|x| x.outcome == o);
    for (code, kind) in [
        ("LOCK_INDEX_INVALID", Outcome::Invalid),
        ("LOCK_WRONG_OUTPUT", Outcome::WrongOutput),
        ("LOCK_SPENT", Outcome::Spent),
    ] {
        if has(kind) {
            return code;
        }
    }
    let confirmed: Vec<&Vote> = v
        .votes
        .iter()
        .filter(|x| x.outcome == Outcome::Confirmed)
        .collect();
    let Some(first) = confirmed.first() else {
        let all_down = v.votes.iter().all(|x| x.outcome == Outcome::Unavailable);
        return if all_down {
            "LOCK_UNAVAILABLE"
        } else {
            "LOCK_NOT_CONFIRMED"
        };
    };
    let (block, h) = (first.block_hash.clone(), first.height);
    if confirmed
        .iter()
        .any(|x| x.block_hash != block || x.height != h)
    {
        return "LOCK_DISAGREE";
    }
    let Some(h) = h else { return "LOCK_DISAGREE" }; // unreachable: CONFIRMED carries a height
    v.block_hash = block;
    v.height = Some(h);
    let behind_ok = v.votes.iter().all(|x| {
        !matches!(
            x.outcome,
            Outcome::NotFound | Outcome::Unconfirmed | Outcome::Stale
        ) || x.tip.is_none_or(|t| t < h)
    });
    if !behind_ok {
        return "LOCK_DISAGREE";
    }
    let min_tip = confirmed.iter().filter_map(|x| x.tip).min().unwrap_or(h);
    // min_tip >= h: judge refuses a tip below the block.
    v.depth = min_tip.saturating_sub(h).saturating_add(1);
    if confirmed.len() < quorum {
        return "LOCK_QUORUM";
    }
    if !confirmed.iter().any(|x| x.proven) {
        return "LOCK_UNPROVEN";
    }
    if v.depth < req.min_depth {
        return "LOCK_TOO_SHALLOW";
    }
    "LOCK_OK"
}
