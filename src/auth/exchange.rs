//! The token endpoint: exchanging an authorization code, and refreshing.

use jiff::{SignedDuration, Timestamp};
use secrecy::{ExposeSecret as _, SecretString};
use serde::Deserialize;

use super::{Authenticator, unexpected_status};
use crate::{Error, TokenSet, decode};

/// The fields of Auth0's token response spinstack uses. Others (`id_token`,
/// `scope`, `token_type`) are ignored.
#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: i64,
}

impl Authenticator {
    /// Exchanges an authorization code for tokens (the last step of both
    /// logins).
    pub(super) async fn exchange_code(
        &self,
        code: &str,
        verifier: &SecretString,
    ) -> Result<TokenSet, Error> {
        let body = serde_json::json!({
            "grant_type": "authorization_code",
            "client_id": self.config.client_id,
            "code_verifier": verifier.expose_secret(),
            "code": code,
            "redirect_uri": self.config.redirect_uri.as_str(),
        });
        let response = self
            .http
            .post(self.config.endpoint("/oauth/token"))
            .json(&body)
            .send()
            .await?;
        match response.status().as_u16() {
            200 => token_set(&response.bytes().await?, None),
            400 | 401 | 403 => Err(Error::InvalidCallback {
                reason: "authorization code rejected",
            }),
            _ => Err(unexpected_status(&response)),
        }
    }

    /// Renews `tokens` with their refresh token.
    ///
    /// Peloton rotates refresh tokens: after this returns, only the new set
    /// works. **Save it before using it**, or the next run is logged out.
    /// When Peloton sends no new refresh token, the old one is kept.
    ///
    /// # Errors
    ///
    /// - [`Error::LoginRequired`]: there is no refresh token, or Peloton
    ///   refused it. Log in again.
    /// - [`Error::RateLimited`], [`Error::Upstream`], [`Error::Http`],
    ///   [`Error::Decode`]: the refresh did not complete; the old tokens are
    ///   still the current ones.
    pub async fn refresh(&self, tokens: &TokenSet) -> Result<TokenSet, Error> {
        let Some(refresh_token) = &tokens.refresh_token else {
            return Err(Error::LoginRequired);
        };
        let form = [
            ("grant_type", "refresh_token"),
            ("client_id", self.config.client_id.as_str()),
            ("refresh_token", refresh_token.expose_secret()),
        ];
        let response = self
            .http
            .post(self.config.endpoint("/oauth/token"))
            .form(&form)
            .send()
            .await?;
        match response.status().as_u16() {
            200 => token_set(&response.bytes().await?, Some(refresh_token)),
            400 | 401 | 403 => Err(Error::LoginRequired),
            _ => Err(unexpected_status(&response)),
        }
    }
}

/// A [`TokenSet`] from a token response, keeping `previous_refresh` when the
/// response carries no new refresh token.
fn token_set(body: &[u8], previous_refresh: Option<&SecretString>) -> Result<TokenSet, Error> {
    let response: TokenResponse = decode::json(body)?;
    let expires_at = Timestamp::now()
        .checked_add(SignedDuration::from_secs(response.expires_in))
        .map_err(|_| Error::Decode {
            path: "expires_in".to_owned(),
        })?;
    Ok(TokenSet {
        access_token: SecretString::from(response.access_token),
        refresh_token: response
            .refresh_token
            .map(SecretString::from)
            .or_else(|| previous_refresh.cloned()),
        expires_at,
    })
}
