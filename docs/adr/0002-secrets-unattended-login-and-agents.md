# ADR-0002 · Secrets, unattended login, and use by AI agents

**Status:** accepted (2026-12-12) · **Decides:** where spinstack's secrets
live, how it logs in with no human present, and how it protects an
account from lockout and from the programs that drive it. Refines
ADR-0001 §4 (token storage) and §5 (passwords); does not replace it.

## Context

Today (end of 2026-12-12):

| Secret | Where | Protection |
|---|---|---|
| Username | Nowhere: the caller passes it, inside a `PasswordSource` | n/a |
| Password | Nowhere: `PasswordSource` fetches it only for a re-login, and spinstack never keeps it | whatever the caller's source gives |
| Tokens | The caller's `TokenStore`; `FileStore` writes JSON | owner-only file (0600), atomic writes, a lock; **plain text** |

Login already works with no human present: `login_with_password` drives
Peloton's login without a browser, and a client with a `PasswordSource`
logs in again by itself when the refresh token is refused (verified live,
2026-12-12). That must stay true: unattended use is the main use.

Three things are not covered:

1. **At rest, the token file is readable by anything running as the
   user.** The refresh token is account access until it rotates. A file
   mode stops other users, not other programs of the same user, and an AI
   agent with a shell runs as the user.
2. **Repeated failed logins.** A rejected password is never retried within
   one call, but a cron job, or an agent looping on a command, retries on
   every run. Enough failures can lock the account or bring up captchas,
   after which even the right password fails.
3. **Headless machines.** The macOS login Keychain is unavailable over ssh
   (error -25308), as fitcoach's host shows.

Rust's standard library has no platform-independent secret store, and
cannot: each OS has its own. The `keyring` crate is the ecosystem's common
interface over them, one backend feature per platform.

## Decisions

### 1. Unattended login is the main path, not a fallback

After a one-time setup, nothing in spinstack prompts or needs a person:
tokens refresh, and a refused refresh token leads to a login with the
password from the `PasswordSource`. The interactive paths (browser login,
a typed password) stay available for setup and for accounts with 2FA, but
nothing depends on them.

Security comes from **where the password is kept**, not from asking for
it: unattended is fine when the password comes from a store other programs
cannot read.

### 2. What spinstack protects against, and what it does not

Protects against:

- **Secrets in output.** No token or password in errors, `Debug`, logs,
  return values meant for display, or examples' output. Already true and
  now binding on all new code (§6).
- **Other programs of the same user reading secrets at rest**, where the
  platform can enforce it: macOS Keychain items are tied to the program
  that created them, and any other program asking triggers a system
  prompt.
- **Lockout through repeated failed logins** (§5).

Does not protect against, and says so in the docs:

- A program that can run the caller's own binary. That is the capability
  being granted (§7).
- The user approving "Always Allow" on a Keychain prompt, or root.
- A same-user agent on a headless machine with no OS-level separation:
  there, anything the user can read, the agent can read. The remedy is a
  different OS user holding the credentials (§7), not anything inside
  this library.

### 3. OS credential store, per platform, opt-in

`KeychainStore` implements `TokenStore`; `KeychainPassword` implements
`PasswordSource`. Each takes a service name and an account name from the
caller. Backends are separate features so a caller pays only for its
platform:

| Feature | Backend | Cost |
|---|---|---|
| `keychain-macos` | macOS Keychain | small: `security-framework` is already in the tree (reqwest's certificate checks) |
| `keychain-windows` | Windows Credential Manager | the Windows API bindings |

macOS lands first. Linux Secret Service (GNOME Keyring, KWallet) is **not
offered**: it needs a D-Bus stack, a large dependency, and Linux machines
running spinstack are as likely headless as desktop. Linux users use the
encrypted file (§4) until someone asks for it. The OS stores have no lock, so `KeychainStore::lock`
takes an OS file lock on a lock file at a path the caller gives, exactly
as `FileStore` does; the lock file holds nothing secret.

Whether to depend on `keyring` or on each backend directly is decided by
measuring the dependency tree when the code lands (`docs/practices.md`):
if `keyring` adds more than its backends, use `security-framework`
directly on macOS.

### 4. Encrypted token file, for headless machines

In the first release, alongside the macOS keychain.

`EncryptedFileStore` (feature `encrypted-file`) is `FileStore` with the
JSON sealed by an authenticated cipher (an AEAD from RustCrypto, chosen by
measurement) under a 32-byte key **the caller supplies** as a secret: from
the OS store, a secrets manager, or an environment variable set by a
supervisor the agent does not control. The key is never written next to
the file. Wrong key or tampering is `StoreError::Corrupt`. Same atomic
writes and lock as `FileStore`.

This is fitcoach's model (an encrypted credentials table, its key in the
Keychain), offered as a store.

