//! `auth login`, `auth status`, `auth logout` (ADR-0003 §6, ADR-0002 §7,
//! ADR-0006).
//! No output ever carries a token, the password or the username.

use std::io::{IsTerminal as _, Read as _};

use serde_json::json;
use spinstack::{SecretString, Timestamp};

use crate::args::{AuthCommand, LoginArgs, LogoutArgs, StatusArgs};
use crate::config::{Config, StoreKind};
use crate::fail::CliError;
use crate::output::Output;
use crate::paths::{self, Paths};
use crate::session::{self, LOGIN_COOLDOWN, Store};

/// Where to find the client id and User-Agent the first login needs.
const CREDENTIALS_HINT: &str = "both are found once in a browser, in about two minutes: \
     https://github.com/hexbinary/spinstack/blob/main/docs/credentials.md";

pub(crate) async fn run(command: AuthCommand, paths: &Paths, out: &Output) -> Result<(), CliError> {
    match command {
        AuthCommand::Login(args) => login(args, paths, out).await,
        AuthCommand::Status(args) => status(&args, paths, out).await,
        AuthCommand::Logout(args) => logout(&args, paths, out).await,
    }
}

async fn login(args: LoginArgs, paths: &Paths, out: &Output) -> Result<(), CliError> {
    let existing = Config::load(paths)?;
    let previous = |pick: fn(&Config) -> &String| existing.as_ref().map(|c| pick(c).clone());
    let username = args
        .username
        .or_else(|| previous(|c| &c.username))
        .ok_or_else(|| CliError::invalid_input("--username", "needed the first time"))?;
    let client_id = args
        .client_id
        .or_else(|| previous(|c| &c.client_id))
        .ok_or_else(|| {
            CliError::invalid_input(
                "--client-id",
                "needed the first time (or SPINSTACK_CLIENT_ID): the OAuth client id of \
             Peloton's web app, which spinstack does not ship",
            )
            .with("hint", CREDENTIALS_HINT)
        })?;
    let user_agent = args
        .user_agent
        .or_else(|| previous(|c| &c.user_agent))
        .ok_or_else(|| {
            CliError::invalid_input(
                "--user-agent",
                "needed the first time (or SPINSTACK_USER_AGENT): your browser's User-Agent",
            )
            .with("hint", CREDENTIALS_HINT)
        })?;
    let store_kind = args
        .store
        .or(existing.as_ref().map(|c| c.store))
        .unwrap_or_else(StoreKind::default_for_platform);
    let config = Config {
        username,
        client_id,
        user_agent,
        auth0_client: args
            .auth0_client
            .or_else(|| existing.as_ref().and_then(|c| c.auth0_client.clone())),
        store: store_kind,
        remember_password: match store_kind {
            StoreKind::Keychain => !args.no_remember,
            StoreKind::Encrypted => args.remember,
        },
        read_only: existing.as_ref().is_some_and(|c| c.read_only),
    };

    if store_kind == StoreKind::Keychain && !cfg!(target_os = "macos") {
        return Err(CliError::invalid_input(
            "--store",
            "the Keychain exists only on macOS; use --store encrypted",
        ));
    }
    // The store first: a locked Keychain fails here, before any request
    // to Peloton. Unreadable old tokens do not: this login replaces them.
    let store = Store::open(&config, paths, true)?;
    store.check_usable().await?;
    let password = read_password(args.password_stdin)?;

    let tokens = session::authenticator(&config)?
        .login_with_password(&config.username, &password)
        .await?;
    store.save(&tokens).await?;
    store.clear_failed_login().await?;
    // Only now, after Peloton accepted it: a refused password is never kept.
    remember(&config, paths, &password)?;
    config.save(paths)?;
    let (removed, left) = match &existing {
        Some(old) => forget_previous(old, &config, paths).await,
        None => (Vec::new(), Vec::new()),
    };

    let mut report = json!({
        "logged_in": true,
        "store": config.store.name(),
        "expires_at": tokens.expires_at.to_string(),
        "password_remembered": config.remember_password,
        "unattended_relogin": config.remember_password,
    });
    if !removed.is_empty() {
        report["removed_previous"] = json!(removed);
    }
    if !left.is_empty() {
        report["left_behind"] = json!(left);
        report["hint"] = json!(
            "the previous login's items could not be removed (a locked Keychain?): \
             run `spinstack auth login` again from the desktop to remove them"
        );
    }
    out.object(&report);
    Ok(())
}

/// After a login that changed the account or the store, removes what the
/// previous login kept, which no later command would reach: its tokens,
/// its remembered password, and (for another account) its cache. Best
/// effort, since the new login has already succeeded: what could not be
/// removed is returned, to be reported.
async fn forget_previous(
    old: &Config,
    new: &Config,
    paths: &Paths,
) -> (Vec<&'static str>, Vec<&'static str>) {
    let (mut removed, mut left) = (Vec::new(), Vec::new());
    let account_changed = old.username != new.username;
    if !account_changed && old.store == new.store {
        return (removed, left);
    }
    // Two encrypted logins share one file, which now holds the new tokens.
    if !(old.store == StoreKind::Encrypted && new.store == StoreKind::Encrypted) {
        let deleted = match Store::open(old, paths, false) {
            Ok(store) => store.delete().await,
            Err(err) => Err(err),
        };
        match deleted {
            Ok(true) => removed.push("previous tokens"),
            Ok(false) => {}
            Err(_) => left.push("previous tokens"),
        }
    }
    // Two encrypted logins share one password file, which `remember` has
    // already replaced or removed.
    if old.store == StoreKind::Encrypted && new.store != StoreKind::Encrypted {
        match paths::remove_if_present(&session::password_file(paths)) {
            Ok(true) => removed.push("previous password"),
            Ok(false) => {}
            Err(_) => left.push("previous password"),
        }
    }
    #[cfg(target_os = "macos")]
    if old.store == StoreKind::Keychain && (account_changed || new.store != StoreKind::Keychain) {
        let keychain = session::password(old);
        match keychain.load() {
            Ok(Some(_)) => match keychain.delete() {
                Ok(()) => removed.push("previous password"),
                Err(_) => left.push("previous password"),
            },
            Ok(None) => {}
            Err(_) => left.push("previous password"),
        }
    }
    if account_changed {
        match crate::cache::Cache::new(paths, &old.username, false).clear_account() {
            Ok(true) => removed.push("previous cache"),
            Ok(false) => {}
            Err(_) => left.push("previous cache"),
        }
    }
    (removed, left)
}

