use std::sync::{Arc, Mutex, PoisonError};

use jiff::Timestamp;

use super::{BoxFuture, StoreGuard, TokenStore};
use crate::{StoreError, TokenSet};

/// Keeps tokens in memory only; they are gone when the process exits.
///
/// For tests and short scripts. Cloning shares the same storage and lock.
#[derive(Debug, Clone, Default)]
pub struct MemoryStore {
    tokens: Arc<Mutex<Option<TokenSet>>>,
    failed_login: Arc<Mutex<Option<Timestamp>>>,
    lock: Arc<tokio::sync::Mutex<()>>,
}

impl MemoryStore {
    /// An empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A store already holding `tokens`.
    #[must_use]
    pub fn with_tokens(tokens: TokenSet) -> Self {
        let store = Self::default();
        *store.slot() = Some(tokens);
        store
    }

    /// The token slot. The std mutex is held only for a copy in or out,
    /// never across an `.await`. A panic while holding it cannot leave a
    /// half-written `TokenSet`, so a poisoned lock is safe to keep using.
    fn slot(&self) -> std::sync::MutexGuard<'_, Option<TokenSet>> {
        self.tokens.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl TokenStore for MemoryStore {
    fn load(&self) -> BoxFuture<'_, Result<Option<TokenSet>, StoreError>> {
        Box::pin(async move { Ok(self.slot().clone()) })
    }

    fn save<'a>(&'a self, tokens: &'a TokenSet) -> BoxFuture<'a, Result<(), StoreError>> {
        Box::pin(async move {
            *self.slot() = Some(tokens.clone());
            Ok(())
        })
    }

    fn lock(&self) -> BoxFuture<'_, Result<StoreGuard, StoreError>> {
        Box::pin(async move {
            // `lock_owned` returns a guard that owns its `Arc`, so it can
            // outlive `&self` inside the `StoreGuard`.
            let held = Arc::clone(&self.lock).lock_owned().await;
            Ok(StoreGuard::new(held))
        })
    }

    fn failed_login(&self) -> BoxFuture<'_, Result<Option<Timestamp>, StoreError>> {
        let at = *self
            .failed_login
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        Box::pin(async move { Ok(at) })
    }

    fn set_failed_login(&self, at: Option<Timestamp>) -> BoxFuture<'_, Result<(), StoreError>> {
        *self
            .failed_login
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = at;
        Box::pin(async { Ok(()) })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use jiff::Timestamp;
    use secrecy::{ExposeSecret as _, SecretString};

    use super::*;

    #[tokio::test]
    async fn the_failed_login_time_is_shared_by_clones() {
        let store = MemoryStore::new();
        let at = Timestamp::from_second(1_800_000_000).unwrap();
        store.clone().set_failed_login(Some(at)).await.unwrap();
        assert_eq!(store.failed_login().await.unwrap(), Some(at));
        store.set_failed_login(None).await.unwrap();
        assert_eq!(store.failed_login().await.unwrap(), None);
    }

    fn tokens(access: &str) -> TokenSet {
        TokenSet {
            access_token: SecretString::from(access),
            refresh_token: None,
            expires_at: Timestamp::UNIX_EPOCH,
        }
    }

    #[tokio::test]
    async fn starts_empty_then_keeps_what_it_is_given() {
        let store = MemoryStore::new();
        assert!(store.load().await.unwrap().is_none());
        store.save(&tokens("a")).await.unwrap();
        store.save(&tokens("b")).await.unwrap();
        let loaded = store.load().await.unwrap().unwrap();
        assert_eq!(loaded.access_token.expose_secret(), "b");
    }

    #[tokio::test]
    async fn the_lock_is_exclusive_until_dropped() {
        let store = MemoryStore::new();
        let first = store.lock().await.unwrap();
        let waiting = tokio::time::timeout(Duration::from_millis(50), store.lock()).await;
        assert!(
            waiting.is_err(),
            "second lock was granted while the first was held"
        );
        drop(first);
        tokio::time::timeout(Duration::from_secs(1), store.lock())
            .await
            .expect("lock not granted after release")
            .unwrap();
    }
}
