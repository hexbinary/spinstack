//! `auth login`, `auth status`, `auth logout` (ADR-0003 §6, ADR-0002 §7).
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
        })?;
    let user_agent = args
        .user_agent
        .or_else(|| previous(|c| &c.user_agent))
        .ok_or_else(|| {
            CliError::invalid_input(
                "--user-agent",
                "needed the first time (or SPINSTACK_USER_AGENT)",
            )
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
        remember_password: store_kind == StoreKind::Keychain && !args.no_remember,
        read_only: existing.as_ref().is_some_and(|c| c.read_only),
    };

    // The store first: a locked Keychain fails here, before any request
    // to Peloton.
    let store = Store::open(&config, paths, true)?;
    store.load().await?;
    let password = read_password(args.password_stdin)?;

    let tokens = session::authenticator(&config)?
        .login_with_password(&config.username, &password)
        .await?;
    store.save(&tokens).await?;
    store.clear_failed_login().await?;
    #[cfg(target_os = "macos")]
    remember(&config, &password)?;
    config.save(paths)?;

    out.object(&json!({
        "logged_in": true,
        "store": config.store.name(),
        "expires_at": tokens.expires_at.to_string(),
        "password_remembered": config.remember_password,
        "unattended_relogin": config.remember_password,
    }));
    Ok(())
}

/// Keeps the password in the Keychain, or removes an old one, as `config`
/// says.
#[cfg(target_os = "macos")]
fn remember(config: &Config, password: &SecretString) -> Result<(), CliError> {
    if config.store == StoreKind::Keychain {
        let keychain = session::password(config);
        if config.remember_password {
            keychain.save(password)?;
        } else {
            keychain.delete()?;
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
