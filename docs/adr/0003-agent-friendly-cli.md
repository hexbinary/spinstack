# ADR-0003 · An agent-friendly command line

**Status:** accepted (2026-12-12) · **Decides:** the shape of spinstack's
command-line tool: its commands, its output contract, its errors and exit
codes, how it keeps an agent's context small, and how its writes stay
safe. Builds on ADR-0002 §7 ("the agent gets a capability, never a
credential"), which stays binding, except for one line: ADR-0002 §7
said writes need the user's allowlist; §7 here replaces that with writes
allowed by default and marked unmistakably.

## Context

The library covers the member's own data, the class library, bookmarks,
the Stack and the schedule, every write verified by reading it back. A
program can use all of it; an AI agent with a shell cannot, short of
writing Rust. A command-line tool closes that gap, and an agent is its
first user, a human second.

What an agent needs differs from what a human needs:

- **Context is the budget.** One performance graph is thousands of
  numbers; one class page is twenty classes of fifty fields each. Output
  an agent did not ask for crowds out its work.
- **It learns from what it can read in one go.** Long help pages cost
  context; a machine-readable description of every command costs less and
  is exact.
- **It acts on errors.** "Something went wrong" leaves it guessing; a code
  and the next step let it recover or stop.
- **It retries.** A loop on a failing login locks the account (ADR-0002
  §5 covers the library; the CLI must not undo it).
- **It must never hold a secret** (ADR-0002 §7).

## Decisions

### 1. A separate crate, a workspace member here

`spinstack-cli`, binary `spinstack`, in this repository as a Cargo
workspace member. The library takes no argument-parsing or terminal
dependencies; the CLI's own are measured and listed in
`docs/practices.md` like the library's. Shared CI, one changelog per
crate, versions released together while both are 0.x.

### 2. Commands: one per library action, noun then verb

Every public operation gets a command; nothing the library does is
missing, and nothing the library refuses (another member's data, class
media) is added.

| Command | Library |
|---|---|
| `auth login` · `auth status` · `auth logout` | `Authenticator`, stores (§6) |
| `me` · `overview` · `achievements` | `me`, `overview`, `achievements` |
| `workouts list` · `workouts get ID` · `workouts graph ID` | `workouts`, `workout`, `performance_graph` |
| `classes search` · `classes get ID` · `classes filters` · `classes categories` | `classes`, `class_details`, `class_filters`, `browse_categories` |
| `instructors list` · `library` | `instructors`, `library_metadata` |
| `bookmarks add ID` · `bookmarks remove ID` | `add_favorite`, `remove_favorite` |
| `stack show` · `stack add` · `stack remove` · `stack set` · `stack clear` | the `stack` methods |
| `schedule list` · `schedule get` · `schedule add` · `schedule move` · `schedule remove` | the `schedule` methods |
| `schema` | §5 |

Every library option is a flag: `classes search --discipline cycling
--duration 1800 --instructor ID --class-type ID --bookmarked --sort
trending --page 0 --limit 20`. Ids are accepted exactly as the CLI's own
output prints them, so one command's output feeds the next. A class is
accepted by ride id or class token.

No raw escape hatch (`get_json`, `graphql_raw`) in the first version: a
raw read can reach other members' data and a raw mutation skips the write
rules (§7). See open question 3.

### 3. Output: JSON when piped, small by default, fields on request

- **Format.** JSON when stdout is not a terminal, a readable table when
  it is; `--format json|ndjson|table` overrides. No colour, spinner or
  progress when piped. Data on stdout, logs on stderr, only with `-v`.
- **One shape per command,** documented by `schema`. A list is
  `{"items": [...], "total": 64, "next": "--page 1"}`, with `next` absent
  on the last page, so an agent never guesses whether there is more.
  `--format ndjson` gives one item per line instead, for streaming.
- **Default fields are few.** Each command has a short default set (a
  workout: id, discipline, start, duration, class title, instructor).
  `--fields id,start,ride.title` picks exactly the fields wanted (dotted
  paths into nested objects); `--fields all` gives every typed field.
  Unknown field names are an error listing the valid ones, not silence.
- **Default limits are small.** Lists default to 10 items; `--limit` and
  `--all` change it. `workouts graph` returns summaries, averages and
  segments by default; per-sample series need `--samples` (with
  `--every N`, default 30 seconds).
- **Times** are ISO 8601 in UTC in output. Input takes ISO 8601 with an
  offset, or a local time with `--tz` (default: the system zone).
- **Stability.** A field's name, type and meaning do not change within a
  major version; new fields may appear. `schema` reports the output
  version.

### 4. Errors and exit codes

Every failure prints one JSON object on stderr and exits with a fixed
code. Nothing ever prompts; anything that would need a human fails at
once with the code that says so.

| Exit | `error` | Carries | The agent should |
|---|---|---|---|
| 0 | — | — | — |
| 2 | `invalid_input` | which flag, why | fix the command |
| 3 | `login_required` | hint: a human runs `spinstack auth login` | stop and ask the user |
| 4 | `login_cooling_down` | `until` | stop; do not retry before then |
| 5 | `rate_limited` | `retry_after_s` | wait, then retry once |
| 6 | `not_found` | what | check the id |
| 7 | `write_not_allowed` | which write; read-only mode is on | stop and ask the user |
| 8 | `not_reflected` · `refused` · `graphql` | expected/found, Peloton's kind or codes | read the state again; do not blindly retry |
| 9 | `upstream` · `network` | status, no body | retry later |
| 10 | `decode` | the field path | report it: Peloton changed something |
| 1 | `internal` | — | report it |

Messages never contain a secret, a token, a username or a response body
(ADR-0002 §6), with tests.

### 5. Discoverability: `schema` and examples

- `spinstack schema` prints, as JSON, every command with its arguments,
  flags (type, default, allowed values), default and available fields,
  output shape and the exit codes it can return. An agent learns the
  whole tool in one call. It is generated from the same definitions as
  the parser, so it cannot drift.
- `--help` on every command and subcommand: a one-line purpose, every
  flag with its type and default, and at least one real example. Agents
  copy examples more reliably than they read option lists.
- Both are checked in tests against committed copies: a changed flag
  shows up in review.

### 6. Secrets, as ADR-0002 §7

- `auth login` is the one human step. It reads the password from the
  terminal without echo, or from stdin with `--password-stdin` for
  provisioning scripts. Never from an argument, never from the
  environment.
- **macOS first.** It keeps the password and tokens in the Keychain
  (`KeychainPassword`, `KeychainStore`); every later command logs in
  again by itself when needed, under the library's cooldown.
- **Elsewhere, for now:** tokens in the encrypted file
  (`EncryptedFileStore`, its key in a separate owner-only file), and no
  stored password, so no unattended re-login: when the refresh token
  stops working, a human runs `auth login` again. Storing a password
  there is decided when someone needs it.
- `auth status` reports whether a login is usable and when it expires.
  No command prints a token or the password; there is no export.
- Each invocation is a new process, so the cooldown and the token lock
  live in the store, as the library already does.

### 7. Writes: allowed, unmistakable, rehearsable, recorded, undoable

- **Allowed by default.** Every write works out of the box. An allowlist
  would only stop accidents (an agent with the user's shell can edit its
  config), and the rules below make writes hard to do by accident. Real
  separation is the separate-user daemon ADR-0002 §7 defers.
- **Opt-in read-only.** `read_only = true` in the config file, or
  `--read-only` on a command, refuses every write with exit 7, for an
  agent meant only to look.
- **Writes are unmistakable in help.** Every write command's `--help`
  opens with `WRITES TO YOUR PELOTON ACCOUNT:` and says exactly what it
  changes ("replaces your whole Stack", "moves a calendar entry; it gets
  a new id"), whether `--dry-run` and `--yes` apply, and how to undo it.
  The command list in top-level help marks each write `[writes]`.
  `schema` gives every command `"writes": true|false` and, for writes,
  `"changes"` and `"undo"`.
- **Writes are unmistakable in output.** A write's JSON always starts
  with a `"write"` object: `{"performed": true, "action":
  "stack.set", "changed": "your Stack", "before": ..., "after": ...,
  "verified": true, "undo": "spinstack stack set --from ..."}`, with
  `"performed": false` under `--dry-run`. The table format prints a
  `WROTE TO YOUR PELOTON ACCOUNT` line first. Read commands never carry
  a `"write"` object, so its presence alone says the account changed.
- **`--dry-run`** on every write: what would change, from a fresh read,
  without changing it.
- **Results are evidence.** A write prints what it read back afterwards
  and what it replaced (the Stack before; the entry's old time), so an
  agent can verify and undo: `stack show --format json > before.json`,
  then `stack set --from before.json`.
- **Whole-state writes need `--yes`:** `stack set`, `stack clear`.
  Adding or removing one item does not.
- **Audit log.** Every write, allowed or refused, appends one JSON line
  (time, command, ids, outcome) to a local log. No secrets, no response
  bodies.

### 8. A local cache, for speed

Each command is a new process, and the library waits 500 ms between
requests, so an agent that asks the same question twice pays twice. The
CLI keeps a local cache of what changes rarely or never:

| What | Kept for | Why |
|---|---|---|
| A finished workout and its performance graph | until evicted | they never change once complete |
| Library metadata, instructors, filters, browse categories | 24 hours | change a few times a year |
| Class search results and class details | 1 hour, dropped on any bookmark write | new classes daily; they carry bookmark state |
| Profile, overview, achievements, the workouts list | 5 minutes | change after each workout |
| The Stack and the schedule | never cached | they are what writes act on; read-backs must be fresh |

- Lives in the CLI, not the library, which stays without state beyond
  its tokens. On macOS in `~/Library/Caches/spinstack`, owner-only
  (0700): it holds the member's own data, never a token or password.
- Every write bypasses it and drops the entries it affects.
- `--fresh` skips the cache for one command and refreshes it;
  `cache clear` empties it; `cache status` shows its size and ages.
- Output from the cache says so (`"cached_at"` in the JSON), so an
  agent can ask again with `--fresh` when it matters.
- Size-bounded, oldest evicted first.

### 9. Pacing across processes

The library paces requests within one process. Agents usually run
commands one at a time, so the first version relies on that, plus the
library's 429 handling and cooldown. If parallel agents prove a problem,
a shared pacing file next to the store is the fix (not built now).

### 10. Tests

The CLI's tests run it as a binary against wiremock, through a hidden
base-URL override, exactly as the library's tests do: no test reaches
Peloton. Live checks stay opt-in examples run by the user. Every exit
code has a test; `schema` and help output are compared with committed
copies.

## Consequences

- The repository becomes a Cargo workspace; CI jobs run for both crates.
- New dependencies, in the CLI crate only: an argument parser (clap,
  for generated help and the schema; measured against lighter parsers
  before adding), a no-echo password read, a config-path helper, a TOML
  reader. Each measured and listed.
- ADR-0002 §7's write allowlist is superseded by §7 here; the rest of
  ADR-0002 §7 stands.
- The output shapes, field names and exit codes become a promise to
  agents: changing one is a breaking change of the CLI.
- An MCP server, if wanted later, is a thin layer over `schema` and the
  same commands; not decided here.

## Resolved in review (2026-12-12)

1. Where: a workspace member in this repository.
2. Binary name: `spinstack`.
3. Raw escape hatch: left out for now.
4. Writes: allowed by default, with explicit help and output marking
   every write, and an opt-in read-only mode (§7).
5. Local cache: in the first version (§8).
6. Linux: macOS first; elsewhere tokens only, no stored password, until
   someone needs more (§6).
