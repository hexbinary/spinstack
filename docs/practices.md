# How this project is set up, and why

Each choice below comes from what widely used, well-maintained crates do,
surveyed in December 2026: tokio, axum, reqwest, rustls, serde, jiff
(BurntSushi) and octocrab (the GitHub API client), plus async-stripe for
API-client conventions. Where they disagree, the reason for the pick is given.

## Language and toolchain

| Choice | Practice |
|---|---|
| Edition 2024 | rustls and jiff are on 2024; reqwest and octocrab are still on 2018/2021 only because they predate it. New crates start on the latest. |
| `rust-version = "1.89"` | The MSRV. Started at 1.85 (the first release with edition 2024, and what axum, reqwest, octocrab and jiff declare); raised to 1.89 for `std::fs::File::lock` rather than add a crate (ADR-0001). Raising it is a minor-version change, noted in the changelog. |
| `rust-toolchain.toml` = stable | Everyone developing gets the same channel and components. It is not the MSRV; the MSRV job overrides it with `RUSTUP_TOOLCHAIN`. |
| `Cargo.lock` committed | Cargo's guidance since 2023, for libraries too: CI runs `--locked`, so a build is reproducible. Users of the crate are unaffected; the lockfile is not published. |
| `MIT OR Apache-2.0` | The Rust ecosystem's convention (reqwest, serde, octocrab, tokio's family). Apache-2.0 adds a patent grant; MIT keeps it simple. |

## Formatting

Default `rustfmt`, no `rustfmt.toml`. tokio, axum, reqwest and serde use the
defaults; rustls and jiff tune widths, which saves nothing for a newcomer and
makes contributions harder. `cargo fmt --check` in CI.

## Lints

All lints live in `[lints]` in `Cargo.toml` (the modern place; no
`#![deny(...)]` attributes scattered through source). CI runs clippy with
`-D warnings`, so a warning is a failure there and only a nudge locally.

- **rustc:** `unsafe_code = "forbid"` (axum does the same; an HTTP client has no
  reason for unsafe code), `missing_docs`, `missing_debug_implementations`,
  `unreachable_pub` (axum, rustls), `rust_2018_idioms`, `unused_qualifications`.
- **clippy:** the `pedantic` group on, as a teacher: it explains idiomatic Rust
  with every warning. Lints in it that become noise get an `allow` with a
  reason, as axum and rustls do. Allowed so far: `module_name_repetitions`.
- **restriction picks:** `unwrap_used`, `expect_used`, `panic`, `todo`,
  `unimplemented`, `dbg_macro`, `print_stdout`/`print_stderr`. A library must
  return errors, never panic or print. `clippy.toml` allows them in tests.

## Docs

- Every public item is documented (`missing_docs`). Examples in docs are
  doctests, so they compile and run in CI.
- `cargo doc` with `RUSTDOCFLAGS=-D warnings` in CI catches broken intra-doc
  links (axum, reqwest).
- `[package.metadata.docs.rs] all-features = true` so docs.rs shows everything.

## Tests

- **Runner:** `cargo-nextest` (tokio, reqwest): faster, isolates each test,
  clearer output, a timeout for hung tests (`.config/nextest.toml`). Nextest
  does not run doctests, so `cargo test --doc` runs alongside it.
- **Layout:** unit tests next to the code (`#[cfg(test)] mod tests`);
  integration tests in `tests/` use only the public API, as a user would.
- **HTTP:** tests never reach Peloton. Requests and responses are tested
  against recorded fixtures through a mock server (`wiremock`, as octocrab
  does) or, for pure request-building code, with no server at all.
- **Fixtures are synthetic.** They have the shape of real responses with
  invented values: no real user ids, names, timestamps or GPS. Never paste a
  captured response from a real account.
- **Live checks** against a real account are opt-in, never in CI, and every
  write they make is undone.

## Dependencies

A dependency is code we ship to every user and trust with their Peloton
token. The bar is high.

