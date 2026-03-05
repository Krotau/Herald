//! Cryptographic helpers for opaque API keys and dashboard sessions.
//!
//! Usage example:
//! - Hash an opaque API key before storing it.
//! - Generate random hex tokens for API keys and dashboard sessions.

use ring::digest::{digest, SHA256};
use ring::rand::{SecureRandom, SystemRandom};

/// Compute a stable SHA-256 hex digest for a secret value.
///
/// Usage example:
/// - `hash_secret("change-me")`
pub(crate) fn hash_secret(raw_value: &str) -> String {
    let digest = digest(&SHA256, raw_value.as_bytes());
    digest.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// Generate a lowercase hex token with `num_bytes` of randomness.
///
/// Usage example:
/// - `generate_token_hex(24)`
pub(crate) fn generate_token_hex(num_bytes: usize) -> Result<String, String> {
    let rng = SystemRandom::new();
    let mut bytes = vec![0u8; num_bytes];
    rng.fill(&mut bytes)
        .map_err(|_| "failed to generate secure random bytes".to_string())?;
    Ok(bytes.into_iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_secret_returns_stable_sha256_hex() {
        assert_eq!(
            hash_secret("change-me"),
            "e2186dbdb1bb4193608605e84f33208765b5693b55edd4f730a719a100eeea6f"
        );
    }

    #[test]
    fn generate_token_hex_respects_length() {
        let token = generate_token_hex(8).expect("token generation should work");
        assert_eq!(token.len(), 16);
        assert!(token.chars().all(|ch| ch.is_ascii_hexdigit()));
    }
}
