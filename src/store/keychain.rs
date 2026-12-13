//! The macOS Keychain as a token store and a password source (ADR-0002 §3).
//!
//! Keychain items are encrypted at rest and tied to the program that made
//! them: that program reads them silently, any other program asking (an
//! agent's shell running `security find-generic-password`, say) gets a
//! system prompt the user must approve. Unavailable without a login session
//! (over ssh, macOS answers error -25308); use
//! [`EncryptedFileStore`](super::EncryptedFileStore) there.

use std::fmt;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use secrecy::{ExposeSecret as _, SecretString};
use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password,
};
use std::fmt::Write as _;
use zeroize::Zeroizing;

use super::file::{blocking, decode, encode};
use super::{BoxFuture, FileStore, StoreGuard, TokenStore};
use crate::client::PasswordSource;
use crate::{StoreError, TokenSet};

/// The Keychain's code for "no such item".
const ITEM_NOT_FOUND: i32 = -25300;

/// A Keychain error, by its code. Carries nothing else: no item contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeychainError {
    /// The macOS `OSStatus` code, e.g. -25308 when there is no login
    /// session to unlock the Keychain.
    pub code: i32,
}

impl fmt::Display for KeychainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Keychain error {}", self.code)
    }
}

impl std::error::Error for KeychainError {}

fn backend(err: security_framework::base::Error) -> StoreError {
    StoreError::Backend(Box::new(KeychainError { code: err.code() }))
}

/// Reads one generic password item; `None` if there is none.
fn read_item(service: &str, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, StoreError> {
    match get_generic_password(service, account) {
        Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
        Err(err) if err.code() == ITEM_NOT_FOUND => Ok(None),
        Err(err) => Err(backend(err)),
    }
}

/// Keeps tokens in the macOS Keychain, as one generic password item.
///
/// `service` and `account` name the item (e.g. your program's name and the
/// member's username). The Keychain has no lock, so the store's lock, and
/// the time of a failed login for the cooldown, are files in `state_dir`;
/// neither holds a secret.
#[derive(Debug, Clone)]
pub struct KeychainStore {
    service: String,
    account: String,
    state: FileStore,
}

impl KeychainStore {
    /// A store for the item `service` / `account`, keeping its lock and
    /// cooldown files in `state_dir`.
    pub fn new(
        service: impl Into<String>,
        account: impl Into<String>,
        state_dir: impl Into<PathBuf>,
    ) -> Self {
        let (service, account) = (service.into(), account.into());
        // The state files are named after the item, in lowercase hex: safe
        // as a file name, and nothing is lost, so two items never share a
        // lock or a cooldown. Not base64: macOS disks ignore case by
        // default, and base64 names differing only in case would merge.
        // The NUL separator cannot appear in either part's text, so
        // ("a-b", "c") and ("a", "b-c") differ.
        let name = format!("{service}\0{account}").bytes().fold(
            String::from("keychain-"),
            |mut name, byte| {
                let _ = write!(name, "{byte:02x}");
                name
            },
        );
        let state = FileStore::new(state_dir.into().join(name));
        Self {
            service,
            account,
            state,
        }
    }

    /// Where the lock and cooldown files go: `<this>.lock` and
    /// `<this>.login`.
    #[must_use]
    pub fn state_path(&self) -> &Path {
        self.state.path()
    }

    /// Deletes the item, if there is one: a logout.
    ///
    /// # Errors
    ///
    /// [`StoreError::Backend`] with a [`KeychainError`] if the Keychain
    /// refuses.
    pub async fn delete(&self) -> Result<(), StoreError> {
        let (service, account) = (self.service.clone(), self.account.clone());
        blocking(move || match delete_generic_password(&service, &account) {
            Err(err) if err.code() != ITEM_NOT_FOUND => Err(backend(err)),
            _ => Ok(()),
        })
        .await
    }
}

impl TokenStore for KeychainStore {
    fn load(&self) -> BoxFuture<'_, Result<Option<TokenSet>, StoreError>> {
        let (service, account) = (self.service.clone(), self.account.clone());
        Box::pin(blocking(move || {
            read_item(&service, &account)?
                .map(|bytes| decode(&bytes))
                .transpose()
        }))
    }

    fn save<'a>(&'a self, tokens: &'a TokenSet) -> BoxFuture<'a, Result<(), StoreError>> {
        let (service, account) = (self.service.clone(), self.account.clone());
        Box::pin(async move {
            let json = encode(tokens)?;
            blocking(move || set_generic_password(&service, &account, &json).map_err(backend)).await
        })
    }

    fn lock(&self) -> BoxFuture<'_, Result<StoreGuard, StoreError>> {
        self.state.lock()
    }

    fn failed_login(&self) -> BoxFuture<'_, Result<Option<Timestamp>, StoreError>> {
        self.state.failed_login()
    }

    fn set_failed_login(&self, at: Option<Timestamp>) -> BoxFuture<'_, Result<(), StoreError>> {
        self.state.set_failed_login(at)
    }
}

/// A member's password in the macOS Keychain, for unattended logins.
///
/// Save it once ([`KeychainPassword::save`]: a setup step, e.g. a `login
/// --remember` command), then hand it to the client as its
/// [`PasswordSource`]; spinstack reads it only when it must log in again.
#[derive(Debug, Clone)]
pub struct KeychainPassword {
    service: String,
    username: String,
}

impl KeychainPassword {
    /// The password item `service` / `username`.
    pub fn new(service: impl Into<String>, username: impl Into<String>) -> Self {
        Self {
            service: service.into(),
            username: username.into(),
        }
    }

