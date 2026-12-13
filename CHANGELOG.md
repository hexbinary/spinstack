# Changelog

All notable changes are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the crate
follows [Semantic Versioning](https://semver.org/).

## [Unreleased]

- Project scaffold: lints, tests, CI, dependency policy.
- `Error` and `StoreError`: actionable variants, no response bodies or
  secrets in messages.
- Id types `RideId`, `WorkoutId`, `UserId`, validated on parse, and
  `ClassToken`, the gateway's base64 class id.
- `TokenSet` with secrets wrapped by `secrecy`.
- `TokenStore` trait with `MemoryStore` and `FileStore` (owner-only file,
  atomic writes, cross-process lock).
- MSRV 1.89 (ADR-0001).
- Login (`auth` module): `Authenticator` with unattended password login,
  browser-assisted login (PKCE, state checked), and token refresh that
  keeps the old refresh token when Peloton sends none. `AuthConfig`
  requires the client id and User-Agent from the caller; Peloton's other
  login settings are overridable defaults.
- Errors for the login: `LoginFlowChanged` names the step that broke,
  `InvalidCallback` says what is wrong with a browser callback, `Http`
  never carries the request URL.
- Re-exports `SecretString`, `ExposeSecret`, `Timestamp` and `Url`.
- `Client`: the API client. Loads tokens from its store on first use,
  refreshes them before expiry (one refresh at a time, under the store's
  lock, re-reading the store in case another process already did), saves
  them before use, renews once on a 401, and logs in again through an
  optional `PasswordSource` when the refresh token is refused. Paces
  requests (500 ms) and retries a 429 once. `Client::builder` takes the
  `AuthConfig`, so the client id and User-Agent cannot be left out.
- `Client::get_json` for any API path, confined to the API host;
  `Client::me` and `Client::user_id` (cached) as the first typed reads.
  Fields the types do not model are kept in `extra` and their names
  logged at `debug`.
- Errors `InvalidRequest` and `PasswordUnavailable`.
- `Client::workouts` (a page, newest first) and `Client::workout`, with
  each workout's class (`Ride`) and `Instructor` embedded. Times are
  `Timestamp`s; only ids are required.
- `Client::performance_graph`: a workout's metrics sampled every
  `every_n` seconds, with totals, averages, the class's segments and its
  target ranges. Samples are `Option<f64>`, so gaps stay gaps.
- Class library (`classes` module): `Client::classes` searches with a
  `ClassQuery` (discipline, length, instructor, class type, bookmarked,
  sort, page); `Client::class_details` adds class types, the instructor's
  cadence and resistance cues and the targets; `Client::instructors` and
  `Client::class_filters`. `Ride` and `Instructor` move here from
  `workouts`.
- `Ride::class_token`: Peloton's own join token when it parses and names
  the class, otherwise one built from the id.
- The Stack (`stack` module): `Client::stack`, `add_to_stack`,
  `clear_stack` and `set_stack` (empties the Stack, then adds each class:
  the gateway ignores a `modifyStack` list of more than one class), each
  write read back; a write the Stack does not show is
  `Error::NotReflected`.
- Bookmarks: `Client::add_favorite` and `remove_favorite`, read back
  through the class's `is_favorite`.
- `Client::remove_from_stack` (keeps the rest in order),
  `Stack::contains`, and `Client::stacked_classes` (the Stack with each
  class's details).
- `Client::schedule_entries` lists every kind of calendar entry
  (`ScheduleEntry`); `Client::scheduled_class` finds one by id with the
  gateway's `scheduledClass` query, in one request.
- `ClassSort::Trending`; `ClassPage` types the library's browse
  categories, class types and disciplines.
- `Client::overview` (streaks, personal records, workout and
  achievement counts) and `Client::achievements` (by category).
- `Client::browse_categories` and `Client::library_metadata` (every class
  type, instructor past and present, equipment, difficulty level, locale
  and device name, with display names).
- `Client::reschedule`: moves a scheduled class (Peloton issues a new
  entry id), read back at the new time with the old entry gone. Its
  mutation was read from the gateway's validation errors
  (`examples/probe.rs`), not copied from another client.
- `KeychainStore` and `KeychainPassword` (feature `keychain-macos`,
  ADR-0002 §3): tokens and the password in the macOS Keychain, tied to
  the program that saved them. The lock and cooldown are files in a
  directory the caller names; neither holds a secret. Keychain errors
  carry only their code (`KeychainError`). Adds no crate.
- `EncryptedFileStore` and `EncryptionKey` (feature `encrypted-file`,
  ADR-0002 §4): the token file encrypted with AES-256-GCM under a key the
  caller supplies, a fresh nonce on every save; a wrong key or a changed
  file is `StoreError::Corrupt`. Adds no crate to the build.
- Login cooldown (ADR-0002 §5): after an unattended login fails, the
  client returns `Error::LoginCoolingDown { until }` instead of trying
  again for an hour (`ClientBuilder::login_cooldown`; zero turns it off).
  `TokenStore` gains `failed_login` and `set_failed_login`, with defaults
  that keep nothing; `FileStore` keeps the time in `<name>.login`,
  `MemoryStore` in memory.
- `Client::requests_made`: API and gateway requests sent, retries
  included.
- `docs/gateway.md`: the gateway's behaviour as observed on a real
  account, with dates.
- The schedule (`schedule` module): `Client::schedule`, `schedule_class`
  and `unschedule`, read back the same way; refusals the gateway encodes
  as error types (`CannotScheduleClassError`,
  `ScheduledClassDoesNotExistError`) are `Error::Refused`.
- `Client::graphql_raw` for gateway operations spinstack has no method
  for; `ClientBuilder::gateway`. Errors `Refused` and `GraphQl` (codes
  only, never messages). `ClassToken` implements serde.
- A 400 from the gateway is read as a GraphQL answer: a document it
  rejects is `Error::GraphQl` with its codes (and `graphql_raw` returns
  the errors), not a bare `Upstream { status: 400 }`. A 400 from the REST
  API is unchanged.
- Example `writes`: a live round trip through the Stack and the schedule
  that restores both, behind an explicit flag.
- `Unmodelled`: the type of every `extra` field. Its `Debug` lists field
  names only, because Peloton's responses carry personal data and even
  third-party tokens (`/api/me` includes a `facebook_access_token`).
- Examples: `login` (live login check), `shape` (prints a response's
  field names and types, never its values) and `typed` (runs every typed
  read on the latest workout).
- Password login keeps Auth0's cookies itself, sent only to Auth0's
  origin, instead of using reqwest's `cookies` feature: 12 fewer crates.
