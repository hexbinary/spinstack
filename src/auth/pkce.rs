//! PKCE (RFC 7636) and the random values a login needs.
//!
//! PKCE proves that whoever exchanges the authorization code is whoever
//! started the login: we send a hash of a random *verifier* when the login
//! starts (the *challenge*), and the verifier itself when exchanging the code.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use secrecy::SecretString;
use sha2::{Digest as _, Sha256};

use crate::Error;

/// A PKCE verifier and its S256 challenge.
#[derive(Debug)]
pub(crate) struct Pkce {
    pub(crate) verifier: SecretString,
    pub(crate) challenge: String,
}

impl Pkce {
    /// A fresh verifier from the OS random number generator.
    pub(crate) fn generate() -> Result<Self, Error> {
        Ok(Self::from_verifier(random_token()?))
    }

    /// The challenge for `verifier`: base64url(SHA-256(verifier)), unpadded.
    fn from_verifier(verifier: String) -> Self {
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        Self {
            verifier: SecretString::from(verifier),
            challenge,
        }
    }
}

/// 32 random bytes as unpadded base64url: 43 URL-safe characters. Used for
/// the PKCE verifier, `state` and `nonce`.
pub(crate) fn random_token() -> Result<String, Error> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| Error::Random)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

#[cfg(test)]
mod tests {
    use secrecy::ExposeSecret as _;

    use super::*;

    #[test]
    fn challenge_matches_the_rfc_7636_example() {
        // RFC 7636, appendix B.
        let pkce = Pkce::from_verifier("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".to_owned());
        assert_eq!(
            pkce.challenge,
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn verifiers_are_long_url_safe_and_fresh() {
        let one = Pkce::generate().unwrap();
        let two = Pkce::generate().unwrap();
        let v = one.verifier.expose_secret();
        // RFC 7636 asks for 43 to 128 characters from [A-Za-z0-9-._~].
        assert_eq!(v.len(), 43);
        assert!(
            v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        );
        assert_ne!(v, two.verifier.expose_secret());
    }
}
