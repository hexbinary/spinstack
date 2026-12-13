//! The crate's error types.
//!
//! No error carries a response body, a token or a password: any of them can
//! hold personal data or credentials, and errors end up in logs.

use std::time::Duration;

/// Everything that can go wrong talking to Peloton.
///
/// `#[non_exhaustive]` means callers must keep a `_ =>` arm when matching, so
/// adding a variant later is not a breaking change.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// No usable token and no way to log in unattended: a person has to log
    /// in again.
    #[error("login required: no usable token and no password source")]
    LoginRequired,

    /// Peloton refused the username or password. Never retried.
    #[error("login rejected by Peloton")]
    LoginRejected,

    /// Peloton is rate limiting this client.
    #[error("rate limited by Peloton")]
    RateLimited {
        /// How long Peloton asked us to wait, when it said.
        retry_after: Option<Duration>,
    },

    /// The requested object does not exist, or is not visible to this
    /// account.
    #[error("not found")]
    NotFound,

    /// Peloton reported success for a write, but reading back shows it was
    /// not applied.
    #[error("write not reflected: expected {expected}, found {found}")]
    NotReflected {
        /// What the write should have produced, summarised.
        expected: String,
        /// What reading back found, summarised.
        found: String,
    },

    /// A response did not have the shape spinstack relies on.
    #[error("unexpected response shape at `{path}`")]
    Decode {
        /// Where in the response decoding failed, e.g. `workouts[3].ride.id`.
        path: String,
    },

    /// The token store failed.
    #[error("token store: {0}")]
    Store(#[from] StoreError),

    /// Peloton answered with an HTTP status spinstack does not handle.
    #[error("unexpected HTTP status {status} from Peloton")]
    Upstream {
        /// The HTTP status code.
        status: u16,
    },
}

/// What can go wrong reading, writing or locking a token store.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StoreError {
    /// A filesystem operation failed.
    #[error("I/O error")]
    Io(#[from] std::io::Error),

    /// The stored data could not be read as a token set. The parser's own
    /// message is left out: it can quote the stored values.
    #[error("stored tokens are unreadable")]
    Corrupt,

    /// A custom store's own error.
    #[error("store backend error")]
    Backend(#[source] Box<dyn std::error::Error + Send + Sync>),
}
