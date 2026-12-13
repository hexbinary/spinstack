# Releasing

Nothing reaches crates.io by accident: `Cargo.toml` says `publish = false`,
and the release workflow only runs when started by hand.

## Before the first release (once)

1. **Decide to publish.** The repository is already public; publishing
   makes the crate installable with `cargo add spinstack` and documented on
   docs.rs. The name is checked at publish time.
2. **Read the README as a stranger would**, on GitHub and as the crate
   docs (`cargo doc --open --all-features`).
3. **Publish 0.1.0 by hand.** crates.io trusted publishing can only be set
   up for a crate that already exists, so the first upload uses a token:
   - create a crates.io API token scoped to publishing `spinstack`;
   - remove `publish = false` from `Cargo.toml`, commit;
   - `cargo publish --dry-run`, then `cargo publish`;
   - delete the token.
4. **Turn on trusted publishing** at crates.io, crate settings → Trusted
   Publishing: repository `hexbinary/spinstack`, workflow `release.yml`,
   environment `release`.
5. **Create the `release` environment** in the GitHub repository settings,
   with yourself as a required reviewer, so every publish waits for your
   approval.

## Every release after that

1. Move the `[Unreleased]` entries in `CHANGELOG.md` under a new version
   heading with the date, and bump `version` in `Cargo.toml` per semver:
   before 1.0, a breaking change bumps the minor version (0.1 → 0.2).
2. `make check` green, CI green on `main`.
3. Actions → Release → Run workflow. release-plz checks the public API
   against the last published version (`cargo-semver-checks`), publishes
   through trusted publishing (no stored token), and creates the tag and the
   GitHub release.

## What the crate contains

`include` in `Cargo.toml`: the library sources, README, changelog and
licences. Tests, fixtures, examples and tooling stay in the repository.
`cargo package --list --allow-dirty` shows the exact contents.
