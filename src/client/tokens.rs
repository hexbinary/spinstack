//! The token lifecycle (ADR-0001 §4): load on first use, refresh before
//! expiry, save before use, log in again when a password source allows.

use std::sync::PoisonError;

use jiff::{SignedDuration, Timestamp};
use secrecy::{ExposeSecret as _, SecretString};

use super::Client;
use crate::{Error, StoreError, TokenSet};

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
    /// The work runs in its own task, so it finishes even if the caller's
    /// future is dropped half way (a timeout around a call, say): Peloton
    /// retires the old refresh token the moment it answers, and a rotated
    /// token that is never saved logs the user out. The task holds the
    /// store's lock throughout, so a caller arriving meanwhile waits for it
    /// and then finds the saved result in the store.
    async fn renew(
        &self,
        held: &mut Option<TokenSet>,
        rejected: Option<&SecretString>,
    ) -> Result<TokenSet, Error> {
        let client = self.clone();
        let mine = held.clone();
        let rejected = rejected.cloned();
        let task = tokio::spawn(async move { client.renew_locked(mine, rejected.as_ref()).await });
        let (fresh, saved) = match task.await {
            Ok(outcome) => outcome?,
            Err(join) if join.is_panic() => std::panic::resume_unwind(join.into_panic()),
            Err(join) => return Err(StoreError::Io(std::io::Error::other(join)).into()),
        };
        // Kept in memory even if saving failed: Peloton has already retired
        // the old tokens.
        *held = Some(fresh.clone());
        saved?;
        Ok(fresh)
    }

    /// The body of [`Client::renew`], run in its own task.
    ///
    /// Re-reads the store first: another process sharing it may have
    /// renewed the tokens already, and its refresh token is then the only
    /// one that still works. Otherwise refreshes, or logs in again when the
    /// refresh token is refused, and saves the result before returning it.
    /// Returns the new tokens with the outcome of saving them.
    async fn renew_locked(
        &self,
        mine: Option<TokenSet>,
        rejected: Option<&SecretString>,
    ) -> Result<(TokenSet, Result<(), Error>), Error> {
        let inner = &self.inner;
        let _lock = inner.store.lock().await?;
        let stored = inner.store.load().await?;

        if let Some(stored) = stored.as_ref() {
            let renewed_elsewhere = mine
                .as_ref()
                .is_none_or(|mine| !same_access(&mine.access_token, &stored.access_token));
            let not_rejected =
                rejected.is_none_or(|rejected| !same_access(&stored.access_token, rejected));
            if renewed_elsewhere
                && not_rejected
                && !stored.expires_within(Timestamp::now(), inner.refresh_margin)
            {
                tracing::debug!("using tokens another process renewed");
                return Ok((stored.clone(), Ok(())));
            }
        }

        // The store's copy carries the newest refresh token, if it has one.
        let fresh = match stored.as_ref().or(mine.as_ref()) {
            Some(current) => match inner.auth.refresh(current).await {
                Err(Error::LoginRequired) => self.log_in().await?,
                other => other?,
            },
            None => self.log_in().await?,
        };
        let saved = inner.store.save(&fresh).await.map_err(Error::from);
        if saved.is_ok() {
            tracing::debug!(expires_at = %fresh.expires_at, "tokens renewed and saved");
        }
        Ok((fresh, saved))
    }

    /// Logs in with the password source, if there is one, unless an
    /// unattended login failed within the cooldown (ADR-0002 §5).
    async fn log_in(&self) -> Result<TokenSet, Error> {
        let inner = &self.inner;
        let Some(source) = &inner.password else {
            return Err(Error::LoginRequired);
        };
        let remembered = *inner
            .failed_login
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let last_failure = remembered.max(inner.store.failed_login().await?);
        if let Some(failed) = last_failure
            && !inner.login_cooldown.is_zero()
        {
            let until = SignedDuration::try_from(inner.login_cooldown)
                .ok()
                .and_then(|cooldown| failed.checked_add(cooldown).ok())
                .unwrap_or(Timestamp::MAX);
            if Timestamp::now() < until {
                return Err(Error::LoginCoolingDown { until });
            }
        }

        tracing::debug!("refresh token unusable; logging in with the password source");
        // Off the async runtime: a source may block, as the Keychain does
        // while it shows its access prompt.
        let getter = source.clone();
        let password = tokio::task::spawn_blocking(move || getter.password())
            .await
            .map_err(|join| Error::PasswordUnavailable(Box::new(join)))??;
        let result = inner
            .auth
            .login_with_password(source.username(), &password)
            .await;
        match &result {
            Ok(_) if last_failure.is_some() => self.record_login_failure(None).await,
            // A 429 counts: it is how Auth0 says it is close to locking
            // the account, the very thing the cooldown exists to avoid.
            Err(
                Error::LoginRejected | Error::LoginFlowChanged { .. } | Error::RateLimited { .. },
            ) => {
                self.record_login_failure(Some(Timestamp::now())).await;
            }
            _ => {}
        }
        result
    }

    /// Remembers (or clears) a failed unattended login, in memory and in
    /// the store. A store that cannot save it is not fatal, since the
    /// in-memory copy still holds the cooldown for this process, but it is
    /// logged as a warning: a job that runs as a new process each time has
    /// no cooldown at all without it.
    async fn record_login_failure(&self, at: Option<Timestamp>) {
        *self
            .inner
            .failed_login
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = at;
        if let Err(err) = self.inner.store.set_failed_login(at).await {
            tracing::warn!(error = %err, "could not save the login cooldown");
        }
    }
}

fn same_access(a: &SecretString, b: &SecretString) -> bool {
    a.expose_secret() == b.expose_secret()
}
