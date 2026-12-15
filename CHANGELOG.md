# Changelog

All notable changes are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the crate
follows [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.2.0] - 2026-12-14

### Unattended re-login without the Keychain (ADR-0006)

- Library: `EncryptedPassword` (feature `encrypted-file`), a password
  sealed in a file under an `EncryptionKey`, usable as a
  `PasswordSource`. Sealed as a different format from the token file,
  so neither can be read as the other; the username is sealed with it
  and checked on load.
- CLI: `auth login --remember` keeps the password for the encrypted
  store, in `password.enc` beside the tokens, only once Peloton accepted
  it. Every command then logs in again by itself when the refresh token
  dies, within the 1-hour cooldown. `auth logout` removes it; a later
  login without `--remember` removes it.
- CLI: over ssh (`SSH_CONNECTION` set) the default store is now the
  encrypted file on macOS too, since the login Keychain is locked there.
  An existing login keeps the store it chose.

## [0.1.1] - 2026-12-14

### Releases

- Both crates are published to crates.io, `spinstack` and `spinstack-cli`
  (ADR-0005): `spinstack = "0.1"`, `cargo install --locked spinstack-cli`.
  Publishing a GitHub release publishes them, by trusted publishing.
- The CLI requires exactly its own version of the library.

## [0.1.0] - 2026-12-13

The first release. Every method and every command below was run against a
real account in December 2026.

### The command line (`spinstack-cli`, binary `spinstack`)

Everything ADR-0003 decides, on macOS and Linux. Not part of the
library: a separate workspace member, so library users pull in none of
its dependencies. Installable from GitHub with `cargo install --git`.

- `auth login`, `auth status`, `auth logout`. A human logs in once; the
  password is read from the terminal without echo or with
  `--password-stdin`, never from an argument or the environment. On
  macOS the tokens and the password are kept in the Keychain, for
  unattended re-login; `--store encrypted` keeps the tokens in an
  encrypted file (its key in a separate owner-only file) and no password.
  Tokens that can no longer be read do not block a new login, which
  replaces them. A login to another account or store removes what the
  previous one kept (tokens, Keychain password, the other account's
  cache) and reports anything it could not remove. A mistyped `auth
  login` command line never echoes its values, in case one is the
  password.
- Every read: `me`, `overview`, `achievements`, `workouts list|get|graph`,
  `classes search|get|filters|categories`, `instructors list`, `library`,
  `stack show`, `schedule list|get`. Class search takes an instructor by
  name; `workouts graph` leaves out per-sample series unless `--samples`.
- Output is compact JSON when piped and a table at a terminal, or NDJSON.
  Each command prints a short default set of fields; `--fields a,b.c`
  picks others (an unknown name is an error listing the valid ones),
  `--fields all` prints everything. Lists default to 10 items and carry
  `next`, the flags for the following page.
- `spinstack schema`: every command, flag, default field and exit code as
  one JSON document, generated from the parser's own definition.
- A local cache, per account, owner-only, never holding a token or
  password: library metadata, instructors, filters and categories for 24
  hours; class searches and details for 1 hour; profile, overview,
  achievements and the workouts list for 5 minutes; finished workouts and
  their graphs until evicted (64 MiB cap). The Stack and the schedule are
  never cached. Results from the cache carry `cached_at`; `--fresh` skips
  it; `cache status` and `cache clear`; `auth logout` removes the
  account's cache.
- Every write: `bookmarks add|remove`, `stack add|remove|set|clear`,
  `schedule add|move|remove`. Allowed by default and unmistakable: each
  write's `--help` opens with `WRITES TO YOUR PELOTON ACCOUNT`, command
  lists mark it `[writes]`, `schema` gives it `"writes": true` with what
  it changes and how to undo it, and its output is a `"write"` object
  (`performed`, `before`, `after`, `verified`, `undo`) that no read
  prints. `--dry-run` on every write; `stack set` and `stack clear` need
  `--yes`; `stack set --from` restores a saved `stack show`. `--at` takes
  a local time with `--tz`, or an offset, and must be in the future.
- `--read-only` (or `"read_only": true` in the settings) refuses every
  write with exit 7, before any request. Every write, refused or not, is
  recorded in an owner-only audit log (`audit.jsonl` in the state
  directory): time, action, ids, outcome. Input errors are checked after
  the read-only check, so they are logged too.
- A write whose request was sent but whose result could not be read back
  (network, upstream, rate limit, decode) fails with `"write_state":
  "unknown"` in the error and the audit log, and a hint to read the state
  again rather than repeat the write.
- Every failure is one JSON object on stderr with a fixed exit code and,
  where there is one, the next step.
- Linux, tokens only (ADR-0003): the encrypted file is the default store,
  in `$XDG_STATE_HOME/spinstack` (`~/.local/state` if unset), settings in
  `$XDG_CONFIG_HOME`, the cache in `$XDG_CACHE_HOME`; base directories it
  has to create are made `0700`, as the XDG spec asks. `--store keychain`
  is refused before the password is read. Settings naming a Keychain (from
  a Mac) mean not logged in on this machine (exit 3), not an input error,
  and `auth logout` still works with them.
