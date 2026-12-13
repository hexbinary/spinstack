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

## Working here
- `make check` must pass before a commit: fmt, clippy (`-D warnings`), nextest
  and doctests, `cargo doc`, `cargo deny`. Nothing merges red.
- Commit by hand with clear messages; no autocommit.
