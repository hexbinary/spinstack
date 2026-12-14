//! A token file, and optionally the password, encrypted with a key the
//! caller supplies (ADR-0002 §4, ADR-0006).

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use jiff::Timestamp;
use secrecy::{ExposeSecret as _, SecretBox, SecretString};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::file::{blocking, decode, encode, read_if_present, write_atomically};
use super::{BoxFuture, FileStore, StoreGuard, TokenStore};
use crate::client::PasswordSource;
use crate::{Error, StoreError, TokenSet};

/// Names the format, and is bound into the encryption as associated data,
/// so a file cannot be passed off as another format or version.
const FORMAT: &str = "spinstack-encrypted-tokens-v1";

/// The password file's format: different associated data, so a token file
/// cannot be opened as a password file or the reverse, under the same key.
const PASSWORD_FORMAT: &str = "spinstack-encrypted-password-v1";

/// A 256-bit key for [`EncryptedFileStore`].
///
/// Keep it apart from the file it protects: in the OS credential store, a
/// secrets manager, or an environment variable set by a supervisor that
/// the programs you run cannot change. `{:?}` prints `[REDACTED]`.
#[derive(Clone)]
pub struct EncryptionKey(Arc<SecretBox<[u8; 32]>>);

impl EncryptionKey {
    /// A new random key from the operating system.
    ///
    /// # Errors
    ///
    /// [`Error::Random`] if the random number generator fails.
    pub fn generate() -> Result<Self, Error> {
        let mut bytes = Zeroizing::new([0u8; 32]);
        getrandom::fill(bytes.as_mut()).map_err(|_| Error::Random)?;
        Ok(Self::from_bytes(*bytes))
    }

    /// A key from its 32 bytes.
    #[must_use]
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Arc::new(SecretBox::new(Box::new(bytes))))
    }

    /// A key from its standard base64 text, as [`EncryptionKey::to_base64`]
    /// writes it.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] if the text is not base64 for exactly 32
    /// bytes. The text is not repeated in the error.
    pub fn from_base64(text: &SecretString) -> Result<Self, StoreError> {
        let decoded = Zeroizing::new(
            STANDARD
                .decode(text.expose_secret().trim())
                .map_err(|_| StoreError::Corrupt)?,
        );
        let bytes: [u8; 32] = decoded
            .as_slice()
            .try_into()
            .map_err(|_| StoreError::Corrupt)?;
        Ok(Self::from_bytes(bytes))
    }

    /// The key as standard base64 text, to put wherever it will be kept.
    #[must_use]
    pub fn to_base64(&self) -> SecretString {
        SecretString::from(STANDARD.encode(self.0.expose_secret()))
    }

    fn cipher(&self) -> Result<LessSafeKey, StoreError> {
        UnboundKey::new(&AES_256_GCM, self.0.expose_secret())
            .map(LessSafeKey::new)
            .map_err(|_| StoreError::Corrupt)
    }
}

impl fmt::Debug for EncryptionKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("EncryptionKey([REDACTED])")
    }
}

/// [`FileStore`], with the token file encrypted (AES-256-GCM) under a key
/// the caller supplies. For machines without an OS credential store:
/// servers, cron, ssh sessions.
///
/// Same guarantees as `FileStore`: owner-only file, atomic writes, the
/// cross-process lock, the login cooldown kept beside it (that file holds
/// no secret and is not encrypted). Anyone who can read the file but not
/// the key learns nothing from it but its size; a wrong key, or a file
/// changed by anyone without the key, is [`StoreError::Corrupt`].
#[derive(Debug, Clone)]
pub struct EncryptedFileStore {
    file: FileStore,
    key: EncryptionKey,
}

impl EncryptedFileStore {
    /// A store encrypting its token file at `path` under `key`.
    pub fn new(path: impl Into<PathBuf>, key: EncryptionKey) -> Self {
        Self {
            file: FileStore::new(path),
            key,
        }
    }

    /// Where the token file is.
    #[must_use]
    pub fn path(&self) -> &Path {
        self.file.path()
    }
}

/// The encrypted file's contents.
#[derive(Serialize, Deserialize)]
struct Sealed {
    format: String,
    nonce: String,
    ciphertext: String,
}

