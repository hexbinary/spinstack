use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use jiff::Timestamp;
use secrecy::{ExposeSecret as _, SecretString};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{BoxFuture, StoreGuard, TokenStore};
use crate::{StoreError, TokenSet};

/// Keeps tokens in one JSON file, readable only by its owner.
///
/// - **Permissions:** created with mode `0600` on Unix.
/// - **Crash safety:** a save writes a temporary file in the same directory,
///   flushes it to disk, then renames it over the old file. A crash leaves
///   either the old tokens or the new ones, never half a file.
/// - **Locking:** [`TokenStore::lock`] takes an OS lock on a sibling file,
///   `<name>.lock`, so separate processes sharing the file take turns.
///   Machines sharing a network filesystem are not supported.
/// - **No password, ever.** The file holds tokens only (ADR-0001 §5).
///
/// The file holds working credentials in plain text, protected by its
/// permissions. Where that is not good enough, use the keychain store.
#[derive(Debug, Clone)]
pub struct FileStore {
    path: PathBuf,
}

impl FileStore {
    /// A store kept at `path`. Nothing is touched until the first load or
    /// save; the parent directory is created on save if missing.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Where the tokens are kept.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// The file's layout. `version` lets a later release change it and still
/// read old files.
#[derive(Serialize, Deserialize)]
struct Stored<T> {
    version: u32,
    access_token: T,
    refresh_token: Option<T>,
    expires_at: Timestamp,
}

const VERSION: u32 = 1;

/// Runs blocking filesystem work on tokio's blocking thread pool, so it does
/// not stall the async tasks sharing this thread.
pub(super) async fn blocking<T, F>(work: F) -> Result<T, StoreError>
where
    F: FnOnce() -> Result<T, StoreError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|join| StoreError::Io(io::Error::other(join)))?
}

impl TokenStore for FileStore {
    fn load(&self) -> BoxFuture<'_, Result<Option<TokenSet>, StoreError>> {
        let path = self.path.clone();
        Box::pin(blocking(move || read_tokens(&path)))
    }

    fn save<'a>(&'a self, tokens: &'a TokenSet) -> BoxFuture<'a, Result<(), StoreError>> {
        let path = self.path.clone();
        Box::pin(async move {
            // Serialize here, borrowing the secrets; only the JSON bytes
            // cross to the blocking thread, and they are wiped when dropped.
            let json = encode(tokens)?;
            blocking(move || write_atomically(&path, &json)).await
        })
    }

    fn lock(&self) -> BoxFuture<'_, Result<StoreGuard, StoreError>> {
        let path = lock_path(&self.path);
        Box::pin(blocking(move || {
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            let file = OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&path)?;
            // Blocks until no other handle holds the lock. Dropping `file`
            // (inside the guard) releases it.
            file.lock()?;
            Ok(StoreGuard::new(file))
        }))
    }

    fn failed_login(&self) -> BoxFuture<'_, Result<Option<Timestamp>, StoreError>> {
        let path = login_path(&self.path);
        Box::pin(blocking(move || {
            let bytes = match fs::read(&path) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e.into()),
            };
            let state: LoginState =
                serde_json::from_slice(&bytes).map_err(|_| StoreError::Corrupt)?;
            Ok(state.failed_login_at)
        }))
    }

    fn set_failed_login(&self, at: Option<Timestamp>) -> BoxFuture<'_, Result<(), StoreError>> {
        let path = login_path(&self.path);
        Box::pin(blocking(move || {
            if at.is_none() {
                return match fs::remove_file(&path) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.into()),
                    _ => Ok(()),
                };
            }
            let json = serde_json::to_vec(&LoginState {
                failed_login_at: at,
            })
            .map_err(|_| StoreError::Corrupt)?;
            write_atomically(&path, &json)
        }))
    }
}

/// `<path>.login`: when an unattended login last failed. Holds no secret.
#[derive(Serialize, Deserialize)]
struct LoginState {
    failed_login_at: Option<Timestamp>,
}

fn login_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".login");
    path.with_file_name(name)
}

/// The token set as the JSON a token file holds, in a buffer wiped on drop.
pub(super) fn encode(tokens: &TokenSet) -> Result<Zeroizing<Vec<u8>>, StoreError> {
    serde_json::to_vec_pretty(&Stored {
        version: VERSION,
        access_token: tokens.access_token.expose_secret(),
        refresh_token: tokens
            .refresh_token
            .as_ref()
            .map(secrecy::ExposeSecret::expose_secret),
        expires_at: tokens.expires_at,
    })
    .map(Zeroizing::new)
    .map_err(|_| StoreError::Corrupt)
}

/// A token set from the JSON a token file holds.
pub(super) fn decode(json: &[u8]) -> Result<TokenSet, StoreError> {
    let stored: Stored<String> = serde_json::from_slice(json).map_err(|_| StoreError::Corrupt)?;
    if stored.version != VERSION {
        return Err(StoreError::Corrupt);
    }
    Ok(TokenSet {
        access_token: SecretString::from(stored.access_token),
        refresh_token: stored.refresh_token.map(SecretString::from),
        expires_at: stored.expires_at,
    })
}

