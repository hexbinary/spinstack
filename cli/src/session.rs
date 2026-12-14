//! Turning the remembered settings into a token store and a client.

use std::time::Duration;

use spinstack::auth::{AuthConfig, Authenticator};
use spinstack::store::{EncryptedFileStore, EncryptedPassword, EncryptionKey, TokenStore as _};
use spinstack::{Client, PasswordSource, SecretString, StoreError, Timestamp, TokenSet, Url};

use crate::config::{Config, StoreKind};
use crate::fail::CliError;
use crate::paths::{self, Paths};

/// The library's default, passed explicitly so `auth status` can say when
/// a cooldown ends.
pub(crate) const LOGIN_COOLDOWN: Duration = Duration::from_secs(60 * 60);

/// Keychain service names: two items per account, never the same one.
#[cfg(target_os = "macos")]
const TOKENS_SERVICE: &str = "spinstack tokens";
#[cfg(target_os = "macos")]
const PASSWORD_SERVICE: &str = "spinstack password";

/// The configured token store.
pub(crate) enum Store {
    #[cfg(target_os = "macos")]
    Keychain(spinstack::store::KeychainStore),
    Encrypted(EncryptedFileStore),
    /// No tokens can be here: the encrypted store's key does not exist
    /// yet, or the settings name a Keychain this system does not have.
    Empty,
}

impl Store {
    /// Opens the store `config` names. With `create`, a missing encryption
    /// key is generated (at login); without, a missing key means no tokens.
    pub(crate) fn open(config: &Config, paths: &Paths, create: bool) -> Result<Self, CliError> {
        match config.store {
            #[cfg(target_os = "macos")]
            StoreKind::Keychain => Ok(Self::Keychain(spinstack::store::KeychainStore::new(
                TOKENS_SERVICE,
                &config.username,
                &paths.state_dir,
            ))),
            // Settings from a Mac (copied, or a shared SPINSTACK_HOME):
            // this machine holds no tokens for them. `auth login` refuses
            // the Keychain itself, before asking for the password.
            #[cfg(not(target_os = "macos"))]
            StoreKind::Keychain => Ok(Self::Empty),
            StoreKind::Encrypted => match key(paths, create)? {
                Some(key) => Ok(Self::Encrypted(EncryptedFileStore::new(
                    paths.state_dir.join("tokens.enc"),
                    key,
                ))),
                None => Ok(Self::Empty),
            },
        }
    }

    pub(crate) async fn load(&self) -> Result<Option<TokenSet>, CliError> {
        Ok(match self {
            #[cfg(target_os = "macos")]
            Self::Keychain(store) => store.load().await?,
            Self::Encrypted(store) => store.load().await?,
            Self::Empty => None,
        })
    }

    /// Checks the store can be used before a login, so a locked Keychain
    /// fails before any request. Tokens that cannot be read (a lost key,
    /// a damaged item) are no obstacle: the login replaces them.
    pub(crate) async fn check_usable(&self) -> Result<(), CliError> {
        let loaded = match self {
            #[cfg(target_os = "macos")]
            Self::Keychain(store) => store.load().await.map(drop),
            Self::Encrypted(store) => store.load().await.map(drop),
            Self::Empty => Ok(()),
        };
        match loaded {
            Ok(()) | Err(StoreError::Corrupt) => Ok(()),
            Err(err) => Err(err.into()),
        }
    }

    pub(crate) async fn save(&self, tokens: &TokenSet) -> Result<(), CliError> {
        match self {
            #[cfg(target_os = "macos")]
            Self::Keychain(store) => store.save(tokens).await?,
            Self::Encrypted(store) => store.save(tokens).await?,
            Self::Empty => return Err(CliError::internal("no encryption key to save tokens with")),
        }
        Ok(())
    }

    /// When the last unattended login failed, if it did.
    pub(crate) async fn failed_login(&self) -> Result<Option<Timestamp>, CliError> {
        Ok(match self {
            #[cfg(target_os = "macos")]
            Self::Keychain(store) => store.failed_login().await?,
            Self::Encrypted(store) => store.failed_login().await?,
            Self::Empty => None,
        })
    }

    pub(crate) async fn clear_failed_login(&self) -> Result<(), CliError> {
        match self {
            #[cfg(target_os = "macos")]
            Self::Keychain(store) => store.set_failed_login(None).await?,
            Self::Encrypted(store) => store.set_failed_login(None).await?,
            Self::Empty => {}
        }
        Ok(())
    }

