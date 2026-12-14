# ADR-0006 · A remembered password in an encrypted file

**Status:** accepted (2026-12-14) · **Decides:** where the CLI may keep
the password for unattended re-login when the Keychain is not usable.
Supersedes ADR-0003 §6's "Elsewhere, for now" bullet and resolution 6,
and refines ADR-0002 §7's "optionally remembering the password in the OS
store": the password may also be sealed in an encrypted file. Everything
else in both ADRs stands, as do the library's 1-hour login cooldown
(ADR-0002 §5) and Peloton's login flow.

## Context

ADR-0003 §6 keeps the password only in the macOS Keychain. Everywhere
else the tokens are in the encrypted file (`EncryptedFileStore`, its key
in a separate owner-only file) and no password is stored, so when the
refresh token stops working a human must run `auth login` again.

That rules out the case that matters most: the owner works on this Mac
over ssh, where the login Keychain answers -25308 (no user interaction
allowed), so the encrypted store is the only one that works, and agents
run there unattended. Linux has no Keychain at all (ADR-0002 §3 decided
against Secret Service).

connectstack, adapted from this crate, made the same choice on
2026-12-14 (connectstack ADR-0004 §6 and "Resolved in review" a.) and
built it. This ADR brings it here, written to fit spinstack.

### What this protects, and what it does not

The password file sits beside the token file and is sealed under the same
key. Anyone who can read the key file can read the password, exactly as
they can already read the tokens. So it protects against what the token
file protects against (a backup, a copied directory, a file without its
key, a misplaced sync) and nothing more. It does not protect against a
process running as the same user, which is ADR-0002 §2's stated limit;
the remedy there is still a separate OS user (ADR-0002 §7).

What changes is the stake: a leaked refresh token gives access until it
is revoked; a leaked password gives the account. That is why the file is
opt-in (§2), and why the README says what it costs.

## Decisions

### 1. Library: `EncryptedPassword`, under feature `encrypted-file`

- `EncryptedPassword::new(path, key, username)` with `save`, `load`,
  `delete`, and `From<EncryptedPassword> for PasswordSource`, as
  `KeychainPassword` has.
- The same AES-256-GCM sealing as `EncryptedFileStore`, with a fresh
  nonce on every save, but a different format string bound as associated
  data (`spinstack-encrypted-password-v1`). A token file cannot be opened
  as a password file or the reverse, even under the same key.
- The username is stored inside the sealed plaintext and checked on
  load, so a password for one account is never offered for another
  (connectstack does not check this; the CLI's own config names the
  account, but a file copied between accounts should fail closed).
- The plaintext is zeroized after use; the file is written owner-only
  (0600) and atomically, as the token file is.
- No new crate.

### 2. CLI: the password follows the store

| Store | Password kept in | Remembered |
|---|---|---|
| `keychain` (macOS) | the Keychain (`KeychainPassword`), unchanged | by default; `--no-remember` declines, unchanged |
| `encrypted` (ssh, Linux, any platform) | `password.enc` in the state directory, beside the token file, under the same key | only with `auth login --remember` |

- Opt-in for the file because it is weaker than the Keychain (no OS
  access control, no prompt) and because existing encrypted-store users
  did not agree to it: nothing changes for them until they ask.
- **A refused password is never remembered.** `auth login --remember`
  saves it only after Peloton accepted the login. Inside the cooldown,
  `auth login` still refuses as today; `--remember` changes nothing
  about when a login is tried.
- With `remember_password` set, the client gets `.password(...)` from
  whichever store holds it, so every command logs in again by itself
  when the refresh token dies, under the library's 1-hour cooldown.
- `auth logout` removes `password.enc` with the tokens, as it removes the
  Keychain password today. `auth login` without `--remember` on the
  encrypted store removes a password an earlier login kept. Changing
  store or account removes the old one (`forget_previous`).
- `auth status` keeps `password_remembered` and `unattended_relogin`,
  now true for either store.
- **The default store follows the session, as connectstack's does:** the
  Keychain on macOS unless `SSH_CONNECTION` is set, the encrypted file
  otherwise. A login over ssh needs no `--store encrypted`; `--store`
  still overrides, and an existing login keeps the store it chose.

### 3. Tests

- Library: round trip; nothing of the password or username in the clear
  on disk; wrong key → `Corrupt`; tampered file → `Corrupt`; a token
  file is not readable as a password and the reverse; a password for
  another username is not offered.
- CLI, against wiremock: a rejected login with `--remember` leaves no
  `password.enc`; an accepted one writes it 0600; an expired refresh
  token then logs in again by itself with no human; logout removes it;
  no status, state, config, audit or cache file ever contains the
  password; no output carries it.

## Consequences

- An agent on a headless machine can keep working past a dead refresh
  token, once the owner has opted in.
- The encrypted store's key file now guards the password as well as the
  tokens. The READMEs and `docs/linux.md` say so, and say how to
  remove it (`auth logout`, or `auth login` without `--remember`).
- ADR-0003 §6's "no stored password" bullet and resolution 6 are
  superseded; its other bullets (one human step, no secret in arguments
  or environment, no export, state in the store) stand.

## Resolved in review (2026-12-14)

1. The file is opt-in: `auth login --remember` (§2).
2. The default store follows connectstack's rule: Keychain on macOS
   unless `SSH_CONNECTION` is set, encrypted otherwise (§2).