    /// Stores (or replaces) the password.
    ///
    /// # Errors
    ///
    /// [`StoreError::Backend`] with a [`KeychainError`] if the Keychain
    /// refuses.
    pub fn save(&self, password: &SecretString) -> Result<(), StoreError> {
        set_generic_password(
            &self.service,
            &self.username,
            password.expose_secret().as_bytes(),
        )
        .map_err(backend)
    }

    /// Deletes the password, if there is one.
    ///
    /// # Errors
    ///
    /// [`StoreError::Backend`] with a [`KeychainError`] if the Keychain
    /// refuses.
    pub fn delete(&self) -> Result<(), StoreError> {
        match delete_generic_password(&self.service, &self.username) {
            Err(err) if err.code() != ITEM_NOT_FOUND => Err(backend(err)),
            _ => Ok(()),
        }
    }

    /// The stored password, if there is one.
    ///
    /// # Errors
    ///
    /// [`StoreError::Backend`] with a [`KeychainError`] if the Keychain
    /// refuses; [`StoreError::Corrupt`] if the item is not UTF-8.
    pub fn load(&self) -> Result<Option<SecretString>, StoreError> {
        let Some(bytes) = read_item(&self.service, &self.username)? else {
            return Ok(None);
        };
        let text = std::str::from_utf8(&bytes).map_err(|_| StoreError::Corrupt)?;
        Ok(Some(SecretString::from(text)))
    }
}

impl From<KeychainPassword> for PasswordSource {
    fn from(keychain: KeychainPassword) -> Self {
        let username = keychain.username.clone();
        Self::new(username, move || {
            keychain
                .load()?
                .ok_or_else(|| "no password in the Keychain for this account".into())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A service name no real program uses, unique to this test and run, so
    /// tests never touch a real item and never collide.
    fn service(test: &str) -> String {
        format!(
            "spinstack-test-{test}-{}-{}",
            std::process::id(),
            Timestamp::now().as_nanosecond()
        )
    }

    fn tokens() -> TokenSet {
        TokenSet {
            access_token: SecretString::from("synthetic-access"),
            refresh_token: Some(SecretString::from("synthetic-refresh")),
            expires_at: Timestamp::from_second(1_800_000_000).unwrap(),
        }
    }

    #[tokio::test]
    #[ignore = "uses the login Keychain; run on macOS with `make keychain-test`"]
    async fn tokens_round_trip_through_the_keychain() {
        let dir = tempfile::tempdir().unwrap();
        let store = KeychainStore::new(service("tokens"), "rider@example.test", dir.path());
        assert!(store.load().await.unwrap().is_none());

        store.save(&tokens()).await.unwrap();
        let loaded = store.load().await.unwrap().unwrap();
        assert_eq!(loaded.access_token.expose_secret(), "synthetic-access");
        assert_eq!(loaded.expires_at, tokens().expires_at);

        // A second save replaces the item rather than failing.
        store.save(&tokens()).await.unwrap();

        // The lock and cooldown live in the state directory, without secrets.
        let at = Timestamp::from_second(1_800_000_000).unwrap();
        store.set_failed_login(Some(at)).await.unwrap();
        assert_eq!(store.failed_login().await.unwrap(), Some(at));
        drop(store.lock().await.unwrap());
        for entry in std::fs::read_dir(dir.path()).unwrap() {
            let contents = std::fs::read_to_string(entry.unwrap().path()).unwrap();
            assert!(!contents.contains("synthetic"), "{contents}");
        }

        store.delete().await.unwrap();
        assert!(store.load().await.unwrap().is_none());
        store.delete().await.unwrap();
    }

    #[test]
    #[ignore = "uses the login Keychain; run on macOS with `make keychain-test`"]
    fn a_password_is_saved_read_as_a_source_and_deleted() {
        let keychain = KeychainPassword::new(service("password"), "rider@example.test");
        assert!(keychain.load().unwrap().is_none());

        keychain
            .save(&SecretString::from("synthetic-password"))
            .unwrap();
        let source: PasswordSource = keychain.clone().into();
        assert_eq!(source.username(), "rider@example.test");
        assert_eq!(
            source.password().unwrap().expose_secret(),
            "synthetic-password"
        );

        keychain.delete().unwrap();
        assert!(keychain.load().unwrap().is_none());
        assert!(matches!(
            source.password(),
            Err(crate::Error::PasswordUnavailable(_))
        ));
    }

    #[test]
    fn state_file_names_are_safe_and_distinct() {
        let dir = Path::new("/tmp/x");
        let paths: Vec<PathBuf> = [
            ("my-app", "rider@example.test"),
            ("my-app", "other/../rider"),
            // Pairs a lossy name would merge.
            ("my-app", "j.doe@example.test"),
            ("my-app", "j_doe@example.test"),
            ("a-b", "c"),
            ("a", "b-c"),
            // Their base64url names differ only in case.
            ("my-app", "aa"),
            ("my-app", "aG"),
        ]
        .into_iter()
        .map(|(service, account)| {
            KeychainStore::new(service, account, dir)
                .state_path()
                .to_owned()
        })
        .collect();
        for (i, path) in paths.iter().enumerate() {
            assert_eq!(path.parent(), Some(dir), "{path:?}");
            let name = path.file_name().unwrap().to_str().unwrap();
            assert!(
                name.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
                "{name}"
            );
            // Compared without case, as a default macOS disk compares names.
            let folded = |p: &PathBuf| p.to_string_lossy().to_lowercase();
            assert!(
                !paths[..i].iter().any(|seen| folded(seen) == folded(path)),
                "{path:?} shared"
            );
        }
    }
}
