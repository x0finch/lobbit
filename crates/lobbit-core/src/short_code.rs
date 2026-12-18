//! Short code shown on both screens while confirming trust.
//!
//! Both sides derive it from the two certificate fingerprints, so nothing extra is exchanged.
//! A machine in the middle that substitutes either key changes the code on at least one side.

use sha2::{Digest, Sha256};

use crate::types::{Fingerprint, ShortCode};

const DOMAIN: &[u8] = b"lobbit/short-code/v1";

/// Derive the code for a pair of devices. The result does not depend on argument order.
pub fn derive(a: &Fingerprint, b: &Fingerprint) -> ShortCode {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let digest = Sha256::new()
        .chain_update(DOMAIN)
        .chain_update(lo.0)
        .chain_update(hi.0)
        .finalize();
    let n = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]);
    ShortCode((n % 10_000) as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symmetric() {
        let a = Fingerprint([1; 32]);
        let b = Fingerprint([2; 32]);
        assert_eq!(derive(&a, &b), derive(&b, &a));
    }

    #[test]
    fn changes_when_a_key_changes() {
        let a = Fingerprint([1; 32]);
        let b = Fingerprint([2; 32]);
        let c = Fingerprint([3; 32]);
        assert_ne!(derive(&a, &b), derive(&a, &c));
    }

    #[test]
    fn always_four_digits() {
        assert_eq!(ShortCode(42).to_string(), "0042");
    }
}