**Policy**
1. A crate is added only when writing it ourselves would be worse: protocol
   correctness (TLS, HTTP, JSON), security-sensitive code, or a large,
   well-tested surface. Not for a few lines of convenience.
2. Each direct dependency is listed below with why it is here.
3. Prefer crates that are widely used, actively maintained, permissively
   licensed, and light on their own dependencies. Turn off default features
   and enable only what is used (`default-features = false`).
4. Optional integrations sit behind Cargo features, so a user who does not
   want them does not compile them.
5. `cargo-deny` enforces it in CI: allowed licenses, RustSec advisories,
   crates.io only (no git or unknown registries), no wildcard versions,
   duplicate versions flagged.
6. Dependabot proposes updates weekly, grouped, after a 7-day cooldown, so a
   compromised release has time to be caught before it is proposed.

**Direct dependencies**

| Crate | Why | Features |
|---|---|---|
| `thiserror` | Derives `std::error::Error` and `Display` for our error enums; compiles away, nothing at runtime. | default |
| `serde` | (De)serialization framework every JSON crate builds on. | `derive` |
| `serde_json` | JSON: Peloton's responses, the class token payload, the token file. | default |
| `secrecy` | Wraps tokens and passwords so `Debug` prints `[REDACTED]` and memory is wiped on drop (ADR-0001 §5). | default |
| `zeroize` | Wipes the serialized token buffers the token file is read from and written with. Already in the tree via `secrecy`. | default |
| `base64` | The gateway's class tokens; PKCE values (base64url). | default |
| `jiff` | Timestamps: token expiry, workout and schedule times. Chosen over `chrono` as octocrab did: correct time zone handling, actively developed. | `std`, `serde` only (no time zone database: the library deals in instants; the CLI adds the OS's database for `--at`) |
| `tokio` | Async mutex (one refresh at a time), the blocking pool for file I/O, and timers for pacing and the 429 wait. reqwest needs tokio anyway. | `sync`, `rt`, `time` |
| `reqwest` | HTTP (ADR-0001 §1). Default features off: no HTTP/2, no charset sniffing, no system proxy lookup. | `rustls` (TLS with the OS's trusted certificates), `json`, `form` (refresh, the login's hidden form). Not `cookies`: ADR-0001 listed it, but the login only needs Auth0's cookies carried back to Auth0, which `auth/cookies.rs` does in about 60 lines; the feature cost 12 crates (`cookie_store`, `publicsuffix`, `time` and their dependencies). |
| `url` | Building and reading URLs: the authorize URL, redirects, the browser callback. Already in the tree via reqwest. | default |
| `sha2` | SHA-256 for the PKCE challenge. From RustCrypto, the standard pure-Rust implementation. | default |
| `getrandom` | Random PKCE verifier, `state` and `nonce` from the OS. Used instead of `rand`, which ADR-0001 listed: we only need random bytes, and `getrandom` is what `rand` itself uses underneath, without the rest. | default |
| `tracing` | Logs the names of fields the response types do not model, and the client's renewals and retries, at `debug` (ADR-0001 §8). Already in the tree via reqwest, so it adds no crate; costs nothing unless the application installs a subscriber. | `std` only (no `attributes`, which would add a proc-macro crate) |
| `security-framework` (optional, `keychain-macos`, macOS only) | The macOS Keychain for `KeychainStore` and `KeychainPassword` (ADR-0002 §3), through its safe password API. Measured against the `keyring` crate (+3 crates on macOS): already built for reqwest's certificate checks, so it adds none. | none beyond what reqwest enables |
| `aws-lc-rs` (optional, `encrypted-file`) | AES-256-GCM for `EncryptedFileStore` (ADR-0002 §4). Measured against RustCrypto's `chacha20poly1305` (+9 crates) and `aes-gcm` (+12): `aws-lc-rs` adds none, since rustls already builds it for TLS, and it is AWS's audited library. If reqwest ever stops using it, this feature would bring it in alone. | `aws-lc-sys` only |
| `serde_path_to_error` | Decode errors name the failing field's path, never its value (ADR-0001 §8). | default |

**The command line's direct dependencies** (`cli/`, ADR-0003; the library
takes none of them)

