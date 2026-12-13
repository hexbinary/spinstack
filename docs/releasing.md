# Releasing

Nothing reaches crates.io by accident: both crates say `publish = false`
(`Cargo.toml` for the library `spinstack`, `cli/Cargo.toml` for
`spinstack-cli`), and the release workflow only runs when started by hand.
Until a release, the CLI installs from GitHub with
`cargo install --locked --git https://github.com/hexbinary/spinstack spinstack-cli`.

## Before the first release (once)

1. **Decide to publish, and which crates.** The repository is already
   public; publishing makes the library installable with `cargo add
   spinstack` and documented on docs.rs, and the CLI with `cargo install
   spinstack-cli`. The library can go first and the CLI later. Names are
   checked at publish time.
2. **Read the README as a stranger would**, on GitHub and as the crate
   docs (`cargo doc --open --all-features`).
3. **Publish 0.1.0 by hand.** crates.io trusted publishing can only be set
   up for a crate that already exists, so the first upload uses a token:
   - create a crates.io API token scoped to publishing `spinstack`;
   - remove `publish = false` from `Cargo.toml`, commit;
   - `cargo publish -p spinstack --dry-run`, then `cargo publish -p spinstack`;
   - delete the token.

   For the CLI, after the library is on crates.io: its dependency on the
   library is a path only, which crates.io refuses, so give it a version
   too (`spinstack = { path = "..", version = "0.1.0", ... }`). Then remove
   `publish = false` from `cli/Cargo.toml` and publish it the same way with
   `-p spinstack-cli`, using a token scoped to that crate.
4. **Turn on trusted publishing** at crates.io for each published crate,
   crate settings → Trusted Publishing: repository `hexbinary/spinstack`,
   workflow `release.yml`, environment `release`.
5. **Create the `release` environment** in the GitHub repository settings,
   with yourself as a required reviewer, so every publish waits for your
   approval.

## Every release after that

1. Move the `[Unreleased]` entries in `CHANGELOG.md` under a new version
   heading with the date, and bump `version` per semver in `Cargo.toml`,
   and in `cli/Cargo.toml` (its own version, and the library version it
   requires) if the CLI changed: before 1.0, a breaking change bumps the
   minor version (0.1 → 0.2). release-plz publishes the library before the
   CLI that depends on it.
2. `make check` green, CI green on `main`.
3. Actions → Release → Run workflow. release-plz checks the public API
   against the last published version (`cargo-semver-checks`), publishes
   through trusted publishing (no stored token), and creates the tag and the
   GitHub release.

## What the crates contain

`include` in `Cargo.toml`: the library sources, README, changelog and
licences. Tests, fixtures, examples and tooling stay in the repository.
The CLI has no `include` yet; add one (sources, README, licences) before
its first publish. `cargo package -p <crate> --list --allow-dirty` shows
the exact contents.