/// The file's bytes, wiped on drop, or `None` if there is no file.
pub(super) fn read_if_present(path: &Path) -> Result<Option<Zeroizing<Vec<u8>>>, StoreError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn read_tokens(path: &Path) -> Result<Option<TokenSet>, StoreError> {
    read_if_present(path)?
        .map(|bytes| decode(&bytes))
        .transpose()
}

/// `<path>.lock`, next to the token file.
fn lock_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".lock");
    path.with_file_name(name)
}

/// A temporary name in the same directory, unique per process and save, so
/// the rename stays on one filesystem and two saves never share a file.
fn temp_path(path: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(
        ".tmp.{}.{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    path.with_file_name(name)
}

pub(super) fn write_atomically(path: &Path, contents: &[u8]) -> Result<(), StoreError> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
    if let Some(dir) = dir {
        fs::create_dir_all(dir)?;
    }
    let tmp = temp_path(path);
    let written = (|| -> io::Result<()> {
        let mut file = owner_only().write(true).create_new(true).open(&tmp)?;
        file.write_all(contents)?;
        file.sync_all()?;
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if let Err(e) = written {
        // Best effort: the temporary file may not exist.
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    // Flush the directory entry too, so the rename itself survives a crash.
    #[cfg(unix)]
    if let Some(dir) = dir {
        File::open(dir)?.sync_all()?;
    }
    Ok(())
}

/// Open options that create files readable and writable by the owner only.
fn owner_only() -> OpenOptions {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn tokens(access: &str, refresh: Option<&str>) -> TokenSet {
        TokenSet {
            access_token: SecretString::from(access),
            refresh_token: refresh.map(SecretString::from),
            expires_at: Timestamp::from_second(1_800_000_000).unwrap(),
        }
    }

    #[tokio::test]
    async fn a_missing_file_is_an_empty_store() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileStore::new(dir.path().join("tokens.json"));
        assert!(store.load().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn save_then_load_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileStore::new(dir.path().join("nested/tokens.json"));
        store.save(&tokens("a1", Some("r1"))).await.unwrap();
        store.save(&tokens("a2", None)).await.unwrap();

        let loaded = store.load().await.unwrap().unwrap();
        assert_eq!(loaded.access_token.expose_secret(), "a2");
        assert!(loaded.refresh_token.is_none());
        assert_eq!(loaded.expires_at.as_second(), 1_800_000_000);

        // Only the token file is left: no temporary files behind.
        let names: Vec<_> = fs::read_dir(dir.path().join("nested"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["tokens.json"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_file_is_readable_by_its_owner_only() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let store = FileStore::new(dir.path().join("tokens.json"));
        store.save(&tokens("a", Some("r"))).await.unwrap();
        let mode = fs::metadata(store.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[tokio::test]
    async fn unreadable_contents_are_corrupt_without_quoting_them() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileStore::new(dir.path().join("tokens.json"));
        for contents in [
            "not json".to_owned(),
            r#"{"version": 99, "access_token": "x", "refresh_token": null, "expires_at": "2027-01-15T08:00:00Z"}"#.to_owned(),
            r#"{"version": 1, "access_token": 42}"#.to_owned(),
        ] {
            fs::write(store.path(), &contents).unwrap();
            let err = store.load().await.unwrap_err();
            assert!(matches!(err, StoreError::Corrupt), "{err:?}");
        }
    }

    #[tokio::test]
    async fn the_failed_login_time_round_trips_and_clears() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileStore::new(dir.path().join("tokens.json"));
        assert_eq!(store.failed_login().await.unwrap(), None);

        let at = Timestamp::from_second(1_800_000_000).unwrap();
        store.set_failed_login(Some(at)).await.unwrap();
        assert_eq!(store.failed_login().await.unwrap(), Some(at));
        // Kept apart from the tokens, which are untouched.
        assert!(store.load().await.unwrap().is_none());

        store.set_failed_login(None).await.unwrap();
        assert_eq!(store.failed_login().await.unwrap(), None);
        assert!(!dir.path().join("tokens.json.login").exists());
        // Clearing what is not there is fine.
        store.set_failed_login(None).await.unwrap();
    }

    #[tokio::test]
    async fn an_unreadable_failed_login_file_is_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileStore::new(dir.path().join("tokens.json"));
        fs::write(dir.path().join("tokens.json.login"), "not json").unwrap();
        assert!(matches!(
            store.failed_login().await,
            Err(StoreError::Corrupt)
        ));
    }

    #[tokio::test]
    async fn the_lock_is_exclusive_across_handles() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tokens.json");
        // Two stores on one path stand in for two processes: each lock opens
        // its own file handle, and OS file locks are per handle.
        let one = FileStore::new(&path);
        let two = FileStore::new(&path);

        let held = one.lock().await.unwrap();
        let waiting = tokio::time::timeout(Duration::from_millis(100), two.lock()).await;
        assert!(
            waiting.is_err(),
            "second lock was granted while the first was held"
        );
        drop(held);
        tokio::time::timeout(Duration::from_secs(5), two.lock())
            .await
            .expect("lock not granted after release")
            .unwrap();
    }
}
