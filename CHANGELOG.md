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
- Password login keeps Auth0's cookies itself, sent only to Auth0's
  origin, instead of using reqwest's `cookies` feature: 12 fewer crates.
