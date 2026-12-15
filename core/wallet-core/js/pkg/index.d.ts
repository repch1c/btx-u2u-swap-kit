// Types for btx-swap-core (JS build of the Rust crate), protocol 2. Hex is lowercase.
// Amounts (sats, atoms, value, fee, min_value) are DECIMAL STRINGS, in and out: a JS number is
// exact only up to 2^53 - 1, so it is refused (JS_AMOUNT). Heights, depths and indexes are numbers.
// The core never signs and never makes random bytes. Every call returns the result or { error: CODE }.
// Since 0.2.2: JSON with a key twice is refused, rescue_confirm needs the core's own bytes, a request
// over 32 MiB is { error: 'JS_INPUT_TOO_LARGE' }; after a trap inside the module every call throws
// Error('CORE_BROKEN').
// Since 0.2.3: rescue_claim_check uses the file's T_btx (a t_btx in the request must equal it, else
// RESCUE_T_BTX); plan and may_claim refuse a T of 500000000 or more and a claim_margin of 0.
// Since 0.2.4: p2mr_htlc and rescue_create refuse an ML-DSA-44 key on either side of the BTX lock
// (P2MR_KEY_MLDSA, checked after every other rule); reading a rescue file with ML-DSA keys still works.
// Since 0.2.5: key_profile 'ml-dsa-44' builds BTX's swap lock (ML-DSA-44 keys on both sides, a block
// height; else HTLC_KEY_PROFILE) and needs chain_state (else CHAIN_STATE_REQUIRED; null: no guard):
// a new lock whose refund reaches the ML-DSA switch-off window is refused (MLDSA_CUTOFF), and so is a
// claim (the reveal) of a lock with an ML-DSA key once the next block plus the margin reaches it.
// Without key_profile everything answers as in 0.2.4. New command: mldsa_guard.

export type Refusal = { error: string };
/** Decimal string, no sign, no leading zero, at most 2^64 - 1, e.g. "125000000". */
export type Amount = string;
export type Params =
  | 'proposed_mainnet'
  | 'lab'
  | { btc_spacing_s: number; btx_spacing_s: number; maker_window_s: number; claim_margin: number; min_depth: number };
export type Chain = 'main' | 'test' | 'regtest';
/** Since 0.2.5. Absent: 'slh-dsa-128s' (0.2.4's lock). 'ml-dsa-44': BTX's swap lock. */
export type KeyProfile = 'slh-dsa-128s' | 'ml-dsa-44';
/**
 * Since 0.2.5, as the wallet's backend reports it (getblockchaininfo: blocks, and
 * pq_signing.mldsa_disable_height, which btxd shows only when set). Exactly these fields.
 * tip_height 0..2^31-1; mldsa_disable_height 1..2^31-2 or null (none: pass null, never 2^31-1);
 * margin_blocks 0..10000, default 144. Anything else: BAD_CHAIN_STATE.
 * The ML-DSA window starts at max(0, mldsa_disable_height - 960).
 */
export type ChainState = { tip_height: number; mldsa_disable_height: number | null; margin_blocks?: number };

/** One index operator's Esplora answer, as fetched (see the core's json module). */
export type IndexAnswer =
  | { operator: string; unavailable: string }
  | {
      operator: string;
      tip_height?: unknown; tx_hex?: unknown; status?: unknown; outspend?: unknown;
      merkle?: unknown; header_hex?: unknown; hash_at_height?: unknown;
    };

export type Verdict = {
  ok: boolean; code: string; depth: number; block_hash: string | null; height: number | null;
  tip_max: number | null;
  votes: { operator: string; outcome: string; tip: number | null; block_hash: string | null;
           height: number | null; detail: string; proven: boolean }[];
};

export type RescueSummary = {
  hash: string; btc_address: string; btc_script: string; btc_refund_height: number;
  btc_refund_pub: string; btc_refund_key_ref: string; sats: Amount; atoms: Amount;
  btx_address: string; btx_descriptor: string; btx_refund_height: number; claim_key_ref: string;
  funding: { txid: string; vout: number; value: Amount } | null;
  lock: { txid: string } | null;
};

