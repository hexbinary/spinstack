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
