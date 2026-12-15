# spinstack: project instructions

An unofficial, open-source Rust client for the Peloton API, meant for public
GitHub and crates.io. Read `README.md`, then `docs/practices.md`.

## Rules
- **No Peloton client credentials in the repo.** Not the Auth0 client id, not
  the `Auth0-Client` header value, not any token. The caller supplies them.
- **Neutral naming.** The crate is `spinstack`. "Peloton" appears only to say
  what the crate talks to, with the not-affiliated notice. No logos.
- **Own data only.** Nothing that downloads or streams class content, nothing
  that reads another member's data.
- **Fixtures are synthetic.** Never commit a captured response from a real
  account, a HAR file, a real user id, name, timestamp or location.
- **Tests never reach Peloton.** Live checks are opt-in, never in CI, and undo
  every write.
- **Clean-room.** Write from Peloton's observable behaviour and our own notes.
  Do not copy code from other Peloton clients; if one informs a decision,
  credit it in the commit or doc.
- **Dependencies follow the policy in `docs/practices.md`.** A new crate gets a
  row in its table with the reason, and passes `cargo deny check`.
- Decisions go in `docs/adr/` as numbered ADRs; never edit an accepted one.

## Layout
- A two-crate workspace: the library at the root (`spinstack`), the
  agent-facing CLI in `cli/` (`spinstack-cli`, binary `spinstack`, ADR-0003).
  The library takes no CLI dependencies.
- One version for both, in `[workspace.package]`; the CLI pins the library
  with `=X.Y.Z`.

## Working here
- `make check` must pass before a commit: fmt, clippy (`-D warnings`), nextest
  and doctests, `cargo doc`, `cargo deny`. Nothing merges red.
- Commit by hand with clear messages; no autocommit.
- A changed CLI flag, field or exit code changes `cli/tests/schema.json`:
  regenerate with `UPDATE_SCHEMA=1 cargo nextest run -p spinstack-cli schema`
  and treat the diff as a promise to agents (breaking before 1.0 = minor bump).
- Keychain tests are `#[ignore]`d and need a desktop session (`make
  keychain-test`; over ssh the Keychain answers -25308). Linux behaviour is
  checked in a container with `make linux-check`.
- Releases follow `docs/releasing.md`: tag `vX.Y.Z` makes a draft; publishing
  it also publishes both crates to crates.io, which cannot be undone. Only on
  the user's say-so.