fn seal(key: &EncryptionKey, format: &str, plaintext: &[u8]) -> Result<Vec<u8>, StoreError> {
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::fill(&mut nonce).map_err(|_| StoreError::Corrupt)?;
    let mut buffer = plaintext.to_vec();
    key.cipher()?
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(format.as_bytes()),
            &mut buffer,
        )
        .map_err(|_| StoreError::Corrupt)?;
    serde_json::to_vec_pretty(&Sealed {
        format: format.to_owned(),
        nonce: STANDARD.encode(nonce),
        ciphertext: STANDARD.encode(&buffer),
    })
    .map_err(|_| StoreError::Corrupt)
}

/// The plaintext of a file sealed under `key` as `format`, wiped on drop.
fn open_bytes(
    key: &EncryptionKey,
    format: &str,
    file: &[u8],
) -> Result<Zeroizing<Vec<u8>>, StoreError> {
    let sealed: Sealed = serde_json::from_slice(file).map_err(|_| StoreError::Corrupt)?;
    if sealed.format != format {
        return Err(StoreError::Corrupt);
    }
    let nonce: [u8; NONCE_LEN] = STANDARD
        .decode(&sealed.nonce)
        .ok()
        .and_then(|n| n.try_into().ok())
        .ok_or(StoreError::Corrupt)?;
    let mut buffer = Zeroizing::new(
        STANDARD
            .decode(&sealed.ciphertext)
            .map_err(|_| StoreError::Corrupt)?,
    );
    let len = key
        .cipher()?
        .open_in_place(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(format.as_bytes()),
            &mut buffer,
        )
        .map_err(|_| StoreError::Corrupt)?
        .len();
    buffer.truncate(len);
    Ok(buffer)
}

fn open(key: &EncryptionKey, file: &[u8]) -> Result<TokenSet, StoreError> {
    decode(&open_bytes(key, FORMAT, file)?)
}

impl TokenStore for EncryptedFileStore {
    fn load(&self) -> BoxFuture<'_, Result<Option<TokenSet>, StoreError>> {
        let path = self.file.path().to_owned();
        let key = self.key.clone();
        Box::pin(blocking(move || {
            read_if_present(&path)?
                .map(|bytes| open(&key, &bytes))
                .transpose()
        }))
    }

    fn save<'a>(&'a self, tokens: &'a TokenSet) -> BoxFuture<'a, Result<(), StoreError>> {
        let path = self.file.path().to_owned();
        Box::pin(async move {
            let sealed = seal(&self.key, FORMAT, &encode(tokens)?)?;
            blocking(move || write_atomically(&path, &sealed)).await
        })
    }

    fn lock(&self) -> BoxFuture<'_, Result<StoreGuard, StoreError>> {
        self.file.lock()
    }

    fn failed_login(&self) -> BoxFuture<'_, Result<Option<Timestamp>, StoreError>> {
        self.file.failed_login()
    }

    fn set_failed_login(&self, at: Option<Timestamp>) -> BoxFuture<'_, Result<(), StoreError>> {
        self.file.set_failed_login(at)
    }
}

/// A member's password, sealed in a file under an [`EncryptionKey`], for
/// unattended logins where there is no OS credential store: ssh sessions,
/// Linux, servers (ADR-0006).
///
/// Sealed as [`EncryptedFileStore`] seals tokens, but as a different
/// format, so neither file can be read as the other even under the same
/// key. The username is sealed with the password and checked on load, so
/// a file copied from another account is never used. Whoever can read the
/// key can read the password: keep the key apart, as for the token file.
///
/// Save it once ([`EncryptedPassword::save`], after a login the service
/// accepted), then hand it to the client as its [`PasswordSource`];
/// spinstack reads it only when it must log in again.
#[derive(Debug, Clone)]
pub struct EncryptedPassword {
    path: PathBuf,
    key: EncryptionKey,
    username: String,
}

/// The password file's plaintext.
#[derive(Serialize, Deserialize)]
struct StoredPassword {
    username: String,
    password: String,
}

