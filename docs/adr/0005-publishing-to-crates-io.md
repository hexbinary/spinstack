# ADR-0005: Publishing to crates.io

- **Status:** accepted (2026-12-14)
- **Date:** 2026-12-14
- **Supersedes:** in ADR-0004, "crates.io is not wanted yet" (Context) and
  the library-from-the-tag paragraph of §3. Everything else in ADR-0004
  stands: one version and one tag, a tag makes a draft, the binaries, no
  signing, the client id staying with the user.

## Context

0.1.0 is out as a GitHub release (ADR-0004). A Rust user still has to
depend on it by git tag, which crates.io-only policies (including this
repository's own `cargo deny` rules) refuse, and which docs.rs does not
document. `cargo install` from git works, but is not where people look.
No maintained Peloton crate is on crates.io; `spinstack` and
`spinstack-cli` are both free (checked 2026-12-14).

Publishing is the one release step that cannot be undone: a version on
crates.io can be yanked, never deleted or replaced, and the name is held
for good.

## Decision

### 1. Both crates, the same version, from the same tag

`spinstack` (the library) and `spinstack-cli` (the `spinstack` command)
are published together, at the workspace version, from the `vX.Y.Z` tag
ADR-0004 already makes. The library goes first; the CLI requires exactly
its own version of it (`version = "=X.Y.Z"` next to the `path`), so a
`cargo install spinstack-cli` builds the same pair the binaries were built
from. The release workflow checks that pin against the version.

The GitHub release keeps all its artifacts, the `.crate` included: it is
the attested copy of the source.

### 2. Publishing the GitHub draft publishes to crates.io

The draft stays the maintainer's last review (ADR-0004 §2). Pressing
**Publish release** starts `.github/workflows/publish.yml`, which checks
out the tag, checks it against the version, and runs `cargo publish` for
the library, then the CLI. A crate already at that version is skipped, so
the workflow can be started again by hand, with the tag, to finish after a
partial failure.

Before the draft exists, the Release workflow runs `cargo package
--workspace`: both crates are packaged and each is built alone, the CLI
against the packaged library, exactly as crates.io will see them.

### 3. Trusted publishing, no stored token

The workflow authenticates with crates.io trusted publishing: GitHub's
OIDC identity is exchanged for a token that lasts 30 minutes, by
`rust-lang/crates-io-auth-action` (the Rust project's own action, pinned
to a commit like every other). No crates.io token is kept in the
repository's secrets. Each crate's trusted publisher names this
repository, `publish.yml` and the GitHub environment `crates-io`, so no
other workflow or job can publish.

Trusted publishing can only be set up for a crate that exists. The first
version of each is therefore uploaded by hand, by the maintainer, from the
tagged commit, with a crates.io token scoped to publishing new crates and
expiring within a day; the token is revoked afterwards.

### 4. The first crates.io version is 0.1.1

The `v0.1.0` tag says `publish = false` and its CLI depends on the library
by path only: it cannot be published as it stands, and a crates.io 0.1.0
built from anything else would not match the GitHub 0.1.0. The first
version on crates.io is the next release, 0.1.1, made the usual way.

### 5. What each package contains

An `include` list in each manifest: the sources, the README, the
licences, and for the library the changelog. Tests, fixtures, examples,
docs and tooling stay in the repository. The CLI's licence files are
symbolic links to the repository's, which `cargo package` stores as files.
Links in both READMEs are absolute, since crates.io and docs.rs show them
outside the repository.

### 6. Yanking

A published version is yanked only if it does not build, or if it is
unsafe to use (a security problem, or a write that does something other
than what it says). The fix is always a new version; a version number is
never reused (`docs/releasing.md`).

## Consequences

- `publish = ["crates-io"]` in both manifests; the CLI gains its version
  pin, `include` list and licence links; the READMEs install from
  crates.io.
- A new workflow, `publish.yml`, with one more pinned action. The
  maintainer creates the `crates-io` environment in the repository's
  settings, and after the first upload a trusted publisher for each crate
  on crates.io.
- Every release bumps the CLI's pin with the workspace version.
- The library is documented on docs.rs. The CLI has no library, so
  docs.rs has nothing to build for it; crates.io shows its README.
- Both crates are owned by the maintainer's crates.io account.
- `docs/practices.md` and `docs/releasing.md` describe the new process.
