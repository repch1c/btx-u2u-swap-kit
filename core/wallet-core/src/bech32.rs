//! Segwit addresses: bech32 (BIP 173) for witness v0, bech32m (BIP 350) for v1 and up.

const CHARSET: &[u8; 32] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";
const BECH32: u32 = 1;
const BECH32M: u32 = 0x2BC8_30A3;

pub(crate) fn charset(d: u8) -> char {
    char::from(CHARSET.get(usize::from(d & 31)).copied().unwrap_or(b'q'))
}

fn polymod(values: impl IntoIterator<Item = u8>) -> u32 {
    const GEN: [u32; 5] = [
        0x3B6A_57B2,
        0x2650_8E6D,
        0x1EA1_19FA,
        0x3D42_33DD,
        0x2A14_62B3,
    ];
    let mut chk: u32 = 1;
    for v in values {
        let top = chk >> 25;
        chk = ((chk & 0x01FF_FFFF) << 5) ^ u32::from(v);
        for (i, g) in GEN.iter().enumerate() {
            if (top >> i) & 1 == 1 {
                chk ^= g;
            }
        }
    }
    chk
}

fn convertbits(data: &[u8]) -> Vec<u8> {
    let (mut acc, mut bits, mut out) = (0u32, 0u32, Vec::new());
    for b in data {
        acc = ((acc << 8) | u32::from(*b)) & 0xFFF; // keep only bits not yet emitted
        bits = bits.wrapping_add(8);
        while bits >= 5 {
            bits = bits.wrapping_sub(5);
            out.push(((acc >> bits) & 31) as u8);
        }
    }
    if bits > 0 {
        out.push(((acc << (5u32.wrapping_sub(bits))) & 31) as u8);
    }
    out
}

/// A witness program as a segwit address (`version` 0 to 16).
pub(crate) fn segwit_address(version: u8, program: &[u8], hrp: &str) -> String {
    let mut data = vec![version & 31];
    data.extend(convertbits(program));
    let h = hrp.as_bytes();
    let expanded = h
        .iter()
        .map(|c| c >> 5)
        .chain([0])
        .chain(h.iter().map(|c| c & 31));
    let constant = if version == 0 { BECH32 } else { BECH32M };
    let pm = polymod(expanded.chain(data.iter().copied()).chain([0; 6])) ^ constant;
    let mut out = format!("{hrp}1");
    out.extend(data.iter().map(|d| charset(*d)));
    out.extend(
        [25u32, 20, 15, 10, 5, 0]
            .iter()
            .map(|s| charset(((pm >> s) & 31) as u8)),
    );
    out
}
