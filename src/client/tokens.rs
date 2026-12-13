//! The token lifecycle (ADR-0001 §4): load on first use, refresh before
//! expiry, save before use, log in again when a password source allows.

use jiff::Timestamp;
use secrecy::{ExposeSecret as _, SecretString};

use super::Client;
use crate::{Error, TokenSet};

impl Client {
    /// An access token that is not about to expire, refreshing (or logging
    /// in) first if needed.
    pub(super) async fn access_token(&self) -> Result<SecretString, Error> {
        let mut held = self.inner.tokens.lock().await;
        if held.is_none() {
            *held = self.inner.store.load().await?;
        }
        if let Some(tokens) = held.as_ref()
            && !tokens.expires_within(Timestamp::now(), self.inner.refresh_margin)
        {
            return Ok(tokens.access_token.clone());
        }
        Ok(self.renew(&mut held, None).await?.access_token)
    }

    /// After Peloton answered 401 to `rejected`: renews the tokens, unless
    /// a concurrent request already did.
    pub(super) async fn renew_after_rejection(&self, rejected: &SecretString) -> Result<(), Error> {
        let mut held = self.inner.tokens.lock().await;
        let already_renewed = held
            .as_ref()
            .is_some_and(|tokens| !same_access(&tokens.access_token, rejected));
        if !already_renewed {
            self.renew(&mut held, Some(rejected)).await?;
        }
        Ok(())
    }

    /// Replaces the held tokens with working ones, under the store's lock.
    ///
    /// Re-reads the store first: another process sharing it may have
    /// renewed the tokens already, and its refresh token is then the only
    /// one that still works. Otherwise refreshes, or logs in again when the
    /// refresh token is refused. The result is saved before it is used; if
    /// saving fails the error is returned, though the new tokens are kept
    /// in memory, since Peloton has already retired the old ones.
    async fn renew(
        &self,
        held: &mut Option<TokenSet>,
        rejected: Option<&SecretString>,
    ) -> Result<TokenSet, Error> {
        let inner = &self.inner;
        let _lock = inner.store.lock().await?;
        let stored = inner.store.load().await?;

        if let Some(stored) = &stored {
            let renewed_elsewhere = held
                .as_ref()
                .is_none_or(|mine| !same_access(&mine.access_token, &stored.access_token));
            let not_rejected =
                rejected.is_none_or(|rejected| !same_access(&stored.access_token, rejected));
            if renewed_elsewhere
                && not_rejected
                && !stored.expires_within(Timestamp::now(), inner.refresh_margin)
            {
                tracing::debug!("using tokens another process renewed");
                *held = Some(stored.clone());
                return Ok(stored.clone());
            }
        }

        // The store's copy carries the newest refresh token, if it has one.
        let fresh = match stored.as_ref().or(held.as_ref()) {
            Some(current) => match inner.auth.refresh(current).await {
                Err(Error::LoginRequired) => self.log_in().await?,
                other => other?,
            },
            None => self.log_in().await?,
        };
        let saved = inner.store.save(&fresh).await;
        *held = Some(fresh.clone());
        saved?;
        tracing::debug!(expires_at = %fresh.expires_at, "tokens renewed and saved");
        Ok(fresh)
    }

    /// Logs in with the password source, if there is one.
    async fn log_in(&self) -> Result<TokenSet, Error> {
        let Some(source) = &self.inner.password else {
            return Err(Error::LoginRequired);
        };
        tracing::debug!("refresh token unusable; logging in with the password source");
        let password = source.password()?;
        self.inner
            .auth
            .login_with_password(source.username(), &password)
            .await
    }
}

fn same_access(a: &SecretString, b: &SecretString) -> bool {
    a.expose_secret() == b.expose_secret()
}
