//! Logs in to Peloton with a password, refreshes once, and prints only
//! when the tokens expire: a live check of the login against the real
//! service.
//!
//! **This talks to Peloton with your account.** It is never run in CI.
//!
//! ```sh
//! export SPINSTACK_CLIENT_ID=...    # the web app's OAuth client id
//! export SPINSTACK_USER_AGENT=...   # a browser User-Agent string
//! export PELOTON_USERNAME=you@example.com
//! # The password comes on standard input, so it is never in a command
//! # line or shell history: from a hidden prompt ...
//! read -rs PW && printf %s "$PW" | cargo run --example login; unset PW
//! # ... or from the Keychain.
//! security find-generic-password -s peloton -w | cargo run --example login
//! ```
//!
//! Set `SPINSTACK_TOKEN_FILE` to also save the refreshed tokens there (an
//! owner-only file) for later live checks. No token is ever printed.

#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::io::Read as _;
use std::process::ExitCode;

use spinstack::auth::{AuthConfig, Authenticator};
use spinstack::store::{FileStore, TokenStore as _};
use spinstack::{SecretString, Timestamp, TokenSet};

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            let mut source = err.source();
            while let Some(cause) = source {
                eprintln!("  caused by: {cause}");
                source = cause.source();
            }
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let client_id = env("SPINSTACK_CLIENT_ID")?;
    let user_agent = env("SPINSTACK_USER_AGENT")?;
    let username = env("PELOTON_USERNAME")?;
    let password = read_password()?;

    let auth = Authenticator::new(AuthConfig::new(client_id, user_agent))?;

    let tokens = auth.login_with_password(&username, &password).await?;
    report("login", &tokens);

    let tokens = auth.refresh(&tokens).await?;
    report("refresh", &tokens);

    if let Ok(path) = std::env::var("SPINSTACK_TOKEN_FILE") {
        let store = FileStore::new(path);
        store.save(&tokens).await?;
        println!("saved: {}", store.path().display());
    }
    Ok(())
}

fn env(name: &str) -> Result<String, String> {
    std::env::var(name).map_err(|_| format!("{name} is not set"))
}

/// The password from standard input, without a trailing newline.
fn read_password() -> Result<SecretString, String> {
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .map_err(|err| format!("reading the password from standard input: {err}"))?;
    let password = input.trim_end_matches(['\r', '\n']).to_owned();
    zeroize::Zeroize::zeroize(&mut input);
    if password.is_empty() {
        return Err("no password on standard input".to_owned());
    }
    Ok(SecretString::from(password))
}

fn report(step: &str, tokens: &TokenSet) {
    let left = tokens.expires_at.duration_since(Timestamp::now());
    println!(
        "{step}: ok; access token expires {} (in {:.1} h); refresh token {}",
        tokens.expires_at,
        left.as_secs_f64() / 3600.0,
        if tokens.refresh_token.is_some() {
            "present"
        } else {
            "absent"
        },
    );
}