export type Request =
  | { cmd: 'version' }
  | { cmd: 'decide'; request: { txid: string; vout: number; script_hex: string; min_value: Amount; min_depth: number };
      answers: IndexAnswer[]; quorum?: number }
  | { cmd: 'p2mr_htlc'; chain: Chain; hash: string; claim_pub: string; refund_locktime: number; refund_pub: string;
      /** Since 0.2.5. 'ml-dsa-44' needs chain_state (or null). */ key_profile?: KeyProfile; chain_state?: ChainState | null }
  /** Since 0.2.5: the switch-off guard alone. new_lock: max(refund_height, tip) + 1 + margin must stay below the
   *  window; reveal: tip + 1 + margin must. chain_state is required; null refuses nothing. */
  | { cmd: 'mldsa_guard'; act: 'new_lock'; refund_height: number; chain_state: ChainState | null }
  | { cmd: 'mldsa_guard'; act: 'reveal'; chain_state: ChainState | null }
  | { cmd: 'btc_htlc'; chain: Chain; hash: string; claim_pub: string; refund_pub: string; refund_height: number }
  | { cmd: 'plan'; params: Params; h_btc: number; t_btc: number; h_btx: number; t_btx: number }
  | { cmd: 'may_claim'; params: Params; verdict: { ok: boolean; code: string; tip_max: number | null }; t_btx: number }
  | { cmd: 'rescue_create';
      terms: { chain: Chain; maker_btc_claim_pub: string; maker_btx_refund_pub: string; btc_refund_height: number;
               btx_refund_height: number; sats: Amount; atoms: Amount; min_depth: number };
      /** 32 bytes from the wallet's CSPRNG (crypto.getRandomValues). */ secret: string;
      /** The wallet's own compressed secp256k1 key for the BTC refund (33 bytes). */ btc_refund_pub: string;
      /** How the wallet finds that key again (e.g. a derivation path); never the key. 1-200 chars. */ btc_refund_key_ref: string;
      btx_claim_pub: string; claim_key_ref: string;
      /** Since 0.2.5, for the maker's BTX lock, as in p2mr_htlc. */ key_profile?: KeyProfile; chain_state?: ChainState | null }
  | { cmd: 'rescue_load'; file: string }
  | { cmd: 'rescue_confirm'; file: string; read_back: string }
  | { cmd: 'rescue_with_funding'; file: string; txid: string; vout: number; value: Amount }
  | { cmd: 'rescue_with_lock'; file: string; txid: string; vout: number }
  /** Since 0.2.5: a lock with an ML-DSA key needs chain_state (or null); at the switch-off window the answer is
   *  claim: false, reason 'MLDSA_CUTOFF' (do not reveal; take the BTC back by the refund). */
  | { cmd: 'rescue_claim_check'; file: string; answers: IndexAnswer[]; quorum?: number; params: Params; t_btx?: number;
      chain_state?: ChainState | null }
  /** Step 1: the BIP143 sighash the wallet signs (ECDSA secp256k1, low S) with its refund key. */
  | { cmd: 'rescue_btc_refund_sighash'; file: string; destination: string; fee: Amount }
  /** Step 2: same destination and fee, plus the signature (strict DER, WITHOUT the 01 hash type byte). */
  | { cmd: 'rescue_btc_refund_finish'; file: string; destination: string; fee: Amount; signature: string };

export type Answer<R extends Request> =
  R extends { cmd: 'version' } ? { protocol: number; core: string }
  : R extends { cmd: 'decide' } ? Verdict
  : R extends { cmd: 'p2mr_htlc' } ? { descriptor: string; script_pubkey: string; address: string; merkle_root: string; claim_leaf: string; refund_leaf: string }
  : R extends { cmd: 'btc_htlc' } ? { script: string; script_pubkey: string; address: string }
  : R extends { cmd: 'plan' | 'may_claim' | 'rescue_confirm' | 'mldsa_guard' } ? { ok: true }
  : R extends { cmd: 'rescue_create' } ? { file: string; summary: RescueSummary }
  : R extends { cmd: 'rescue_load' } ? RescueSummary
  : R extends { cmd: 'rescue_with_funding' | 'rescue_with_lock' } ? { file: string }
  : R extends { cmd: 'rescue_claim_check' } ? { verdict: Verdict; claim: boolean; reason: string | null }
  : R extends { cmd: 'rescue_btc_refund_sighash' } ? { sighash: string }
  : R extends { cmd: 'rescue_btc_refund_finish' } ? { tx: string }
  : never;

/** The one call. The rescue `file` is the exact text the wallet stored (pass it, do not re-serialize). */
export function call<R extends Request>(request: R): Answer<R> | Refusal;
/** JSON text in, JSON text out. */
export function callRaw(text: string): string;