- The cache's top directory is owner-only too, not only each account's
  directory in it, so other users of the machine cannot list accounts.

### Logging in

- `Authenticator`: unattended password login (Auth0's flow, driven
  without a browser), browser-assisted login for accounts with 2FA (PKCE,
  state checked), and token refresh that keeps the old refresh token when
  Peloton sends none. `AuthConfig` requires the client id and User-Agent
  from the caller; no Peloton credentials ship in the crate.
- The password login keeps Auth0's cookies itself, sent only to Auth0's
  origin, rather than through reqwest's `cookies` feature (12 fewer
  crates).

### The client

- `Client` owns the token lifecycle: loads tokens on first use, refreshes
  before expiry (one refresh at a time, under the store's lock, re-reading
  the store in case another process already did), saves new tokens before
  using them, renews once after a 401, and logs in again through an
  optional `PasswordSource`. Paces requests (500 ms) and retries a 429
  once. `requests_made` counts requests.
- Login cooldown (ADR-0002 §5): after an unattended login fails, no
  further attempt for an hour (`Error::LoginCoolingDown { until }`,
  `ClientBuilder::login_cooldown`), remembered across runs by the store.

### Reads

- Account: `me`, `user_id`, `overview` (streaks, personal records,
  counts), `achievements`.
- Workouts: `workouts` (a page, each with its class and instructor),
  `workout`, `performance_graph` (metrics over time, summaries,
  segments, targets; samples are `Option<f64>` so gaps stay gaps).
- Class library: `classes` (`ClassQuery`: discipline, length,
  instructor, class type, bookmarked, sort including `Trending`, page),
  `class_details` (class types, cues, targets), `instructors`,
  `class_filters`, `browse_categories`, `library_metadata`.
- Raw access for anything not typed: `get_json` (confined to the API
  host) and `graphql_raw`.

### Writes, each verified by reading back

- Bookmarks: `add_favorite`, `remove_favorite`.
- The Stack: `stack`, `add_to_stack`, `remove_from_stack`, `set_stack`
  (empties the Stack, then adds each class: the gateway ignores a
  `modifyStack` list of more than one class), `clear_stack`,
  `stacked_classes`.
- The schedule: `schedule`, `schedule_entries` (every kind of entry),
  `scheduled_class`, `schedule_class`, `reschedule` (Peloton issues a new
  entry id), `unschedule`.
- A write the account does not show is `Error::NotReflected`; a refusal
  the gateway encodes as an error type is `Error::Refused`; GraphQL
  errors are `Error::GraphQl` with codes only. A gateway 400 is read as
  a GraphQL answer.
- `Ride::class_token` gives the token the Stack and schedule take
  (byte-identical to Peloton's own, verified on 20 classes).

### Token stores

- `TokenStore` trait with `MemoryStore` and `FileStore` (owner-only file,
  atomic writes, cross-process lock, the cooldown in `<name>.login`).
- `EncryptedFileStore` and `EncryptionKey` (feature `encrypted-file`):
  AES-256-GCM under a caller-supplied key, a fresh nonce per save.
- `KeychainStore` and `KeychainPassword` (feature `keychain-macos`): the
  macOS Keychain.
- Not built yet: the Windows Credential Manager store ADR-0002 designs
  (`keychain-windows`); on Windows, use `EncryptedFileStore`.

### Types and errors

- The data types implement `Serialize` as well as `Deserialize`. Output
  uses the Rust field names (snake_case, e.g. `workouts`, not Peloton's
  `data`) and leaves out the unmodelled `extra` fields.
- `ScheduledItemId::new`, for an entry id from elsewhere.
- Id types `RideId`, `WorkoutId`, `UserId` (validated on parse) and
  `ClassToken`; times are `Timestamp`s.
- Response types require only what spinstack relies on; everything else
  is kept in `extra` (`Unmodelled`, whose `Debug` lists field names
  only) and the names logged at `debug`.
- `Error` and `StoreError` with variants a caller can act on; no
  response body, token or password in any message.
- Re-exports `SecretString`, `ExposeSecret`, `Timestamp` and `Url`.

### Project

- MSRV 1.89. Lints, tests against mock servers only, CI (fmt, clippy,
  tests, docs, each feature alone, MSRV, cargo-deny), Dependabot. clippy
  and the tests run on macOS as well as Linux.
- ADR-0001 (HTTP client, login, token storage, response handling),
  ADR-0002 (secrets, unattended login, agents) and ADR-0003 (the
  command line). `docs/gateway.md` records the gateway's observed
  behaviour with dates.
- Live-check examples: `login`, `typed`, `shape`, `writes`, `probe`.
- `make linux-check` and `make linux-shell`: `make check` and the CLI on
  Linux in a container, podman or docker (`docs/linux.md`).
- Releases on GitHub (ADR-0004): one version and tag for both crates; a
  `vX.Y.Z` tag drafts a release with the CLI for macOS (Apple Silicon,
  Intel) and static Linux (x86_64, arm64), the library's `.crate`,
  `SHA256SUMS` and build attestations (`docs/releasing.md`). Replaces
  release-plz.
- `docs/credentials.md`: finding the client id and User-Agent in a
  browser; `auth login` links there when either is missing.
