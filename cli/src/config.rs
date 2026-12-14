//! The remembered settings, `config.json`. Not secret (no password, no
//! token), but personal, so owner-only.

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use crate::fail::CliError;
use crate::paths::{self, Paths};

/// Where tokens are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub(crate) enum StoreKind {
    /// The macOS Keychain; the password can be kept too, for unattended
    /// re-login.
    Keychain,
    /// An encrypted file, its key in a separate owner-only file. With
    /// `auth login --remember`, the password is sealed beside it under the
    /// same key, for unattended re-login (ADR-0006).
    Encrypted,
}

impl StoreKind {
    /// The Keychain on macOS, unless this is an ssh session (where the
    /// login Keychain is locked); the encrypted file otherwise.
    pub(crate) fn default_for_platform() -> Self {
        if cfg!(target_os = "macos") && std::env::var_os("SSH_CONNECTION").is_none() {
            Self::Keychain
        } else {
            Self::Encrypted
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Keychain => "keychain",
            Self::Encrypted => "encrypted",
        }
    }
}

/// No `Debug`: nothing prints the username by accident.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Config {
    pub(crate) username: String,
    pub(crate) client_id: String,
    pub(crate) user_agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) auth0_client: Option<String>,
    pub(crate) store: StoreKind,
    /// Whether the password is kept (in the Keychain) for unattended
    /// re-login.
    #[serde(default)]
    pub(crate) remember_password: bool,
    /// Refuse every write (ADR-0003 §7), for an agent meant only to look.
    /// Set by hand in the file.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) read_only: bool,
}

impl Config {
    /// The settings, or `None` before the first `auth login`.
    pub(crate) fn load(paths: &Paths) -> Result<Option<Self>, CliError> {
        let path = paths.config_file();
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(CliError::local("reading the settings", &err)),
        };
        serde_json::from_str(&text).map(Some).map_err(|err| {
            CliError::new(
                1,
                "config",
                format!("{} is not valid: {err}", path.display()),
            )
        })
    }

    pub(crate) fn save(&self, paths: &Paths) -> Result<(), CliError> {
        let mut text = serde_json::to_string_pretty(self)
            .map_err(|err| CliError::internal(format!("encoding the settings: {err}")))?;
        text.push('\n');
        paths::write_private(&paths.config_file(), text.as_bytes())
            .map_err(|err| CliError::local("saving the settings", &err))
    }
}
