# Releasing

Releases are GitHub releases (ADR-0004): one version tag, `vX.Y.Z`, for the
library and the command line together. A tag makes a **draft**; nothing is
public until you publish it. Neither crate goes to crates.io
(`publish = false` in both manifests).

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
     take it from there), then `cargo check` so `Cargo.lock` follows;
   - in `CHANGELOG.md`, rename `## [Unreleased]` to
     `## [X.Y.Z] - YYYY-MM-DD` and start a new empty `## [Unreleased]`
     above it;
   - the version in the README's and `cli/README.md`'s install examples
     (`V=`, `--tag`, `tag =`);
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
   - writes `SHA256SUMS`, attests every file (GitHub artifact
     attestations), and creates a draft release whose notes are the
     changelog section.
5. **Review the draft** under Releases: six files (four archives, the
   `.crate`, `SHA256SUMS`) and the notes. Optionally download one archive
   and follow the README's Install steps, `gh attestation verify`
   included. Then press **Publish release**.

## If something goes wrong

- **A check fails before the builds** (version, changelog, not on main):
  delete the tag (`git push --delete origin vX.Y.Z`, `git tag -d vX.Y.Z`),
  fix on `main`, tag again.
- **A build fails:** same; the draft is only made when every build passed.
- **The draft is wrong:** delete the draft and the tag, fix, tag again.
  A version that was published is never re-used: release the fix as the
  next patch version.

## What the artifacts contain

- `spinstack-X.Y.Z-<target>.tar.gz`: a directory with the `spinstack`
  binary (stripped), `cli/README.md` as `README.md`, and both licences.
- `spinstack-X.Y.Z.crate`: what `cargo package -p spinstack` makes, limited
  by `include` in `Cargo.toml` to the library sources, README, changelog and
  licences. `cargo package -p spinstack --list` shows the exact contents.

The binaries are not signed by Apple (ADR-0004 §5); the README's Install
section tells macOS users what that means.

## crates.io, later

Publishing there is a separate decision (a new ADR). When it comes: the
CLI's dependency on the library needs a `version` as well as its `path`,
the CLI needs an `include` list, each crate's first upload is made by hand
with a scoped token, and trusted publishing is then set up for each.
