# spinstack-cli

The `spinstack` command: the spinstack library from a shell, for AI agents
first and people second. Its design is
[ADR-0003](../docs/adr/0003-agent-friendly-cli.md).

**In progress.** Built so far: `auth login`, `auth status`, `auth logout`,
the output format and the exit codes. Reads, the cache and writes follow.

```sh
cargo run -p spinstack-cli -- --help

# Once, as a human (the password is asked for without echo):
spinstack auth login --username you@example.com \
    --client-id <the web app's OAuth client id> \
    --user-agent "<a browser User-Agent>"

spinstack auth status
```

- Output is compact JSON when piped, a table at a terminal; `--format`
  overrides.
- Every failure prints one JSON object on stderr and exits with a fixed
  code; `spinstack --help` lists them.
- Settings live in `~/Library/Application Support/spinstack` on macOS
  (`$XDG_CONFIG_HOME/spinstack` and `$XDG_STATE_HOME/spinstack`
  elsewhere), or all under `$SPINSTACK_HOME` if set.
- Over ssh the macOS Keychain is locked; log in with `--store encrypted`
  there, or run from the desktop session.
