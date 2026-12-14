# Releasing

Releases are GitHub releases (ADR-0004): one version tag, `vX.Y.Z`, for the
library and the command line together. A tag makes a **draft**; nothing is
public until you publish it. Publishing the draft also publishes both
crates, `spinstack` and `spinstack-cli`, to crates.io (ADR-0005). That
part cannot be undone: a crates.io version can be yanked, never deleted
or reused.

## Once, before the first release

- Read the README as a stranger would, on GitHub and as crate docs
  (`cargo doc --open --all-features`), and try `docs/credentials.md` in a
  browser you are logged out of.
- Optional: try the workflow without releasing. Actions → Release → Run
  workflow, on `main`. It runs CI, builds all four binaries and the
  library package, and keeps them as the run's artifacts; it makes no
  release. Download one and run it.

## Every release

1. **Pick the version.** Semantic versioning; before 1.0, a breaking change
   bumps the minor version (0.1 → 0.2), anything else the patch. For the
   CLI, breaking means a changed or removed command, flag, output field or
   exit code: if `cli/tests/schema.json` changed in a way an agent would
   notice, it is breaking.
2. **Prepare the commit on `main`:**
   - `version` under `[workspace.package]` in `Cargo.toml` (both crates
     take it from there), and the CLI's pin on the library in
     `cli/Cargo.toml` (`spinstack = { version = "=X.Y.Z", … }`), then
     `cargo check` so `Cargo.lock` follows, and
     `UPDATE_SCHEMA=1 cargo nextest run -p spinstack-cli schema` so the
     schema snapshot carries the new version;
   - in `CHANGELOG.md`, rename `## [Unreleased]` to
     `## [X.Y.Z] - YYYY-MM-DD` and start a new empty `## [Unreleased]`
     above it;
   - the version in the README's download example (`V=`), and in its
     `spinstack = "0.Y"` line when the minor version changes;
   - `make check`, commit ("Release X.Y.Z"), push, and wait for CI to pass.
3. **Tag and push the tag:**

   ```sh
   git tag -a vX.Y.Z -m "spinstack X.Y.Z"
   git push origin vX.Y.Z
   ```

4. **The Release workflow** (`.github/workflows/release.yml`):
   - runs all of CI again on the tagged commit;
   - checks that the tag matches the version, that the changelog has the
     `## [X.Y.Z] - date` section, and that the commit is on `main`;
   - builds `spinstack` for macOS (Apple Silicon, Intel) and Linux
     (x86_64, arm64; static), smoke-tests the native builds, and packages
     the library as `spinstack-X.Y.Z.crate`;
   - packages both crates and builds each alone, as crates.io will;
   - writes `SHA256SUMS`, attests every file (GitHub artifact
     attestations), and creates a draft release whose notes are the
     changelog section.
5. **Review the draft** under Releases: six files (four archives, the
   `.crate`, `SHA256SUMS`) and the notes. Optionally download one archive
   and follow the README's Install steps, `gh attestation verify`
   included. Then press **Publish release**.
6. **Publish to crates.io** (`.github/workflows/publish.yml`) starts on
   its own: from the tag, `cargo publish` for the library, then the CLI.
   Check both on crates.io, and the library's docs on docs.rs a few
   minutes later.

## If something goes wrong

- **A check fails before the builds** (version, changelog, not on main):
  delete the tag (`git push --delete origin vX.Y.Z`, `git tag -d vX.Y.Z`),
  fix on `main`, tag again.
- **A build fails:** same; the draft is only made when every build passed.
- **The draft is wrong:** delete the draft and the tag, fix, tag again.
  A version that was published is never re-used: release the fix as the
  next patch version.
- **Publishing to crates.io failed part way** (the library is up, the
  CLI is not): fix what failed, then Actions → Publish to crates.io → Run
  workflow, with the tag. Crates already at that version are skipped. If
  the fix needs a code change, it is a new patch version.
- **A crates.io version is broken** (does not build, or is unsafe to use):
  release the fix, then `cargo yank --version X.Y.Z spinstack` (and
  `spinstack-cli`). Nothing else is a reason to yank (ADR-0005 §6).

## What the artifacts contain

- `spinstack-X.Y.Z-<target>.tar.gz`: a directory with the `spinstack`
  binary (stripped), `cli/README.md` as `README.md`, and both licences.
- `spinstack-X.Y.Z.crate`: what `cargo package -p spinstack` makes, limited
  by `include` in `Cargo.toml` to the library sources, README, changelog and
  licences. `cargo package -p spinstack --list` shows the exact contents.

The binaries are not signed by Apple (ADR-0004 §5); the README's Install
section tells macOS users what that means.

## crates.io, once: the first upload and trusted publishing

Trusted publishing only works for a crate that already exists, so the
first version of each crate (0.1.1, ADR-0005 §4) goes up by hand. Do this
after reviewing the 0.1.1 draft (step 5), **before** pressing Publish
release:

1. On crates.io, log in with GitHub, verify your email (Account
   Settings), and make an API token: scope `publish-new`, crates
   `spinstack` and `spinstack-cli`, expiring tomorrow.
2. From a clean checkout of the tag, the library and then the CLI:

   ```sh
   git switch --detach v0.1.1 && git status    # nothing to commit
   cargo login                                 # paste the token
   cargo publish --locked -p spinstack
   cargo publish --locked -p spinstack-cli
   cargo logout                                # removes the token from ~/.cargo
   git switch main
   ```

   Then revoke the token on crates.io.
3. In GitHub: Settings → Environments → New environment, `crates-io`.
   Optionally restrict it to tags `v*` and add yourself as a required
   reviewer, so publishing waits for one more click.
4. On crates.io, for each crate: Settings → Trusted Publishing → Add:
   owner `hexbinary`, repository `spinstack`, workflow `publish.yml`,
   environment `crates-io`.
5. Now publish the draft. Step 6 runs, finds both crates already at 0.1.1
   and skips them: a check that authentication works. From 0.1.2 on, step
   6 does the uploading.