/// Keeps the password where the store keeps it (the Keychain, or sealed
/// beside the encrypted tokens), or removes an old one, as `config` says.
fn remember(config: &Config, paths: &Paths, password: &SecretString) -> Result<(), CliError> {
    match config.store {
        #[cfg(target_os = "macos")]
        StoreKind::Keychain => {
            let keychain = session::password(config);
            if config.remember_password {
                keychain.save(password)?;
            } else {
                keychain.delete()?;
            }
        }
        #[cfg(not(target_os = "macos"))]
        StoreKind::Keychain => {}
        StoreKind::Encrypted => {
            if config.remember_password {
                session::encrypted_password(config, paths, true)?
                    .ok_or_else(|| {
                        CliError::internal("no encryption key to seal the password with")
                    })?
                    .save(password)?;
            } else {
                paths::remove_if_present(&session::password_file(paths))
                    .map_err(|err| CliError::local("removing the remembered password", &err))?;
            }
        }
    }
    Ok(())
}

/// The password from stdin (`--password-stdin`) or the terminal, never
/// echoed. With neither, a clear error instead of a prompt.
fn read_password(from_stdin: bool) -> Result<SecretString, CliError> {
    let text = if from_stdin {
        let mut input = String::new();
        std::io::stdin()
            .read_to_string(&mut input)
            .map_err(|err| CliError::local("reading the password from stdin", &err))?;
        let password = input.trim_end_matches(['\r', '\n']).to_owned();
        zeroize::Zeroize::zeroize(&mut input);
        password
    } else if std::io::stdin().is_terminal() {
        rpassword::prompt_password("Peloton password: ")
            .map_err(|err| CliError::local("reading the password", &err))?
    } else {
        return Err(CliError::invalid_input(
            "--password-stdin",
            "no terminal to ask on: pipe the password in with --password-stdin",
        ));
    };
    if text.is_empty() {
        return Err(CliError::invalid_input("password", "empty"));
    }
    Ok(SecretString::from(text))
}

async fn status(args: &StatusArgs, paths: &Paths, out: &Output) -> Result<(), CliError> {
    let Some(config) = Config::load(paths)? else {
        out.object(&json!({
            "logged_in": false,
            "hint": "a human runs: spinstack auth login",
        }));
        return Ok(());
    };
    if args.check {
        // Renews the tokens if needed; any failure is the command's error.
        session::client(&config, paths)?.user_id().await?;
    }
    let store = Store::open(&config, paths, false)?;
    let tokens = store.load().await?;
    let now = Timestamp::now();
    let cooling_until = store
        .failed_login()
        .await?
        .and_then(|at| at.checked_add(LOGIN_COOLDOWN).ok())
        .filter(|until| *until > now);

    let mut report = json!({
        "logged_in": tokens.is_some(),
        "store": config.store.name(),
        "expires_at": tokens.as_ref().map(|t| t.expires_at.to_string()),
        "expired": tokens.as_ref().map(|t| t.expires_at <= now),
        "password_remembered": config.remember_password,
        "unattended_relogin": config.remember_password,
        "login_cooling_down_until": cooling_until.map(|t| t.to_string()),
    });
    if args.check {
        report["checked"] = json!(true);
    }
    if tokens.is_none() {
        report["hint"] = json!("a human runs: spinstack auth login");
    }
    out.object(&report);
    Ok(())
}

async fn logout(args: &LogoutArgs, paths: &Paths, out: &Output) -> Result<(), CliError> {
    let Some(config) = Config::load(paths)? else {
        out.object(&json!({ "logged_out": true, "removed": [] }));
        return Ok(());
    };
    let mut removed = Vec::new();
    if Store::open(&config, paths, false)?.delete().await? {
        removed.push("tokens");
    }
    // Removed whatever the store: it needs no key to delete.
    if paths::remove_if_present(&session::password_file(paths))
        .map_err(|err| CliError::local("removing the remembered password", &err))?
    {
        removed.push("password");
    }
    // A password an earlier Keychain login kept is removed when the store
    // or account changes (`forget_previous`); reading the Keychain here
    // for any other store would fail over ssh, where it is locked.
    #[cfg(target_os = "macos")]
    if config.store == StoreKind::Keychain {
        let keychain = session::password(&config);
        if keychain.load()?.is_some() {
            keychain.delete()?;
            removed.push("password");
        }
    }
    // The cache holds this account's data: it goes with the login.
    if crate::cache::Cache::new(paths, &config.username, false)
        .clear_account()
        .map_err(|err| CliError::local("removing the cache", &err))?
    {
        removed.push("cache");
    }
    if args.forget {
        paths::remove_if_present(&paths.config_file())
            .map_err(|err| CliError::local("removing the settings", &err))?;
        removed.push("settings");
    }
    out.object(&json!({ "logged_out": true, "removed": removed }));
    Ok(())
}
