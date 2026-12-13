//! Browser-assisted login: the user logs in on Peloton's own page.

use url::Url;

use super::Authenticator;
use super::pkce::{Pkce, random_token};
use crate::{Error, TokenSet};

/// A browser login in progress.
///
/// Show [`BrowserLogin::url`] to the user. After they log in, the browser
/// lands on the configured redirect URI with `?code=...&state=...`; pass that
/// whole URL to [`Authenticator::finish_browser_login`]. A `BrowserLogin`
/// can finish once: finishing consumes it.
#[derive(Debug)]
pub struct BrowserLogin {
    url: Url,
    state: String,
    pkce: Pkce,
}

impl BrowserLogin {
    /// The URL to open in a browser.
    #[must_use]
    pub fn url(&self) -> &Url {
        &self.url
    }
}

impl Authenticator {
    /// Starts a browser login.
    ///
    /// # Errors
    ///
    /// [`Error::Random`] if the OS random number generator fails.
    pub fn start_browser_login(&self) -> Result<BrowserLogin, Error> {
        let pkce = Pkce::generate()?;
        let state = random_token()?;
        let nonce = random_token()?;
        let url = self.config.authorize_url(&state, &nonce, &pkce.challenge);
        Ok(BrowserLogin { url, state, pkce })
    }

    /// Finishes a browser login with the URL the browser landed on.
    ///
    /// # Errors
    ///
    /// - [`Error::InvalidCallback`]: `callback_url` is not a URL, is not the
    ///   configured redirect URI, belongs to another login (its `state` does
    ///   not match), has no code, or the code was refused (used or expired).
    /// - [`Error::LoginRejected`]: the identity provider reported an error,
    ///   e.g. the user declined.
    /// - [`Error::RateLimited`], [`Error::Upstream`], [`Error::Http`],
    ///   [`Error::Decode`]: the token exchange failed.
    pub async fn finish_browser_login(
        &self,
        login: BrowserLogin,
        callback_url: &str,
    ) -> Result<TokenSet, Error> {
        let url = Url::parse(callback_url.trim()).map_err(|_| Error::InvalidCallback {
            reason: "not a URL",
        })?;
        if !self.config.is_redirect(&url) {
            return Err(Error::InvalidCallback {
                reason: "not the configured redirect URI",
            });
        }
        let param = |name: &str| {
            url.query_pairs()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.into_owned())
        };
        if param("error").is_some() {
            return Err(Error::LoginRejected);
        }
        if param("state").as_deref() != Some(login.state.as_str()) {
            return Err(Error::InvalidCallback {
                reason: "state does not match this login",
            });
        }
        let code = param("code").ok_or(Error::InvalidCallback {
            reason: "no authorization code",
        })?;
        self.exchange_code(&code, &login.pkce.verifier).await
    }
}