    /// Deletes the tokens; `true` if there were any.
    pub(crate) async fn delete(&self) -> Result<bool, CliError> {
        let had = self.load().await.ok().flatten().is_some();
        match self {
            #[cfg(target_os = "macos")]
            Self::Keychain(store) => store.delete().await?,
            Self::Encrypted(store) => {
                paths::remove_if_present(store.path())
                    .map_err(|err| CliError::local("removing the token file", &err))?;
            }
            Self::Empty => {}
        }
        Ok(had)
    }
}

/// The encryption key, from its own owner-only file.
fn key(paths: &Paths, create: bool) -> Result<Option<EncryptionKey>, CliError> {
    let path = paths.state_dir.join("key");
    match std::fs::read_to_string(&path).map(zeroize::Zeroizing::new) {
        Ok(text) => {
            let text = SecretString::from(text.trim().to_owned());
            Ok(Some(EncryptionKey::from_base64(&text)?))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if !create {
                return Ok(None);
            }
            let key = EncryptionKey::generate()?;
            let text = spinstack::ExposeSecret::expose_secret(&key.to_base64()).to_owned();
            let text = zeroize::Zeroizing::new(text);
            paths::write_private(&path, text.as_bytes())
                .map_err(|err| CliError::local("saving the encryption key", &err))?;
            Ok(Some(key))
        }
        Err(err) => Err(CliError::local("reading the encryption key", &err)),
    }
}

/// The password the Keychain keeps, for unattended re-login.
#[cfg(target_os = "macos")]
pub(crate) fn password(config: &Config) -> spinstack::store::KeychainPassword {
    spinstack::store::KeychainPassword::new(PASSWORD_SERVICE, &config.username)
}

/// Where the encrypted store keeps a remembered password (ADR-0006).
pub(crate) fn password_file(paths: &Paths) -> std::path::PathBuf {
    paths.state_dir.join("password.enc")
}

/// The password sealed beside the encrypted tokens, under the same key.
/// With `create`, a missing key is generated (at login); without, a
/// missing key means there is no password to read.
pub(crate) fn encrypted_password(
    config: &Config,
    paths: &Paths,
    create: bool,
) -> Result<Option<EncryptedPassword>, CliError> {
    Ok(key(paths, create)?
        .map(|key| EncryptedPassword::new(password_file(paths), key, &config.username)))
}

/// Where unattended re-login gets the password, if it is remembered.
fn password_source(config: &Config, paths: &Paths) -> Result<Option<PasswordSource>, CliError> {
    if !config.remember_password {
        return Ok(None);
    }
    Ok(match config.store {
        #[cfg(target_os = "macos")]
        StoreKind::Keychain => Some(password(config).into()),
        #[cfg(not(target_os = "macos"))]
        StoreKind::Keychain => None,
        StoreKind::Encrypted => encrypted_password(config, paths, false)?.map(Into::into),
    })
}

/// The login configuration from the settings.
pub(crate) fn auth_config(config: &Config) -> AuthConfig {
    let mut auth = AuthConfig::new(&config.client_id, &config.user_agent);
    if let Some(value) = &config.auth0_client {
        auth = auth.with_auth0_client(value);
    }
    if let Some(base) = test_url("SPINSTACK_TEST_AUTH_BASE") {
        auth = auth.with_auth_base(base);
    }
    auth
}

pub(crate) fn authenticator(config: &Config) -> Result<Authenticator, CliError> {
    Ok(Authenticator::new(auth_config(config))?)
}

/// A client using the configured store, logging in again unattended when
/// the password is remembered.
pub(crate) fn client(config: &Config, paths: &Paths) -> Result<Client, CliError> {
    let mut builder = Client::builder(auth_config(config)).login_cooldown(LOGIN_COOLDOWN);
    builder = match Store::open(config, paths, false)? {
        #[cfg(target_os = "macos")]
        Store::Keychain(store) => builder.token_store(store),
        Store::Encrypted(store) => builder.token_store(store),
        Store::Empty => return Err(CliError::login_required("not logged in on this machine")),
    };
    if let Some(source) = password_source(config, paths)? {
        builder = builder.password(source);
    }
    if let Some(base) = test_url("SPINSTACK_TEST_API_BASE") {
        builder = builder.api_base(base);
    }
    if let Some(base) = test_url("SPINSTACK_TEST_GATEWAY") {
        builder = builder.gateway(base);
    }
    if test_url("SPINSTACK_TEST_API_BASE").is_some() {
        builder = builder.pace(Duration::ZERO);
    }
    Ok(builder.build()?)
}

/// Debug builds only: the tests point the CLI at a mock server. A release
/// build ignores these variables, so nothing can redirect a real login.
fn test_url(name: &str) -> Option<Url> {
    if cfg!(debug_assertions) {
        std::env::var(name).ok().and_then(|v| Url::parse(&v).ok())
    } else {
        None
    }
}
