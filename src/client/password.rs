//! Where an unattended re-login gets the password (ADR-0001 §5).

use std::error::Error as StdError;
use std::fmt;
use std::sync::Arc;

use secrecy::SecretString;

use crate::Error;

type Getter = dyn Fn() -> Result<SecretString, Box<dyn StdError + Send + Sync>> + Send + Sync;

/// A username and a way to get its password when the client has to log in
/// again by itself.
///
/// The password is fetched only when needed and is never stored by
/// spinstack. Get it from somewhere safe: the OS credential store, a
/// secrets manager, an environment variable set by a supervisor. The
/// function is called on the async runtime, so it should be quick.
#[derive(Clone)]
pub struct PasswordSource {
    username: String,
    get: Arc<Getter>,
}

impl PasswordSource {
    /// A source that logs in as `username`, with the password `get`
    /// returns.
    pub fn new(
        username: impl Into<String>,
        get: impl Fn() -> Result<SecretString, Box<dyn StdError + Send + Sync>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            username: username.into(),
            get: Arc::new(get),
        }
    }

    /// The username to log in as.
    #[must_use]
    pub fn username(&self) -> &str {
        &self.username
    }

    /// Calls the function for the password.
    pub(crate) fn password(&self) -> Result<SecretString, Error> {
        (self.get)().map_err(Error::PasswordUnavailable)
    }
}

impl fmt::Debug for PasswordSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The username is often an email address: personal data, left out
        // of output that ends up in logs (ADR-0002 §6).
        f.debug_struct("PasswordSource").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_shows_neither_the_username_nor_the_password() {
        let source = PasswordSource::new("rider@example.test", || {
            Ok(SecretString::from("synthetic-password"))
        });
        let shown = format!("{source:?}");
        assert!(!shown.contains("rider"), "{shown}");
        assert!(!shown.contains("synthetic"), "{shown}");
    }
}
