# Architecture decision records

One file per decision, numbered. An accepted ADR is never edited: a later ADR
supersedes it and says so.

| ADR | Decides | Status |
|---|---|---|
| [0001](0001-http-client-auth-and-token-storage.md) | HTTP client, login, token storage, pacing, write verification, response handling | accepted |
| [0002](0002-secrets-unattended-login-and-agents.md) | Secrets at rest, unattended login, login cooldown, agent-facing CLI rules | accepted; §7 write allowlist superseded by 0003 |
| [0003](0003-agent-friendly-cli.md) | The agent-friendly CLI: commands, output contract, field selection, cache, exit codes, write safety | accepted; §6 "no stored password" superseded by 0006 |
| [0004](0004-releases-on-github.md) | Releases on GitHub: one version and tag, macOS and Linux binaries, the library from the tag, credentials guidance | accepted |
| [0005](0005-publishing-to-crates-io.md) | Publishing both crates to crates.io: from the release tag, on publishing the draft, by trusted publishing; first version 0.1.1 | accepted; supersedes ADR-0004's "not crates.io" |
| [0006](0006-remembered-password-in-an-encrypted-file.md) | A remembered password in an encrypted file, for unattended re-login over ssh and on Linux | accepted; supersedes 0003 §6's "no stored password", refines 0002 §7 |
