# ADR-0001 · HTTP client, login, token storage and response handling

**Status:** accepted (2026-12-12) · **Decides:** how spinstack talks to Peloton,
logs in, keeps tokens, paces itself, verifies writes and decodes responses.

## Context

Peloton has no public API for individuals. Its web app logs in through Auth0's
authorization-code flow with PKCE; the access token lives about 48 hours and
the refresh token **rotates**: every refresh issues a new one and invalidates
the old. Reads are REST on `api.onepeloton.com`; the Stack and the schedule
are on a GraphQL gateway that answers HTTP 200 with a success payload even for
a write it did not apply. Peloton can change any of this without notice.

spinstack is for other people's applications: CLIs, servers, cron jobs,
desktop tools. It has to work with no human present, keep a user's credentials
safe by default, and stay gentle on an API it has no agreement to use.

## Decisions

### 1. reqwest, directly

The crate depends on `reqwest` (async, `default-features = false`, `rustls`
for TLS, `json` and `cookies`) and does its own networking. No bring-your-own
HTTP client layer: it would add design weight, and the login (redirects, a
CSRF cookie) fits it badly. HTTP sits behind one internal module, so tests run
against a mock server (`wiremock`) and the transport can be separated later if
a user needs it. Pre-1.0, that is an acceptable breaking change.

### 2. Async only

The public API is async and runs on tokio, as reqwest does. No blocking twin:
it would double the API surface. A blocking caller wraps a call in a runtime.

### 3. Three ways to log in

All three end in the same token exchange (`/oauth/token` with the PKCE
verifier) and produce the same token set.

- **Password (unattended).** The flow fitcoach v2 uses: authorize, post the
  credentials, walk the redirects to the callback, exchange the code. Fails
  with a clear error if Peloton puts 2FA or a captcha in the way.
