# spinstack-cli

The `spinstack` command: the spinstack library from a shell, for AI agents
first and people second. Its design is
[ADR-0003](../docs/adr/0003-agent-friendly-cli.md).

**In progress.** Built so far: login, every read, `--fields`, paging,
`schema`, the output formats and the exit codes. The cache and writes
follow.

```sh
cargo run -p spinstack-cli -- --help

# Once, as a human (the password is asked for without echo):
spinstack auth login --username you@example.com \
    --client-id <the web app's OAuth client id> \
    --user-agent "<a browser User-Agent>"

spinstack auth status
spinstack workouts list --limit 5 --fields id,start_time,ride.title
spinstack classes search --discipline cycling --duration 30 --instructor "Name"
spinstack schema    # every command, flag, default field and exit code
```

- Output is compact JSON when piped, a table at a terminal; `--format`
  overrides.
- Each command prints a short default set of fields; `--fields` picks
  others (dotted paths reach inside: `ride.title`), `--fields all` prints
  everything. Lists show 10 items and say how to get the next page.
- Every failure prints one JSON object on stderr and exits with a fixed
  code; `spinstack --help` lists them.
- Settings live in `~/Library/Application Support/spinstack` on macOS
  (`$XDG_CONFIG_HOME/spinstack` and `$XDG_STATE_HOME/spinstack`
  elsewhere), or all under `$SPINSTACK_HOME` if set.
- Over ssh the macOS Keychain is locked; log in with `--store encrypted`
  there, or run from the desktop session.
