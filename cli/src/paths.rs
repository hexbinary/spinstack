//! Where the CLI keeps its settings, state and cache.
//!
//! `SPINSTACK_HOME` puts everything under one directory: one per account,
//! or a temporary one in tests. Otherwise the platform's usual places.

use std::io;
use std::path::{Path, PathBuf};

use crate::fail::CliError;

/// The CLI's directories. None of them holds a secret in the clear.
#[allow(clippy::struct_field_names)] // `_dir` says what each one is.
pub(crate) struct Paths {
    /// `config.json`: username, client id, user agent, store kind.
    pub(crate) config_dir: PathBuf,
    /// Lock and cooldown files; the encrypted token file and its key.
    pub(crate) state_dir: PathBuf,
    /// The local cache of results (ADR-0003 §8): the member's own data,
    /// never a token or password.
    pub(crate) cache_dir: PathBuf,
}

impl Paths {
    pub(crate) fn resolve() -> Result<Self, CliError> {
        if let Some(home) = std::env::var_os("SPINSTACK_HOME").filter(|v| !v.is_empty()) {
            let home = PathBuf::from(home);
            return Ok(Self {
                state_dir: home.join("state"),
                cache_dir: home.join("cache"),
                config_dir: home,
            });
        }
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| CliError::internal("neither HOME nor SPINSTACK_HOME is set"))?;
        Ok(platform(&home))
    }

    pub(crate) fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.json")
    }
}

#[cfg(target_os = "macos")]
fn platform(home: &Path) -> Paths {
    let app = home.join("Library/Application Support/spinstack");
    Paths {
        state_dir: app.join("state"),
        cache_dir: home.join("Library/Caches/spinstack"),
        config_dir: app,
    }
}

#[cfg(not(target_os = "macos"))]
fn platform(home: &Path) -> Paths {
    let xdg = |var: &str, default: &str| {
        std::env::var_os(var)
            .filter(|v| !v.is_empty())
            .map_or_else(|| home.join(default), PathBuf::from)
            .join("spinstack")
    };
    Paths {
        config_dir: xdg("XDG_CONFIG_HOME", ".config"),
        state_dir: xdg("XDG_STATE_HOME", ".local/state"),
        cache_dir: xdg("XDG_CACHE_HOME", ".cache"),
    }
}

/// Creates `dir` and its parents, the last one readable only by the user.
/// Parents it has to create (`~/.local/state`, say) are owner-only too, as
/// the XDG Base Directory spec asks; existing ones are left as they are.
pub(crate) fn private_dir(dir: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
        builder.mode(0o700).create(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    builder.create(dir)?;
    Ok(())
}

/// Writes `bytes` to `path` atomically (a temporary file, then a rename),
/// readable only by the user.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write as _;
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    private_dir(dir)?;
    let tmp = path.with_extension("tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)
}

/// Removes `path`; `Ok(false)` if there was nothing to remove.
pub(crate) fn remove_if_present(path: &Path) -> io::Result<bool> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}
