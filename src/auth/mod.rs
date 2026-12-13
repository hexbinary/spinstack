//! Logging in to Peloton (ADR-0001 §3).
//!
//! Three ways in, all ending in the same token exchange:
//!
//! - [`Authenticator::login_with_password`]: unattended, no person needed.
//!   Fails with [`Error::LoginFlowChanged`] if Peloton puts 2FA or a
//!   captcha in the way.
//! - [`Authenticator::start_browser_login`] then
//!   [`Authenticator::finish_browser_login`]: the user logs in in a real
//!   browser (2FA included) and hands back the URL it lands on.
//! - Existing tokens: build a [`TokenSet`](crate::TokenSet) yourself.
//!
//! [`Authenticator::refresh`] renews a token set. Peloton rotates refresh
//! tokens, so save the returned set before using it.

use std::time::Duration;

use reqwest::redirect::Policy;

use crate::Error;

mod browser;
mod config;
mod cookies;
mod exchange;
mod html;
mod password;
mod pkce;

pub use browser::BrowserLogin;
pub use config::AuthConfig;

/// No login step should take this long; a stalled connection fails instead
/// of hanging the caller.
const TIMEOUT: Duration = Duration::from_secs(30);

/// Logs in to Peloton and refreshes tokens.
///
/// Cheap to clone: clones share one connection pool.
#[derive(Debug, Clone)]
pub struct Authenticator {
    config: AuthConfig,
    http: reqwest::Client,
}

impl Authenticator {
    /// An authenticator for `config`.
    ///
    /// # Errors
    ///
    /// [`Error::Http`] if the HTTP client cannot be built (no usable TLS
    /// configuration on this system).
    pub fn new(config: AuthConfig) -> Result<Self, Error> {
        let http = client_builder(&config).build()?;
        Ok(Self { config, http })
    }

    /// The configuration this authenticator uses.
    #[must_use]
    pub fn config(&self) -> &AuthConfig {
        &self.config
    }
}

/// The HTTP client settings every login request shares: our User-Agent, a
/// timeout, and no automatic redirects (each login step reads the redirect
/// itself, and the last one must not be followed).
fn client_builder(config: &AuthConfig) -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .user_agent(config.user_agent.clone())
        .redirect(Policy::none())
        .timeout(TIMEOUT)
}

/// The error for a response status no login step expects.
fn unexpected_status(response: &reqwest::Response) -> Error {
    let status = response.status();
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        let retry_after = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .map(Duration::from_secs);
        Error::RateLimited { retry_after }
    } else {
        Error::Upstream {
            status: status.as_u16(),
        }
    }
}
