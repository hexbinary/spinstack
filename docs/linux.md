# Linux

CI runs every check on Linux, and clippy and the tests on macOS too.
These targets build, test and try the CLI on Linux from any machine with
a container runtime: podman, or docker (OrbStack, Docker Desktop). The
Makefile picks podman if it is installed; `make linux-check
CONTAINER=docker` overrides that.

```sh
make linux-image   # once, and after a Rust release: the toolchain image
make linux-check   # `make check` on Linux, as CI runs it
make linux-shell   # a shell, to try the CLI by hand
```

`contrib/linux.Containerfile` holds the toolchain and nothing else: stable
Rust with rustfmt and clippy, and the pinned `cargo-nextest` and
`cargo-deny`. It is built with no context (`- < file`), so no source,
token, password, key or encrypted store can end up in a layer. The repo is
mounted read-only at `/src`. The build (`/target`) and the downloaded
crates live in two named volumes, `spinstack-linux-target` and
`spinstack-linux-cargo`, kept apart from the host's `target/`. To start
over, remove them with `podman volume rm` (or `docker volume rm`).

## What is different on Linux (ADR-0002, ADR-0003, ADR-0006)

- **The encrypted file.** There is no Keychain and no Secret Service, so
  tokens are kept in the encrypted file, which is the default store. The
  password is kept only with `auth login --remember`, sealed in
  `password.enc` beside the tokens under the same key, for unattended
  re-login; without it, a login that expires needs a human to log in
  again.
  `--store keychain` is refused (exit 2) before the password is read. A
  `config.json` copied from a Mac, or a `SPINSTACK_HOME` shared with one,
  that names the Keychain counts as not logged in on this machine (exit
  3); `auth login --store encrypted` fixes it.
- **Paths.** `$XDG_CONFIG_HOME/spinstack` (`config.json`),
  `$XDG_STATE_HOME/spinstack` (the encrypted tokens, their key, a
  remembered password, the cooldown and `audit.jsonl`) and `$XDG_CACHE_HOME/spinstack`. If a
  variable is unset, `~/.config`, `~/.local/state` and `~/.cache` are used
  in its place. `$SPINSTACK_HOME` puts everything under one directory.
- **Permissions.** Every directory the CLI makes is `0700` and every file
  it writes is `0600`, whatever the umask. That includes base directories
  it has to create, such as `~/.local/state`, as the XDG spec asks.
  Existing ones are left as they are.

`cli/tests/linux.rs` checks the paths, the permissions and the Keychain
refusals. It runs only on Unixes other than macOS, which means in CI and
in `make linux-check`.

## Trying it by hand

In `make linux-shell`:

```sh
cargo build -p spinstack-cli
/target/debug/spinstack auth status            # {"logged_in":false,…}
/target/debug/spinstack auth login --username you@example.com \
    --client-id <the web app's OAuth client id> --user-agent "<a browser User-Agent>"
```

The password is asked for at the terminal (`-it`), or piped in with
`--password-stdin`. A live login talks to Peloton, so it is the person's
own decision and done with their own credentials, typed into the shell.
Nothing passes them in from outside. Everything the login writes stays
under `/home/dev` inside the container and is lost when the shell exits,
so nothing is left behind.

A debug build honours the `SPINSTACK_TEST_*` base-URL variables and a
release build ignores them. `docker run --network none` (or `podman`)
proves that a command makes no request: each fails with exit 9 at the
first request it tries.
