//! The OAuth token set a logged-in client holds.

use std::time::Duration;

use jiff::Timestamp;
use secrecy::SecretString;

/// An access token, the refresh token that renews it, and when the access
/// token expires.
///
/// The tokens are [`SecretString`]s: `{:?}` prints `[REDACTED]`, and the
/// memory is wiped when they are dropped. Reading one takes an explicit
/// [`ExposeSecret::expose_secret`](secrecy::ExposeSecret::expose_secret)
/// call, which is easy to spot in review.
#[derive(Debug, Clone)]
pub struct TokenSet {
    /// Sent as `Authorization: Bearer` on every request.
    pub access_token: SecretString,
    /// Exchanged for a new token set. Peloton rotates it: after a refresh,
    /// only the new one works.
    pub refresh_token: Option<SecretString>,
    /// When `access_token` stops working.
    pub expires_at: Timestamp,
}

impl TokenSet {
    /// Whether the access token expires within `margin` of `now`, and so
    /// should be refreshed before use.
    ///
    /// `now` is a parameter, not read from the clock here, so tests can pick
    /// it.
    #[must_use]
    pub fn expires_within(&self, now: Timestamp, margin: Duration) -> bool {
        // A margin too large to add to `now` means "everything is expiring".
        match jiff::SignedDuration::try_from(margin)
            .ok()
            .and_then(|m| now.checked_add(m).ok())
        {
            Some(deadline) => self.expires_at <= deadline,
            None => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(expires_at: Timestamp) -> TokenSet {
        TokenSet {
            access_token: SecretString::from("synthetic-access"),
            refresh_token: Some(SecretString::from("synthetic-refresh")),
            expires_at,
        }
    }

    #[test]
    fn expiry_respects_the_margin() {
        let now = Timestamp::from_second(1_800_000_000).unwrap();
        let set = tokens(Timestamp::from_second(1_800_000_000 + 600).unwrap());
        assert!(!set.expires_within(now, Duration::from_secs(300)));
        assert!(set.expires_within(now, Duration::from_secs(600)));
        assert!(set.expires_within(now, Duration::from_secs(900)));
        assert!(set.expires_within(now, Duration::MAX));
    }

    #[test]
    fn debug_never_shows_the_tokens() {
        let shown = format!("{:?}", tokens(Timestamp::UNIX_EPOCH));
        assert!(!shown.contains("synthetic"), "{shown}");
        assert!(shown.contains("REDACTED"), "{shown}");
    }
}