### 5. Login cooldown

After an unattended login fails (`LoginRejected`, or `LoginFlowChanged`
such as a captcha), the client records the time in the token store and
refuses further **unattended** logins until a cooldown passes, returning
`Error::LoginCoolingDown { until }`. Default one hour (agreed in review),
configurable on the builder. A successful login clears it. An explicit call to
`Authenticator::login_with_password` is not blocked: a caller fixing the
password can try at once.

The store keeps this across runs, since a cron job is a new process every
time. `TokenStore` gains two methods for it, with default implementations
that keep it in memory only, so a caller's own store still compiles;
spinstack's stores persist it. (Pre-1.0, so the trait change is allowed.)

### 6. Redaction is a rule, with tests

Every secret is a `SecretString`; no error carries a response body;
`Unmodelled` prints field names only; GraphQL errors keep codes only. Any
new type that can hold a secret or personal data gets a test that its
`Debug` and `Display` do not show it, as `TokenSet`, `Unmodelled` and the
GraphQL errors have now.

### 7. For an agent-facing CLI, when it is built

Not built yet, and where it lives (a workspace member here, or its own
repository) is decided when it is. Either way it is a separate crate, so
the library takes no terminal or argument-parsing dependencies. It follows
one rule: **the agent
gets a capability, never a credential.**

- Setup is one human step (`login`, optionally remembering the password in
  the OS store). After that every command is non-interactive.
- No secret is accepted on the command line or from the environment by
  default: arguments show in process lists, shell history and agent
  transcripts; the environment is visible to everything the agent runs.
- No command prints a secret: `auth status` shows whether a login is
  usable and when it expires; there is no token export.
- Fixed exit codes, and every error is JSON naming an action
  (`login_required` → "ask the user to run `login`"; `rate_limited` with
  `retry_after`; `not_reflected`; `refused` with Peloton's kind;
  `login_cooling_down` with `until`).
- Reads are open; writes need the user's allowlist in the CLI's config,
  support `--dry-run`, and are recorded in a local audit log with their
  read-back result.
- Default store: the OS credential store where available, the encrypted
  file elsewhere.
- Running agents headless with real separation (a daemon under another OS
  user holding the credentials, the CLI talking to it) is its own ADR,
  when needed.

## Consequences

- New optional features: `keychain-macos`, `keychain-windows`,
  `encrypted-file`. Default features stay
  empty; the default build's dependency tree does not grow.
- New: `KeychainStore`, `KeychainPassword`, `EncryptedFileStore`,
  `Error::LoginCoolingDown`, `ClientBuilder::login_cooldown`, and two
  `TokenStore` methods with defaults.
- `FileStore` stays, plain text, for tests, scripts and machines where
  that is acceptable; its docs say so plainly and point to the other two.
- Keychain backends cannot be exercised on CI's Linux runners. The macOS
  backend gets an opt-in test run locally (and a macOS CI job if it proves
  worth the minutes); its logic sits behind the same `TokenStore` tests
  every store passes.
- ADR-0001's table row "`KeychainStore` (feature `keychain`)" is refined by
  §3's per-platform features.

## Resolved in review (2026-12-12)

1. Cooldown default: one hour.
2. Linux Secret Service: not offered; the encrypted file covers Linux.
3. Encrypted file: in the first release.
4. The CLI: not built yet; its location is decided when it is.
