# spinstack

Unofficial Rust client for the Peloton API: your workouts and their
metrics, the on-demand class library, the Stack, the schedule and
bookmarks. Async, typed, and careful with your credentials.

> **Not affiliated with Peloton.** spinstack is an independent project. It is
> not endorsed by or supported by Peloton Interactive, Inc. "Peloton" is a
> trademark of its owner and appears here only to say what this crate talks
> to. Peloton has no public API for individuals; the endpoints used here are
> undocumented and can change or disappear at any time.

**Status:** early (0.x), distributed as GitHub releases for macOS and
Linux, not on crates.io.
Every method below, and every command of the `spinstack` command line, has
been run against a real account (December 2026). See [Install](#install).

## What it does

| Area | Methods on [`Client`](https://docs.rs/spinstack/latest/spinstack/struct.Client.html) |
|---|---|
| Your account | `me`, `user_id`, `overview` (streaks, personal records, counts), `achievements` |
| Workouts | `workouts` (a page, with each class and instructor), `workout`, `performance_graph` (metrics sampled over time, segments, targets) |
| Class library | `classes` (search with a `ClassQuery`), `class_details` (cues, targets), `instructors`, `class_filters`, `browse_categories`, `library_metadata` |
| Bookmarks | `add_favorite`, `remove_favorite` |
| The Stack | `stack`, `add_to_stack`, `remove_from_stack`, `set_stack`, `clear_stack`, `stacked_classes` |
| The schedule | `schedule`, `schedule_entries`, `scheduled_class`, `schedule_class`, `reschedule`, `unschedule` |
| Anything else | `get_json` (any REST path on the API host), `graphql_raw` (any gateway operation) |

**Every write is verified by reading it back.** Peloton's gateway answers
"success" for writes it ignored, so spinstack never takes its word: a write
the account does not show is `Error::NotReflected`, and a refusal the
gateway encodes as an error type (`CannotScheduleClassError`, ...) is
`Error::Refused`, never success.

## Command line

`spinstack-cli` puts the library behind one command, `spinstack`, made
for AI agents first and people second. Its output is JSON when piped, with
a short default set of fields and `--fields` for more. Failures are one
JSON object with a fixed exit code. `spinstack schema` describes every
command. Writes are marked everywhere, can be rehearsed with `--dry-run`,
are logged, and print the command that undoes them. It runs on macOS and
Linux.

```sh
spinstack auth login --username you@example.com --client-id <id> --user-agent "<UA>"
spinstack workouts list --limit 5 --fields id,start_time,ride.title
```

All of it is in [cli/README.md](https://github.com/hexbinary/spinstack/blob/main/cli/README.md),
and the design in
[ADR-0003](https://github.com/hexbinary/spinstack/blob/main/docs/adr/0003-agent-friendly-cli.md).

## Install

Each release is a version tag, `vX.Y.Z`, shared by the library and the
command line, published on GitHub and on crates.io, with the changes in [CHANGELOG.md](https://github.com/hexbinary/spinstack/blob/main/CHANGELOG.md).

### The command line

Download your machine's archive from the
[latest release](https://github.com/hexbinary/spinstack/releases/latest):

| Machine | Archive |
|---|---|
| macOS, Apple Silicon | `spinstack-X.Y.Z-aarch64-apple-darwin.tar.gz` |
| macOS, Intel | `spinstack-X.Y.Z-x86_64-apple-darwin.tar.gz` |
| Linux, Intel or AMD (x86-64) | `spinstack-X.Y.Z-x86_64-unknown-linux-musl.tar.gz` |
| Linux, ARM (arm64) | `spinstack-X.Y.Z-aarch64-unknown-linux-musl.tar.gz` |

The Linux builds are static and run on any distribution. Then check and
install it:

```sh
V=0.1.1 T=aarch64-apple-darwin    # the version, and your machine from the table
U=https://github.com/hexbinary/spinstack/releases/download/v$V
curl -LO $U/spinstack-$V-$T.tar.gz -LO $U/SHA256SUMS
shasum -a 256 -c --ignore-missing SHA256SUMS     # Linux: sha256sum -c --ignore-missing SHA256SUMS
gh attestation verify spinstack-$V-$T.tar.gz --repo hexbinary/spinstack   # optional
tar -xzf spinstack-$V-$T.tar.gz
install spinstack-$V-$T/spinstack ~/.local/bin/  # or anywhere on your PATH
spinstack --version
```

`gh attestation verify` proves the archive was built by this repository's
release workflow from the tagged source.

On macOS the binaries are not signed by Apple, which shows in two ways.
An archive downloaded in a browser is quarantined: allow it in System
Settings → Privacy & Security, or run `xattr -d com.apple.quarantine
spinstack`. (`curl` downloads are not quarantined.) And after an upgrade,
macOS asks once more before `spinstack` can read the password it keeps in
the Keychain; choose Always Allow.

From source instead, with Rust 1.89 or later:

```sh
cargo install --locked spinstack-cli    # installs the `spinstack` command
```

Logging in the first time needs Peloton's web-app client id and your
browser's User-Agent: [docs/credentials.md](https://github.com/hexbinary/spinstack/blob/main/docs/credentials.md)
shows where to find both, once.

### The library

From [crates.io](https://crates.io/crates/spinstack):

```toml
[dependencies]
spinstack = "0.1"
tokio = { version = "1", features = ["macros", "rt"] }
```

Each release also carries `spinstack-X.Y.Z.crate`, the packaged source of
that tag, for anyone who vendors dependencies.

## Quick start

```rust,no_run
use spinstack::auth::AuthConfig;
use spinstack::store::FileStore;
use spinstack::{ClassQuery, Client, PasswordSource, Ride, SecretString};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = AuthConfig::new(
        std::env::var("SPINSTACK_CLIENT_ID")?,      // see "Credentials" below
        "my-app/1.0 (+https://example.com/my-app)", // your User-Agent
    );
    let client = Client::builder(config)
        // Where tokens live between runs; see "Where secrets live".
        .token_store(FileStore::new("tokens.json"))
        // Lets the client log in by itself, now and whenever the refresh
        // token dies. Fetched only when needed, never stored by spinstack.
        .password(PasswordSource::new("rider@example.com", || {
            Ok(SecretString::from(std::env::var("PELOTON_PASSWORD")?))
        }))
        .build()?;

    // Reads.
    let page = client.workouts(0, 10).await?;
    for workout in &page.workouts {
        let title = workout.ride.as_ref().and_then(|ride| ride.title.as_deref());
        println!("{:?}  {}", workout.start_time, title.unwrap_or("-"));
    }
    if let Some(latest) = page.workouts.first() {
        let graph = client.performance_graph(&latest.id, 5).await?;
        if let Some(output) = graph.metric("output") {
            println!("max output: {:?} {:?}", output.max_value, output.display_unit);
        }
    }

    // A write, read back: the Stack now holds exactly these three classes.
    let found = client.classes(&ClassQuery::new("cycling").page(0, 3)).await?;
    let classes: Vec<_> = found.rides.iter().map(Ride::class_token).collect();
    client.set_stack(&classes).await?;
    Ok(())
}
```

The client loads tokens on first use, refreshes them shortly before they
expire (one refresh at a time, even across processes sharing a store),
saves the new tokens **before** using them, retries once after a 401 and
once after a 429, and paces requests (500 ms apart by default). With a
`PasswordSource` it needs no person at all, ever.

Accounts with two-factor authentication log in once in a browser
(`Authenticator::start_browser_login` / `finish_browser_login`), save the
tokens to the store, and run unattended from then on as long as the
refresh token stays alive.

## Where secrets live

spinstack stores a password or tokens only where you tell it to.

| Store | For | At rest |
|---|---|---|
| `MemoryStore` | tests, one-off scripts | gone at exit |
| `FileStore` | trusted machines | JSON, owner-only file, **plain text** |
| `EncryptedFileStore` (feature `encrypted-file`) | servers, cron, ssh sessions | AES-256-GCM under a key you supply |
| `KeychainStore` (feature `keychain-macos`) | desktop tools on macOS | the Keychain, tied to your program |
| your own `TokenStore` | an encrypted table, a secrets manager | up to you |

The password comes from a `PasswordSource`: a function you write,
`KeychainPassword` on macOS, or `EncryptedPassword` (feature
`encrypted-file`), sealed in a file under the same kind of key as
`EncryptedFileStore`. On macOS, with both:

```rust,ignore
use spinstack::store::{KeychainPassword, KeychainStore};

let password = KeychainPassword::new("my-app", "rider@example.com");
password.save(&typed_once)?; // one-time setup, e.g. a `login --remember` command

let client = Client::builder(config)
    .token_store(KeychainStore::new("my-app", "rider@example.com", state_dir))
    .password(password.into())
    .build()?;
```

Keychain items are encrypted at rest, and any program other than yours
asking for them triggers a system prompt. The Keychain is unavailable
without a login session (over ssh, macOS answers error -25308); use
`EncryptedFileStore` there, with its key from wherever your supervisor
keeps secrets:

```rust,ignore
use spinstack::store::{EncryptedFileStore, EncryptionKey};

let key = EncryptionKey::from_base64(&SecretString::from(std::env::var("MY_APP_TOKEN_KEY")?))?;
let store = EncryptedFileStore::new("/var/lib/my-app/tokens.enc", key.clone());
```

To log in again unattended there too, seal the password beside it, once a
login has accepted it (ADR-0006). Whoever can read the key can then read
the password, not just the tokens, so keep the key apart:

```rust,ignore
use spinstack::store::EncryptedPassword;

let password = EncryptedPassword::new("/var/lib/my-app/password.enc", key, "rider@example.com");
password.save(&typed_once)?;
let client = Client::builder(config)
    .token_store(store)
    .password(password.into())
    .build()?;
```

**If an unattended login fails** (a changed password, a captcha), the
client stops trying for an hour (`Error::LoginCoolingDown { until }`,
`ClientBuilder::login_cooldown`), and remembers that in the store across
runs, so a cron job cannot get the account locked by retrying.

**Nothing secret is printed.** Tokens and passwords are `SecretString`s
(`[REDACTED]` in `{:?}`); errors never carry a response body; unmodelled
response fields print their names only (Peloton's profile includes your
email, phone number and a third-party access token); GraphQL errors keep
their codes, not their messages.

The full model, including how to give an AI agent a Peloton capability
without giving it a credential:
[ADR-0002](https://github.com/hexbinary/spinstack/blob/main/docs/adr/0002-secrets-unattended-login-and-agents.md).

## Credentials

spinstack ships **no** Peloton client credentials. The caller supplies the
OAuth client id that Peloton's web app uses and a User-Agent:
[docs/credentials.md](https://github.com/hexbinary/spinstack/blob/main/docs/credentials.md)
shows how to find both in a browser, in about two minutes.

## Typed, but never stuck

Response types require only what spinstack relies on (ids, mostly) and keep
every field they do not model in an `extra` map, so Peloton adding a field
breaks nothing and a field spinstack has no type for is still one lookup
away. The names of unmodelled fields are logged through `tracing` at
`debug`, once per type, never their values. A response that does not fit
is `Error::Decode` naming the field's path (`data[3].ride.id`), never its
value.

## Feature flags

| Feature | Adds | Crates added |
|---|---|---|
| `encrypted-file` | `EncryptedFileStore`, `EncryptionKey` | none (its cipher is the one TLS already uses) |
| `keychain-macos` | `KeychainStore`, `KeychainPassword` (macOS only) | none |

No feature is on by default. A Windows Credential Manager store is designed
(ADR-0002) but not built; on Windows, use `EncryptedFileStore`.

## Scope

- Your own account's data: profile, workouts, metrics, records,
  achievements.
- The class library: search, filters, class details.
- Planning: bookmarks, the Stack and the schedule.

Out of scope, permanently: downloading or streaming class video or music,
and anything that reads another member's data.

How the gateway behaves, as observed, with dates:
[docs/gateway.md](https://github.com/hexbinary/spinstack/blob/main/docs/gateway.md).

## Live checks

The tests never reach Peloton; they run against mock servers. These
examples do, with your account, and print counts and shapes rather than
your data:

| Example | Does |
|---|---|
| `login` | logs in with a password and refreshes once |
| `typed` | runs every typed read (`-- --all` decodes every workout) |
| `shape` | prints a response's field names and types, never its values |
| `writes` | a round trip through the Stack, schedule and bookmarks that restores everything (needs an explicit flag) |
| `probe` | reads gateway operations' shapes from validation errors; changes nothing |

Each documents its environment variables at the top of its file. The
command line is checked live by hand the same way: reads, then each write
with `--dry-run`, for real, and its printed `undo`.

## Minimum Rust version, and dependencies

Rust 1.89 or later. Dependencies are few and each is justified in
[docs/practices.md](https://github.com/hexbinary/spinstack/blob/main/docs/practices.md);
HTTPS through reqwest and rustls is most of the tree. An application that
never handles non-ASCII domain names can drop about 20 more crates (run
this in the application, not in a library):

```sh
cargo update -p idna_adapter --precise 1.0.0
```

This turns off Unicode domain-name support for the whole application (see
[`idna_adapter`](https://docs.rs/crate/idna_adapter/latest)). Peloton's
hosts are plain ASCII, so spinstack works either way.

## Development

```sh
make tools          # once: cargo-nextest, cargo-deny, cargo-hack
make check          # fmt, clippy, tests, docs, cargo-deny: what CI runs
make keychain-test  # macOS, in a login session: the Keychain store's tests
make linux-check    # `make check` on Linux, in a container (podman or docker)
```

CI runs every check on Linux, and clippy and the tests on macOS as well.
Linux from a Mac: [docs/linux.md](https://github.com/hexbinary/spinstack/blob/main/docs/linux.md).

How the project is set up and why:
[docs/practices.md](https://github.com/hexbinary/spinstack/blob/main/docs/practices.md).
Decisions: [docs/adr](https://github.com/hexbinary/spinstack/tree/main/docs/adr).
Releasing (a version tag makes a draft GitHub release with the binaries):
[docs/releasing.md](https://github.com/hexbinary/spinstack/blob/main/docs/releasing.md).

## License

Licensed under either of [Apache License, Version 2.0](https://github.com/hexbinary/spinstack/blob/main/LICENSE-APACHE)
or [MIT license](https://github.com/hexbinary/spinstack/blob/main/LICENSE-MIT)
at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in this crate by you, as defined in the Apache-2.0 license, shall
be dual licensed as above, without any additional terms or conditions.
