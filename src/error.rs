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
    /// in again. Also what a refresh returns when Peloton refuses the
    /// refresh token.
    #[error("login required: no usable token")]
    LoginRequired,

    /// Peloton refused the username or password, or the user declined in the
    /// browser. Never retried.
    #[error("login rejected by Peloton")]
    LoginRejected,

    /// An unattended login failed recently, so the client will not try
    /// another until `until` (ADR-0002 §5): repeated failures can lock the
    /// account. Fix the stored password, then wait, or log in explicitly
    /// with [`Authenticator::login_with_password`](crate::auth::Authenticator::login_with_password),
    /// which this does not block.
    #[error("unattended login paused after a failed attempt, until {until}")]
    LoginCoolingDown {
        /// When the client will try again.
        until: jiff::Timestamp,
    },

    /// A step of the login did not look the way spinstack expects: Peloton
    /// has probably changed its login flow.
    #[error("login flow changed at step: {step}")]
    LoginFlowChanged {
        /// Which step, e.g. `"csrf cookie"`.
        step: &'static str,
    },

    /// The callback URL handed to a browser login cannot finish it.
    #[error("invalid login callback: {reason}")]
    InvalidCallback {
        /// What is wrong with it, e.g. `"state does not match"`.
        reason: &'static str,
    },

    /// The HTTP request itself failed (connection, TLS, timeout). The URL is
    /// removed from the error: it can carry an authorization code.
    #[error("HTTP request failed")]
    Http(#[source] reqwest::Error),

    /// The operating system's random number generator failed.
    #[error("random number generator failed")]
    Random,

    /// Peloton is rate limiting this client.
    #[error("rate limited by Peloton")]
    RateLimited {
        /// How long Peloton asked us to wait, when it said.
        retry_after: Option<Duration>,
    },

    /// A request spinstack refuses to send, e.g. a raw API path that would
    /// leave the API host.
    #[error("invalid request: {reason}")]
    InvalidRequest {
        /// What is wrong with it.
        reason: &'static str,
    },

    /// The [`PasswordSource`](crate::client::PasswordSource) failed to
    /// provide the password for an unattended login.
    #[error("password source failed")]
    PasswordUnavailable(#[source] Box<dyn std::error::Error + Send + Sync>),

    /// Peloton's gateway declined the operation and said why with an error
    /// type, e.g. `CannotScheduleClassError`.
    #[error("Peloton refused the operation: {kind}")]
    Refused {
        /// The gateway's error type name.
        kind: String,
    },

    /// The gateway answered with GraphQL errors. Their messages are left
    /// out: they can repeat the input sent.
    #[error("GraphQL errors from Peloton's gateway (codes: {codes:?})")]
    GraphQl {
        /// The errors' `extensions.code` values, where they have one.
        codes: Vec<String>,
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

impl From<reqwest::Error> for Error {
    fn from(err: reqwest::Error) -> Self {
        Self::Http(err.without_url())
    }
}