| Crate | Why | Features |
|---|---|---|
| `clap` | Arguments, subcommands and help from one definition, which the `schema` command is generated from too (ADR-0003 §5). Measured: +7 crates with these features, +12 with its defaults (colour, terminal width). `bpaf` (+6) cannot describe its own commands as fully; `lexopt` (+1) would mean writing help and schema by hand. | `std`, `derive`, `help`, `usage`, `error-context`, `suggestions`, `env`; no colour, no wrapping |
| `rpassword` | Reads the password at `auth login` without echoing it. +2 crates. | default |
| `sha2` | Cache file names: a hash of the account and the request, so names reveal neither. Already in the tree (the library's PKCE). | default |
| `jiff` | As in the library, plus local times for `--at`: the system zone and the OS's zone database. No crate added on macOS or Linux (on Windows `tz-system` adds `windows-link`, and named zones need a bundled database not enabled here). | `std`, `serde`, `tz-system`, `tzdb-zoneinfo` |
| `serde`, `serde_json`, `tokio`, `zeroize` | As in the library, already in the tree. | as the library |

The settings file is JSON, not TOML as ADR-0003 expected: a TOML reader
would add 6 crates for one small file the CLI writes itself.

The CLI's tree is 117 crates: the library's 107 with every feature, plus
10 (clap's 7, rpassword's 2, and the CLI itself).

What the tree costs (December 2026, 107 crates in a normal build):

- **TLS.** reqwest with rustls brings `aws-lc-rs` (the cryptography under
  rustls, built from C with the `cc` crate; no cmake needed) and checks
  certificates against the OS's trust store. This is why `deny.toml` allows
  ISC, BSD-3-Clause, MIT-0 and CDLA-Permissive-2.0. Measured alternative:
  `ring` in place of `aws-lc-rs` saves 4 crates, but it means pinning
  rustls ourselves, and most applications already have `aws-lc-rs` from
  reqwest's defaults, so for them `ring` would add crates instead. Kept
  reqwest's default.
- **Unicode domain names.** About 20 crates (ICU4X) come from `url`'s
  `idna`, which reqwest needs anyway. Only the final application can turn
  this off (see the README); a library that did so would force it on every
  crate in the application.
- **HTTP.** hyper, `http`, tower and tokio: the client itself.

Dev-only (tests; never shipped to users): `tokio` (`macros`, `time`) for
`#[tokio::test]` and timeouts; `tempfile` for throwaway directories in the
token-file tests; `wiremock` for the mock Auth0 server in the login tests
(as octocrab does). The CLI's tests use the same three, and run the
built binary against a mock Peloton.

### The HTTP question

Speaking HTTPS correctly (TLS, HTTP/1.1, connection reuse, redirects, cookies,
timeouts) is exactly the kind of code we should not write ourselves, so some
HTTP crate is unavoidable. What is a choice is how tightly spinstack is bound
to it. Options, as the surveyed crates do it:

- **reqwest** (async-stripe, async-openai, octocrab optionally). The de facto
  async client, maintained by hyper's author. Pulls in hyper, tokio and a TLS
  stack; with `default-features = false` and `rustls` the tree is moderate.
- **hyper directly** (octocrab's default). Lower level; more code on our side
  for redirects, cookies and timeouts, which the Auth0 login needs.
- **ureq.** Small, blocking. Easy to reason about, but async users would have
  to wrap it.
- **Bring your own client (sans-IO).** spinstack builds `http::Request`s and
  parses `http::Response`s; the caller sends them with whatever client they
  already use. The core then depends on `http`, `serde` and `serde_json` only,
  and is runtime-agnostic.

**Decided (ADR-0001): reqwest, directly**, async, with `rustls`. The sans-IO
design was considered and set aside: more design weight, and the login
(redirects, a CSRF cookie) fits it badly. HTTP stays behind one internal
module, so tests run against a mock server and the transport can be separated
later if a user needs it.

## CI (`.github/workflows/ci.yml`)

| Job | What | Seen in |
|---|---|---|
| fmt | `cargo fmt --check` | all |
| clippy | all targets, all features, `-D warnings`; Linux and macOS | axum, tokio |
| test | nextest, then doctests; Linux and macOS | tokio, reqwest |
| docs | `cargo doc`, warnings are errors | axum, reqwest |
| features | `cargo hack --each-feature`: every feature builds alone | tokio, axum, reqwest |
| msrv | `cargo check` on the declared `rust-version` | reqwest, axum |
| deny | `cargo-deny`: licenses, advisories, bans, sources | axum, tokio, rustls |

Hardening, following axum: actions pinned to a commit SHA with the tag in a
comment, `permissions: contents: read`, `persist-credentials: false`, and
in-progress runs cancelled when a newer commit lands.

Every job runs on Linux. clippy and test run on macOS as well, because
code under `cfg(target_os = "macos")` (the Keychain store, remembering the
password, `~/Library` paths) is never compiled on Linux. The Keychain
tests stay ignored in CI: they need a login session (`make
keychain-test`). Windows is not supported yet, so it is not in CI.

`make check` runs the same steps locally (minus msrv and features), and
`make linux-check` runs them on Linux in a container (`docs/linux.md`).

## Releases (ADR-0004, ADR-0005)

- **GitHub releases and crates.io.** One version for the library and the
  CLI (`[workspace.package]`), one tag `vX.Y.Z`. Steps:
  `docs/releasing.md`.
- **A tag makes a draft.** `.github/workflows/release.yml` reruns CI on
  the tagged commit, checks the version and changelog, builds the CLI for
  macOS (arm64, x86_64) and static Linux (x86_64, arm64, musl), packages
  the library, and drafts the release; the maintainer publishes it.
- **Verifiable downloads:** `SHA256SUMS`, and a GitHub artifact
  attestation for every file (`gh attestation verify`), the SLSA build
  provenance that GitHub's own `attest-build-provenance` action makes.
- **Written by hand, not generated.** cargo-dist would rewrite the
  workflow and undo the hardening above (pinned actions, least
  privilege); the workflow uses GitHub's own actions plus the toolchain
  action CI already uses. release-plz was dropped in ADR-0004.
- **Publishing the draft publishes the crates.** `publish.yml` runs
  `cargo publish` for the library, then the CLI, from the tag, with
  crates.io trusted publishing (`rust-lang/crates-io-auth-action`, pinned):
  no crates.io token is stored. The CLI requires exactly its own version of
  the library (`=X.Y.Z`), which the release workflow checks.

## API conventions for an HTTP client crate

From reqwest, octocrab and async-stripe, and applied throughout.

- **Errors:** one public `Error` type built with `thiserror` (async-stripe;
  octocrab uses `snafu`), `#[non_exhaustive]`, with variants a caller can act
  on (auth, rate limited with retry-after, not found, write not reflected,
  upstream). No response bodies in error messages: they can hold personal data.
- **Secrets:** tokens and passwords wrapped with `secrecy` (octocrab,
  async-stripe), so they never print in `Debug` or logs.
- **Time:** `jiff` (octocrab moved to it) for timestamps and time zones.
- **Logging:** `tracing`, always on (reqwest brings it anyway) and silent
  unless the application installs a subscriber. Never a body, a token or a
  value: field names, renewals and retries only.
- **Types:** newtypes for ids, validated when parsed; `#[non_exhaustive]` on
  public structs and enums that mirror Peloton's responses, so new upstream
  fields are not breaking changes for us.
- **Builders** for clients with options (base URL, timeouts, user agent).
