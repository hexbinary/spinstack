//! Prints the shape of an API response, its field names and JSON types,
//! never its values: a live check of the client, and the input for
//! designing spinstack's response types without copying anyone's data.
//!
//! **This talks to Peloton with your account.** It is never run in CI.
//!
//! ```sh
//! export SPINSTACK_CLIENT_ID=...  SPINSTACK_USER_AGENT=...
//! export SPINSTACK_TOKEN_FILE=~/.config/spinstack/tokens.json
//! cargo run --example shape -- /api/me
//! cargo run --example shape -- '/api/user/{user}/workouts' joins=ride limit=2
//! ```
//!
//! `{user}` in the path becomes your user id, `{workout}` the id of your
//! latest workout and `{ride}` the id of its class:
//!
//! ```sh
//! cargo run --example shape -- '/api/workout/{workout}/performance_graph' every_n=5
//! ```
//!
//! No id is printed. Tokens come from the token
//! file (`examples/login.rs` can fill it). If it is empty and
//! `PELOTON_USERNAME` is set, the password is read from standard input
//! and the client logs in by itself.

#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::fmt::Write as _;
use std::io::Read as _;
use std::process::ExitCode;

use serde_json::Value;
use spinstack::auth::AuthConfig;
use spinstack::store::FileStore;
use spinstack::{Client, PasswordSource, SecretString};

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
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or("usage: shape <path> [name=value ...]")?;
    let query: Vec<(String, String)> = args
        .map(|arg| {
            arg.split_once('=')
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .ok_or_else(|| format!("expected name=value, got {arg}"))
        })
        .collect::<Result<_, _>>()?;

    let config = AuthConfig::new(env("SPINSTACK_CLIENT_ID")?, env("SPINSTACK_USER_AGENT")?);
    let mut builder =
        Client::builder(config).token_store(FileStore::new(env("SPINSTACK_TOKEN_FILE")?));
    if let Ok(username) = std::env::var("PELOTON_USERNAME") {
        builder = builder.password(PasswordSource::new(username, || {
            let mut input = String::new();
            std::io::stdin().read_to_string(&mut input)?;
            Ok(SecretString::from(
                input.trim_end_matches(['\r', '\n']).to_owned(),
            ))
        }));
    }
    let client = builder.build()?;

    let mut path = path;
    if path.contains("{user}") {
        path = path.replace("{user}", client.user_id().await?.as_str());
    }
    if path.contains("{workout}") || path.contains("{ride}") {
        let latest = client.workouts(0, 1).await?;
        let workout = latest
            .workouts
            .first()
            .ok_or("no workouts on this account")?;
        path = path.replace("{workout}", workout.id.as_str());
        if let Some(ride) = &workout.ride {
            path = path.replace("{ride}", ride.id.as_str());
        }
    }
    let query: Vec<(&str, &str)> = query
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let value = client.get_json(&path, &query).await?;
    let mut out = String::new();
    shape(&value, 0, &mut out);
    println!("{out}");
    Ok(())
}

fn env(name: &str) -> Result<String, String> {
    std::env::var(name).map_err(|_| format!("{name} is not set"))
}

/// Writes `value`'s shape: objects with their keys, arrays as their first
/// element's shape and a length, scalars as their JSON type.
fn shape(value: &Value, depth: usize, out: &mut String) {
    let pad = "  ".repeat(depth + 1);
    match value {
        Value::Object(map) => {
            out.push('{');
            for (key, value) in map {
                out.push('\n');
                out.push_str(&pad);
                out.push_str(key);
                out.push_str(": ");
                shape(value, depth + 1, out);
            }
            out.push('\n');
            out.push_str(&"  ".repeat(depth));
            out.push('}');
        }
        Value::Array(items) => {
            let _ = write!(out, "[{}] ", items.len());
            match items.first() {
                Some(first) => shape(first, depth, out),
                None => out.push_str("(empty)"),
            }
        }
        Value::String(_) => out.push_str("string"),
        Value::Number(n) if n.is_f64() => out.push_str("float"),
        Value::Number(_) => out.push_str("integer"),
        Value::Bool(_) => out.push_str("bool"),
        Value::Null => out.push_str("null"),
    }
}
