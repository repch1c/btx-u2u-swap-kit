//! secp256k1 checks inside the crate (feature `secp256k1`, on by default), from RustCrypto's `k256`.
//!
//! Verification only. The crate never signs and holds no private key (since 27.11.2026): the wallet
//! signs the sighash with its own key. Here the crate checks that a public key is a point on the
//! curve and that the wallet's signature is valid for the refund key before it builds the
//! transaction. A wallet that brings its own secp256k1 can turn the feature off and verify itself.

use k256::ecdsa::signature::hazmat::PrehashVerifier;
use k256::ecdsa::{Signature, VerifyingKey};

/// Is this a valid compressed point on the curve?
pub fn is_point(pubkey: &[u8]) -> bool {
    VerifyingKey::from_sec1_bytes(pubkey).is_ok()
}

/// Does `der` (strict DER, without the hash type byte) sign `digest` for `pubkey`?
pub fn verify(pubkey: &[u8], digest: &[u8; 32], der: &[u8]) -> bool {
    let (Ok(vk), Ok(sig)) = (
        VerifyingKey::from_sec1_bytes(pubkey),
        Signature::from_der(der),
    ) else {
        return false;
    };
    vk.verify_prehash(digest, &sig).is_ok()
}