impl EncryptedPassword {
    /// `username`'s password, kept at `path` under `key`.
    pub fn new(path: impl Into<PathBuf>, key: EncryptionKey, username: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            key,
            username: username.into(),
        }
    }

    /// Where the password file is.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Stores (or replaces) the password: an owner-only file, written
    /// atomically.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`] if the file cannot be written.
    pub fn save(&self, password: &SecretString) -> Result<(), StoreError> {
        let stored = StoredPassword {
            username: self.username.clone(),
            password: password.expose_secret().to_owned(),
        };
        let plaintext =
            Zeroizing::new(serde_json::to_vec(&stored).map_err(|_| StoreError::Corrupt)?);
        drop(Zeroizing::new(stored.password));
        let sealed = seal(&self.key, PASSWORD_FORMAT, &plaintext)?;
        write_atomically(&self.path, &sealed)
    }

    /// The stored password, if there is one.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] if the file was sealed under another key,
    /// changed, is not a password file, or holds another account's
    /// password; [`StoreError::Io`] if it cannot be read.
    pub fn load(&self) -> Result<Option<SecretString>, StoreError> {
        let Some(file) = read_if_present(&self.path)? else {
            return Ok(None);
        };
        let plaintext = open_bytes(&self.key, PASSWORD_FORMAT, &file)?;
        let stored: StoredPassword =
            serde_json::from_slice(&plaintext).map_err(|_| StoreError::Corrupt)?;
        let password = SecretString::from(stored.password);
        if stored.username != self.username {
            return Err(StoreError::Corrupt);
        }
        Ok(Some(password))
    }

    /// Deletes the password file, if there is one. Returns whether there
    /// was.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`] if it exists and cannot be removed.
    pub fn delete(&self) -> Result<bool, StoreError> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    }
}