- **Browser-assisted.** spinstack returns the authorize URL (with its PKCE
  verifier and state held by the caller's login session); the user logs in in
  a real browser, 2FA included, and hands back the callback URL; spinstack
  checks the state and exchanges the code.
- **Existing tokens.** The caller supplies a token set it already has.

### 4. Token storage: the library does it, behind a trait

```rust
pub trait TokenStore: Send + Sync {
    fn load(&self) -> BoxFuture<'_, Result<Option<TokenSet>, StoreError>>;
    fn save(&self, tokens: &TokenSet) -> BoxFuture<'_, Result<(), StoreError>>;
    /// Held across a refresh, so two processes sharing a store cannot both
    /// spend the same one-time refresh token.
    fn lock(&self) -> BoxFuture<'_, Result<StoreGuard, StoreError>>;
}
```

The methods return boxed futures, not `async fn`, so the client can hold a
`Box<dyn TokenStore>` and the caller can pick a store at runtime: an `async fn`
in a trait cannot be used through `dyn`. No extra crate is needed for this.

Built in:

| Store | For | How |
|---|---|---|
| `MemoryStore` | tests, short scripts | In memory; gone at exit. |
| `FileStore` (default) | CLIs, servers, cron | One JSON file, mode `0600`. Written to a temporary file in the same directory and renamed over the old one, so a crash never leaves half a file. `lock` takes an OS file lock (`std::fs::File::lock`, stable since Rust 1.89) on a sibling `.lock` file. |
| `KeychainStore` (feature `keychain`) | desktop tools | The OS credential store through the `keyring` crate: macOS Keychain, Windows Credential Manager, Linux Secret Service. Opt-in because of its platform dependencies. |

A caller with its own storage (an encrypted database table, a secrets
manager) implements the trait.

The client owns the token lifecycle so a caller cannot get it wrong:

1. Load from the store on first use.
2. Refresh shortly before the access token expires. Inside the process, one
   refresh at a time (a `tokio::sync::Mutex`): concurrent requests wait for it
   and share the result. Across processes, under the store's `lock`, re-reading
   the store first in case another process already refreshed.
3. **Save the rotated token set before using it.** If saving fails, the call
   fails: a refresh token that was spent but not saved logs the user out.
4. On a 401, refresh once and retry once.
5. When the refresh token is dead, log in again with the password if one is
   available; otherwise return `Error::LoginRequired`.

### 5. The password is never stored in plain text

`FileStore` keeps tokens only. It has no field for a password and never will.
An unattended re-login gets the password from a `PasswordSource`:

- `KeychainPassword` (feature `keychain`): read from the OS credential store.
- A closure the caller supplies (an environment variable, their own secrets
  manager).

With no `PasswordSource`, a dead refresh token is `Error::LoginRequired`.
Passwords and tokens are held in `secrecy::SecretString` in memory, so they
never appear in `Debug` output or logs.

### 6. Pacing and retries

Defaults: at least 500 ms between requests from one client, and one retry on
429 that honours `Retry-After` (a fixed wait when the header is absent). A
second 429 is `Error::RateLimited { retry_after }`. Both are configurable on
the builder. A login is attempted at most once per call, and a rejected
password (401/403 from Auth0) is never retried.

### 7. Every write is verified by reading it back

The gateway's success answer is not evidence. Each Stack and schedule write
is followed by a read, and the result is compared with what was sent; a
mismatch is `Error::NotReflected { expected, found }`. Counters such as
`numClasses` are never used as evidence. Errors the gateway encodes as union
members (`CannotScheduleClassError`, `ScheduledClassDoesNotExistError`) are
decoded and returned as errors, never treated as success.

### 8. Strict on what we rely on; unexpected shapes are logged

- Response types require only what spinstack relies on: ids, the lists it
  reports or writes back whole. A missing one is `Error::Decode` naming the
  field's path (`workouts[3].ride.id`, via `serde_path_to_error`).
- Everything else is `Option`, and public response types are
  `#[non_exhaustive]`, so Peloton adding a field is not a breaking change.
- Each response type keeps the fields it does not know in an `extra` map. The
  client logs their **names** through `tracing` at `debug`, once per type per
  process. Values are never logged: they can be personal data.
- A raw method (`get_json`, `graphql_raw`) returns `serde_json::Value`, so a
  caller is not blocked when the types fall behind Peloton.
- `tracing` is a plain dependency: it costs nothing unless the caller installs
  a subscriber.

### 9. Required configuration; no defaults that impersonate Peloton

The crate contains no Peloton client id, no `Auth0-Client` header value and no
default browser User-Agent. The builder requires the client id and a User-Agent
from the caller and fails to build without them:

```rust
let client = Client::builder()
    .client_id(client_id)          // required
    .user_agent(user_agent)        // required
    .token_store(FileStore::new(path))
    .password(KeychainPassword::new("spinstack", username))
    .build()?;
```

Hosts (`api.onepeloton.com`, `auth.onepeloton.com`, the gateway) are defaults
with overrides, so tests point the client at a mock server.

## Consequences

- **MSRV rises to 1.89**, for `std::fs::File::lock`, instead of adding a file
  locking crate.
- Direct dependencies this ADR admits, each to be added to the table in
  `docs/practices.md` when its code lands: `reqwest`, `tokio` (sync primitives
  and timers), `serde`, `serde_json`, `serde_path_to_error`, `thiserror`,
  `secrecy`, `tracing`, `url`, `base64`, `sha2` and `rand` (PKCE), `jiff`
  (timestamps); optional `keyring`; dev-only `wiremock`.
- One `Error` type, `#[non_exhaustive]`, with variants a caller can act on:
  `LoginRequired`, `LoginRejected`, `RateLimited`, `NotFound`, `NotReflected`,
  `Decode`, `Store`, `Upstream`. No response bodies in any message.
- The login flow is the most fragile part and is tested against a scripted
  mock of each Auth0 step, including both answers Auth0 gives to the
  credential post (a redirect, or an HTML form to submit).
- A second process sharing a `FileStore` is safe; a second machine sharing one
  is not supported.
