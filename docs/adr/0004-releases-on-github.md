# ADR-0004: Releases on GitHub: versioning, binaries and the library

- **Status:** accepted (2026-12-13)
- **Date:** 2026-12-13

## Context

The library and the command line are ready for people to use, on macOS and
Linux. crates.io is not wanted yet. Installing the CLI from source needs a
Rust toolchain and several minutes of compiling 117 crates, which is too much
to ask of someone who wants a tool, or of an agent's setup script.

The release tooling in place (release-plz, set up in `docs/releasing.md`
without an ADR) assumed crates.io. Without crates.io it has nothing to
do.

## Decision

### 1. One version, one tag

The library and the CLI share one version, `[workspace.package] version`,
and are released together under one tag, `vX.Y.Z`. Two versions would let
them drift for no benefit while the CLI is the library's only user in the
repository. Semantic versioning; before 1.0, a breaking change bumps the
minor version.

For the CLI, the breaking surface is what an agent relies on: commands and
flags, the JSON output's fields, the exit codes, and `spinstack schema`.
The schema snapshot test (`cli/tests/schema.json`) shows any change to it
in review.

### 2. A tag makes a draft release

Pushing a `vX.Y.Z` tag on `main` runs `.github/workflows/release.yml`:

1. The full CI workflow, again, on the tagged commit.
2. Checks: the tag equals the workspace version, `CHANGELOG.md` has a
   `## [X.Y.Z] - date` section, and the commit is on `main`.
3. Builds and artifacts (below), checksums, and a GitHub build attestation
   for each file.
4. A **draft** release with the changelog section as its notes.

Nothing is public until the maintainer reads the draft and publishes it. A
run started by hand builds the same artifacts and keeps them on the run, to
try the workflow without releasing.

### 3. The artifacts

| Artifact | For |
|---|---|
| `spinstack-X.Y.Z-aarch64-apple-darwin.tar.gz` | macOS, Apple Silicon |
| `spinstack-X.Y.Z-x86_64-apple-darwin.tar.gz` | macOS, Intel |
| `spinstack-X.Y.Z-x86_64-unknown-linux-musl.tar.gz` | Linux x86_64, static |
| `spinstack-X.Y.Z-aarch64-unknown-linux-musl.tar.gz` | Linux arm64, static |
| `spinstack-X.Y.Z.crate` | the library, as `cargo package` makes it |
| `SHA256SUMS` | checksums of all of the above |

Each archive holds the `spinstack` binary, `cli/README.md` and the licences.
Linux builds are static (musl) so they run on any distribution. Each runner
builds its own platform, except macOS Intel, cross-compiled on Apple
Silicon. Windows is not built (not supported).

The library is used from the tag:
`spinstack = { git = "https://github.com/hexbinary/spinstack", tag = "vX.Y.Z" }`.
The `.crate` file is the exact source that tag packages, for anyone who
vendors or archives dependencies.

### 4. A workflow written here, not generated

cargo-dist would generate a similar workflow, plus installers and a Homebrew
tap. It owns the file it generates and rewrites it, which would undo this
repository's workflow rules: actions pinned to a commit, least-privilege
permissions, `persist-credentials: false`. The hand-written workflow is
about 150 lines, uses only GitHub's own actions plus the toolchain action CI
already uses, and adds no crate.

### 5. No code signing for now

The macOS binaries are not signed with a Developer ID or notarized. Two
consequences, documented for users:

- A binary downloaded in a browser is quarantined by Gatekeeper until
  allowed; one fetched with `curl` is not.
- Keychain items are tied to a program's signature, which changes with
  every unsigned build, so after an upgrade macOS asks once more before the
  CLI can read the remembered password. (`cargo install` behaves the same.)

Signing costs an Apple Developer membership and a signing step. Revisit if
the CLI gets users for whom this matters.

### 6. The client id and User-Agent stay with the user

ADR-0001 §9 holds: no client id, `Auth0-Client` value or browser User-Agent
ships in the code, the binaries included. To make supplying them easy, not
to remove the step:

- `docs/credentials.md` walks through finding both in a browser, in about
  two minutes, once.
- `auth login` without them fails with a hint that links there.
- Both can come from `SPINSTACK_CLIENT_ID` and `SPINSTACK_USER_AGENT`, and
  are remembered after the first login.

Reading the client id out of Peloton's web app automatically was set aside:
it would make the tool present itself as Peloton's app by default, which is
the line ADR-0001 §9 draws.

## Consequences

- release-plz and `release-plz.toml` go; the release workflow is replaced.
- `docs/releasing.md` describes the GitHub process. Publishing to crates.io
  later needs its own decision; the notes on it stay there.
- CI gains a `workflow_call` trigger so the release can rerun it.
- `[profile.release]` strips symbols, so the binaries are smaller.