impl From<EncryptedPassword> for PasswordSource {
    fn from(file: EncryptedPassword) -> Self {
        let username = file.username.clone();
        Self::new(username, move || {
            file.load()?
                .ok_or_else(|| "no remembered password for this account".into())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens() -> TokenSet {
        TokenSet {
            access_token: SecretString::from("synthetic-access"),
            refresh_token: Some(SecretString::from("synthetic-refresh")),
            expires_at: Timestamp::from_second(1_800_000_000).unwrap(),
        }
    }

    fn store(dir: &tempfile::TempDir, key: &EncryptionKey) -> EncryptedFileStore {
        EncryptedFileStore::new(dir.path().join("tokens.enc"), key.clone())
    }

    #[tokio::test]
    async fn round_trips_and_the_file_shows_no_secret() {
        let dir = tempfile::tempdir().unwrap();
        let key = EncryptionKey::generate().unwrap();
        let store = store(&dir, &key);
        assert!(store.load().await.unwrap().is_none());

        store.save(&tokens()).await.unwrap();
        let loaded = store.load().await.unwrap().unwrap();
        assert_eq!(loaded.access_token.expose_secret(), "synthetic-access");
        assert_eq!(
            loaded.refresh_token.unwrap().expose_secret(),
            "synthetic-refresh"
        );
        assert_eq!(loaded.expires_at, tokens().expires_at);

        let on_disk = std::fs::read_to_string(store.path()).unwrap();
        assert!(on_disk.contains(FORMAT));
        assert!(!on_disk.contains("synthetic"), "{on_disk}");
        assert!(!on_disk.contains("expires_at"), "{on_disk}");
    }

    #[tokio::test]
    async fn every_save_uses_a_fresh_nonce() {
        let dir = tempfile::tempdir().unwrap();
        let key = EncryptionKey::generate().unwrap();
        let store = store(&dir, &key);
        store.save(&tokens()).await.unwrap();
        let first = std::fs::read(store.path()).unwrap();
        store.save(&tokens()).await.unwrap();
        let second = std::fs::read(store.path()).unwrap();
        assert_ne!(first, second);
    }

    #[tokio::test]
    async fn a_wrong_key_is_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        store(&dir, &EncryptionKey::generate().unwrap())
            .save(&tokens())
            .await
            .unwrap();
        let other = store(&dir, &EncryptionKey::generate().unwrap());
        assert!(matches!(other.load().await, Err(StoreError::Corrupt)));
    }

    #[tokio::test]
    async fn a_tampered_file_is_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let key = EncryptionKey::generate().unwrap();
        let store = store(&dir, &key);
        store.save(&tokens()).await.unwrap();
        let mut sealed: Sealed =
            serde_json::from_slice(&std::fs::read(store.path()).unwrap()).unwrap();
        let mut bytes = STANDARD.decode(&sealed.ciphertext).unwrap();
        bytes[0] ^= 1;
        sealed.ciphertext = STANDARD.encode(bytes);
        std::fs::write(store.path(), serde_json::to_vec(&sealed).unwrap()).unwrap();
        assert!(matches!(store.load().await, Err(StoreError::Corrupt)));

        // A plain FileStore file is not accepted either.
        FileStore::new(store.path()).save(&tokens()).await.unwrap();
        assert!(matches!(store.load().await, Err(StoreError::Corrupt)));
    }

    #[test]
    fn keys_round_trip_through_base64_and_never_print() {
        let key = EncryptionKey::generate().unwrap();
        let again = EncryptionKey::from_base64(&key.to_base64()).unwrap();
        assert_eq!(again.0.expose_secret(), key.0.expose_secret());
        assert_eq!(format!("{key:?}"), "EncryptionKey([REDACTED])");
        assert!(format!("{:?}", key.to_base64()).contains("REDACTED"));

        for bad in ["", "not base64!", "c2hvcnQ="] {
            assert!(matches!(
                EncryptionKey::from_base64(&SecretString::from(bad)),
                Err(StoreError::Corrupt)
            ));
        }
    }

    #[tokio::test]
    async fn the_lock_and_cooldown_are_the_file_stores() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir, &EncryptionKey::generate().unwrap());
        let at = Timestamp::from_second(1_800_000_000).unwrap();
        store.set_failed_login(Some(at)).await.unwrap();
        assert_eq!(store.failed_login().await.unwrap(), Some(at));
        let _guard = store.lock().await.unwrap();
        assert!(dir.path().join("tokens.enc.lock").exists());
    }

    fn password(dir: &tempfile::TempDir, key: &EncryptionKey, user: &str) -> EncryptedPassword {
        EncryptedPassword::new(dir.path().join("password.enc"), key.clone(), user)
    }

    #[test]
    fn a_password_round_trips_and_shows_nothing_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let key = EncryptionKey::generate().unwrap();
        let file = password(&dir, &key, "rider@example.test");
        assert!(file.load().unwrap().is_none());
        assert!(!file.delete().unwrap());

        file.save(&SecretString::from("synthetic-password"))
            .unwrap();
        let source: PasswordSource = file.clone().into();
        assert_eq!(source.username(), "rider@example.test");
        assert_eq!(
            source.password().unwrap().expose_secret(),
            "synthetic-password"
        );

        let on_disk = std::fs::read_to_string(file.path()).unwrap();
        assert!(on_disk.contains(PASSWORD_FORMAT));
        assert!(!on_disk.contains("synthetic"), "{on_disk}");
        assert!(!on_disk.contains("rider"), "{on_disk}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(file.path()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        assert!(file.delete().unwrap());
        assert!(file.load().unwrap().is_none());
        assert!(source.password().is_err());
    }

    #[test]
    fn a_password_under_a_wrong_key_or_for_another_account_is_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let key = EncryptionKey::generate().unwrap();
        password(&dir, &key, "rider@example.test")
            .save(&SecretString::from("synthetic-password"))
            .unwrap();
        let wrong_key = password(
            &dir,
            &EncryptionKey::generate().unwrap(),
            "rider@example.test",
        );
        assert!(matches!(wrong_key.load(), Err(StoreError::Corrupt)));
        let other_account = password(&dir, &key, "someone@example.test");
        assert!(matches!(other_account.load(), Err(StoreError::Corrupt)));
    }

    #[tokio::test]
    async fn a_token_file_and_a_password_file_are_not_interchangeable() {
        let dir = tempfile::tempdir().unwrap();
        let key = EncryptionKey::generate().unwrap();
        let tokens_file = store(&dir, &key);
        tokens_file.save(&tokens()).await.unwrap();
        let as_password =
            EncryptedPassword::new(tokens_file.path(), key.clone(), "rider@example.test");
        assert!(matches!(as_password.load(), Err(StoreError::Corrupt)));

        let file = password(&dir, &key, "rider@example.test");
        file.save(&SecretString::from("synthetic-password"))
            .unwrap();
        let as_tokens = EncryptedFileStore::new(file.path(), key);
        assert!(matches!(as_tokens.load().await, Err(StoreError::Corrupt)));
    }
}
