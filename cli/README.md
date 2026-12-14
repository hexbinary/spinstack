# spinstack-cli

The `spinstack` command: the spinstack library from a shell, for AI agents
first and people second. Its design is
[ADR-0003](https://github.com/hexbinary/spinstack/blob/main/docs/adr/0003-agent-friendly-cli.md).

Every action of ADR-0003 is built: login, every read and write,
`--fields`, paging, `schema`, the local cache, the output formats and the
exit codes. Every command, each write with its `--dry-run` and its
`undo`, has been run against a real account on macOS (December 2026).
Linux is covered by the tests, in CI and in a container
([docs/linux.md](https://github.com/hexbinary/spinstack/blob/main/docs/linux.md)). Windows is not supported yet.

Binaries for macOS and Linux are on the
[releases page](https://github.com/hexbinary/spinstack/releases); how to
check and install them, and the macOS caveats, are under
[Install](https://github.com/hexbinary/spinstack#install). From source,
with Rust 1.89 or later:

```sh
cargo install --locked spinstack-cli    # installs the `spinstack` command
cargo run -p spinstack-cli -- --help    # from a checkout

# Once, as a human (the password is asked for without echo):
spinstack auth login --username you@example.com \
    --client-id <the web app's OAuth client id> \
    --user-agent "<a browser User-Agent>"
# Where to find the client id and User-Agent: docs/credentials.md.
# Both are kept in config.json, so later logins need neither.

spinstack auth status
spinstack workouts list --limit 5 --fields id,start_time,ride.title
spinstack classes search --discipline cycling --duration 30 --instructor "Name"
spinstack schema    # every command, flag, default field and exit code

# Writes: rehearse, then do; the output's `undo` reverses it.
spinstack stack add <ride id> --dry-run
spinstack stack add <ride id>
spinstack schedule add <ride id> --at 2026-12-14T07:00 --tz America/Toronto
```

- Output is compact JSON when piped, a table at a terminal; `--format`
  overrides.
- Each command prints a short default set of fields; `--fields` picks
  others (dotted paths reach inside: `ride.title`), `--fields all` prints
  everything. Lists show 10 items and say how to get the next page.
- Results are cached locally where they change rarely (finished workouts
  and graphs, the library, instructors) or slowly; a cached result carries
  `cached_at`, and `--fresh` asks Peloton again. The Stack and the
  schedule are always read fresh. `spinstack cache status|clear`.
- Writes are allowed, and marked everywhere: `[writes]` in command
  lists, `WRITES TO YOUR PELOTON ACCOUNT` atop their help, `"writes": true`
  in `schema`, and a `"write"` object in their output with what was there
  before, what is there after, and the command that undoes it.
  `--dry-run` rehearses; `stack set` and `stack clear` need `--yes`.
- A write that was sent but could not be read back (network, upstream,
  rate limit) fails with `"write_state": "unknown"`: read the state again
  before retrying, since it may have taken effect.
- `--read-only`, or `"read_only": true` in `config.json`, refuses every
  write (exit 7). Every write is logged to `audit.jsonl` in the state
  directory.
- Every failure prints one JSON object on stderr and exits with a fixed
  code; `spinstack --help` lists them.
- Logging in to another account or store removes what the previous login
  kept (tokens, the remembered password, the other account's cache) and
  reports anything it could not remove.
- Settings live in `~/Library/Application Support/spinstack` on macOS
  (`$XDG_CONFIG_HOME/spinstack` and `$XDG_STATE_HOME/spinstack`
  elsewhere), the cache in `~/Library/Caches/spinstack`
  (`$XDG_CACHE_HOME/spinstack`), or all under `$SPINSTACK_HOME` if set.
- Over ssh and on Linux the tokens are kept in an encrypted file, its key
  in a separate owner-only file; this is the default there (the macOS
  Keychain is locked over ssh). The password is kept only with `auth
  login --remember`, sealed beside the tokens under the same key, so a
  dead refresh token is replaced without a human (ADR-0006). Anyone who
  can read the key file can read the password; `auth logout` removes it.
  See [docs/linux.md](https://github.com/hexbinary/spinstack/blob/main/docs/linux.md).
