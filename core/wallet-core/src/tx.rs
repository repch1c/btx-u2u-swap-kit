//! Raw BTX transaction: txid and outputs, checked against btxd's serialization.
//!
//! btxd (`src/primitives/transaction.h`, SerializeTransaction) writes
//!   version(4) [0x00 flags] vin vout [witness if flags & 1] [shielded bundle if flags & 2] locktime(4)
//! and the txid is SHA256d of the same form without witness but WITH the shielded bundle
//! (`TX_NO_WITNESS_WITH_SHIELDED`): version [0x00 0x02 if a bundle] vin vout [bundle] locktime.
//! The bundle is not parsed; it is everything between the witness and the locktime.

use sha2::{Digest, Sha256};

use crate::Reject;

/// Largest raw transaction accepted.
pub const MAX_TX_BYTES: usize = 4_000_000;
/// Largest count (inputs, outputs, script length, witness items) accepted.
pub const MAX_ITEMS: u64 = 100_000;

const FORMAT: Reject = Reject("INDEX_TX_FORMAT");

/// SHA256(SHA256(data)).
pub fn sha256d(data: &[u8]) -> [u8; 32] {
    Sha256::digest(Sha256::digest(data)).into()
}

/// Internal byte order to the hex form RPCs and indexes show (reversed).
pub fn display(h: &[u8]) -> String {
    let mut out = String::with_capacity(h.len().saturating_mul(2));
    for b in h.iter().rev() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// One transaction output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxOut {
    /// Atoms, never negative.
    pub value: u64,
    /// The output script.
    pub script: Vec<u8>,
}

/// What the wallet needs from a raw transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedTx {
    /// Display hex.
    pub txid: String,
    /// The outputs in order.
    pub outputs: Vec<TxOut>,
    /// Bytes hashed for the txid.
    pub stripped_size: usize,
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: u64) -> Result<&'a [u8], Reject> {
        let n = usize::try_from(n).map_err(|_| FORMAT)?;
        let end = self.pos.checked_add(n).ok_or(FORMAT)?;
        let out = self.data.get(self.pos..end).ok_or(FORMAT)?;
        self.pos = end;
        Ok(out)
    }

    fn le(&mut self, n: u64) -> Result<u64, Reject> {
        let bytes = self.take(n)?;
        let mut buf = [0u8; 8];
        buf.get_mut(..bytes.len())
            .ok_or(FORMAT)?
            .copy_from_slice(bytes);
        Ok(u64::from_le_bytes(buf))
    }

    fn compact(&mut self) -> Result<u64, Reject> {
        let first = *self.take(1)?.first().ok_or(FORMAT)?;
        let (size, min) = match first {
            0xFD => (2, 0xFD),
            0xFE => (4, 0x1_0000),
            0xFF => (8, 0x1_0000_0000),
            small => return Ok(u64::from(small)),
        };
        let value = self.le(size)?;
        if value < min {
            return Err(FORMAT); // non-canonical length
        }
        Ok(value)
    }

    fn count(&mut self) -> Result<u64, Reject> {
        let n = self.compact()?;
        if n > MAX_ITEMS {
            return Err(FORMAT);
        }
        Ok(n)
    }
}

/// Parse a raw transaction and compute its txid. Any malformation is `INDEX_TX_FORMAT`.
pub fn parse_tx(raw: &[u8]) -> Result<ParsedTx, Reject> {
    if raw.is_empty() || raw.len() > MAX_TX_BYTES {
        return Err(FORMAT);
    }
    let mut r = Reader { data: raw, pos: 0 };
    let version = r.take(4)?;
    let mut flags = 0u8;
    if let (true, Some(0), Some(&f)) = (raw.len() > 6, raw.get(4), raw.get(5)) {
        if f != 0 {
            r.take(2)?;
            flags = f;
            if !matches!(flags, 1..=3) {
                return Err(FORMAT);
            }
        }
    }
    let start_in = r.pos;
    let n_in = r.count()?;
    if n_in == 0 {
        return Err(FORMAT);
    }
    for _ in 0..n_in {
        r.take(36)?;
        let len = r.count()?;
        r.take(len)?;
        r.take(4)?;
    }
    let n_out = r.count()?;
    let mut outputs = Vec::new();
    for _ in 0..n_out {
        let value = r.le(8)?;
        if value > i64::MAX as u64 {
            return Err(FORMAT); // negative as a signed int64
        }
        let len = r.count()?;
        outputs.push(TxOut {
            value,
            script: r.take(len)?.to_vec(),
        });
    }
    let body = raw.get(start_in..r.pos).ok_or(FORMAT)?;
    if flags & 1 != 0 {
        for _ in 0..n_in {
            for _ in 0..r.count()? {
                let len = r.count()?;
                r.take(len)?;
            }
        }
    }
    let lock_at = raw.len().checked_sub(4).ok_or(FORMAT)?;
    if lock_at < r.pos {
        return Err(FORMAT);
    }
    let bundle = raw.get(r.pos..lock_at).ok_or(FORMAT)?;
    let has_bundle = flags & 2 != 0;
    if bundle.is_empty() == has_bundle {
        return Err(FORMAT); // trailing bytes without the flag, or the flag without a bundle
    }
    let locktime = raw.get(lock_at..).ok_or(FORMAT)?;
    let mut stripped = Vec::with_capacity(raw.len());
    stripped.extend_from_slice(version);
    if has_bundle {
        stripped.extend_from_slice(&[0x00, 0x02]);
    }
    stripped.extend_from_slice(body);
    stripped.extend_from_slice(bundle);
    stripped.extend_from_slice(locktime);
    Ok(ParsedTx {
        txid: display(&sha256d(&stripped)),
        outputs,
        stripped_size: stripped.len(),
    })
}
