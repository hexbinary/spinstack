//! Where a client keeps its tokens between runs (ADR-0001 §4).
//!
//! The client owns the token lifecycle: it loads tokens on first use, and
//! saves the rotated set after every refresh, before using it. A store only
//! has to keep what it is given and provide a lock.

use std::fmt;
use std::future::Future;
use std::pin::Pin;

use jiff::Timestamp;

use crate::{StoreError, TokenSet};

#[cfg(feature = "encrypted-file")]
mod encrypted;
mod file;
#[cfg(all(feature = "keychain-macos", target_os = "macos"))]
mod keychain;
mod memory;

#[cfg(feature = "encrypted-file")]
pub use encrypted::{EncryptedFileStore, EncryptedPassword, EncryptionKey};
pub use file::FileStore;
#[cfg(all(feature = "keychain-macos", target_os = "macos"))]
pub use keychain::{KeychainError, KeychainPassword, KeychainStore};
pub use memory::MemoryStore;

/// A future that is boxed, so it can be returned from a trait method used
/// through `dyn TokenStore`.
///
/// Why not `async fn` in the trait? Rust supports it, but such a trait cannot
/// be used as `dyn TokenStore`: each implementation's future is a different
/// type, and `dyn` needs one. Boxing gives every implementation the same
/// return type, at the cost of one allocation per call: nothing next to a
/// file write or a network round trip.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Storage for a client's [`TokenSet`].
///
/// Implement this for storage spinstack does not provide (an encrypted
/// database table, a secrets manager). Write each method as
/// `Box::pin(async move { ... })`.
pub trait TokenStore: Send + Sync {
    /// The stored token set, or `None` if nothing has been stored yet.
    fn load(&self) -> BoxFuture<'_, Result<Option<TokenSet>, StoreError>>;

    /// Replaces the stored token set.
    ///
    /// When this returns `Ok`, the tokens must survive the process exiting:
    /// Peloton has already invalidated the previous refresh token.
    fn save<'a>(&'a self, tokens: &'a TokenSet) -> BoxFuture<'a, Result<(), StoreError>>;

    /// Waits for, then takes, the store's exclusive lock; it is released
    /// when the [`StoreGuard`] is dropped.
    ///
    /// The client holds it from re-reading the store, through the refresh,
    /// to saving the result, so two processes sharing a store never both
    /// spend the same one-time refresh token.
    fn lock(&self) -> BoxFuture<'_, Result<StoreGuard, StoreError>>;

    /// When an unattended login last failed, if none has succeeded since
    /// (ADR-0002 §5). The client refuses further unattended logins until a
    /// cooldown passes, so a job retrying every few minutes cannot get the
    /// account locked.
    ///
    /// The default keeps nothing. The client also remembers failures in
    /// memory, so the cooldown still holds within one process; a store
    /// that keeps it makes it hold across runs too, as a cron job needs.
    fn failed_login(&self) -> BoxFuture<'_, Result<Option<Timestamp>, StoreError>> {
        Box::pin(async { Ok(None) })
    }

    /// Records when an unattended login failed, or clears it with `None`
    /// after one succeeds. The default keeps nothing.
    fn set_failed_login(&self, at: Option<Timestamp>) -> BoxFuture<'_, Result<(), StoreError>> {
        let _ = at;
        Box::pin(async { Ok(()) })
    }
}

/// Proof that a store's lock is held. Dropping it releases the lock.
///
/// It holds whatever the store uses as a lock (a mutex guard, an open locked
/// file); its contents are private to the store.
pub struct StoreGuard {
    _held: Box<dyn Send>,
}

impl StoreGuard {
    /// Wraps `held`, which releases the lock when dropped.
    pub fn new(held: impl Send + 'static) -> Self {
        Self {
            _held: Box::new(held),
        }
    }
}

impl fmt::Debug for StoreGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StoreGuard")
    }
}
