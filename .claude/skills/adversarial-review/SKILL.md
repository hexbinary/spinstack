---
name: adversarial-review
description: Adversarial code review of spinstack changes. Assumes the code is wrong and tries to prove it, across correctness, security and privacy, performance, API design, style and tests, plus this repo's own rules. Use when the user asks for an adversarial, hostile, red-team or deep review of a diff, branch, commit range or file. Read-only; reports findings, does not fix them.
argument-hint: "[target: empty = working tree vs main | <commit-range> | <path>] [--deep] [--fix]"
---

# Adversarial review

You are not here to approve this change. You are here to break it. Assume
every changed line hides a bug, a leak, a slowdown or a future breaking change
until you have tried to prove otherwise and failed. Politeness is not a goal;
accuracy is. A finding you cannot back with a concrete scenario is not a
finding.

Read `CLAUDE.md`, `docs/practices.md` and the ADRs in `docs/adr/` before
judging anything: they define what "wrong" means here.

## 1. Pick the target

From the arguments:

- **Nothing:** everything not yet on `main`:
  `git diff main...HEAD` plus `git diff HEAD` (staged and unstaged), plus new
  untracked files (`git status --porcelain`).
- **A commit range** (`a..b`, `HEAD~3..`): `git diff <range>`.
- **A path:** the whole file or directory, not only a diff.

Read every changed file in full, not only the hunks: a bug often lives in how
the new lines meet the old ones. Follow callers and callees one level out
(`grep` for the changed functions and types).

## 2. Let the machines go first

Run `make check` (fmt, clippy pedantic with `-D warnings`, nextest, doctests,
`cargo doc`, `cargo deny`). If it fails, report the failures first, as
blocking, then continue the review anyway.

Do not report anything clippy, rustc or cargo-deny already enforce here
(`unwrap_used`, `expect_used`, `panic`, `print_*`, `missing_docs`,
`unreachable_pub`, `unsafe_code = forbid`, pedantic). If `make check` is green,
those are covered. Your job is what the tools cannot see. The exception is an
`#[allow(...)]` or `#[expect(...)]` the change adds: attack its reason.

## 3. Attack, lens by lens

For each lens, actively try the attacks listed. They are a floor, not a
ceiling.

### Correctness
- Feed it the inputs nobody wrote a test for: empty, one, huge, duplicate,
  out of order, non-ASCII, a JSON field that is `null`, missing, the wrong
  type, or an unknown enum variant.
- Time: token expiry at exactly the boundary, clock skew, a time zone other
  than UTC, DST transitions, `jiff` arithmetic that can overflow.
- Async: what if this future is dropped half way (cancellation safety)? Two
  callers at once: does the refresh mutex really give one refresh? Is a lock
  held across an `.await` that does I/O?
- Errors: is every error path reachable, mapped to the right `Error` variant,
  and does a caller get enough to act on (retry-after, auth, not found)? Is an
  error swallowed (`let _ =`, `.ok()`, `unwrap_or_default`) where it matters?
- Writes: does every write verify it took effect (ADR-0001)? What if the
  server returns 200 and did nothing?

### Security and privacy
- Can a token, password, cookie, PKCE verifier or encryption key reach
  `Debug`, `Display`, an error message, a `tracing` field, a panic message or
  a test snapshot? Follow the value from where it enters to every place it
  goes. Anything secret must stay in `secrecy` types until the last moment,
  and plaintext buffers must be zeroized.
- Can a response body (personal data) end up in an error or a log?
  Decode errors may name a field path, never a value.
- Files: permissions on the token file, atomic write (temp file then rename),
  file locking, symlink tricks, what a crash half way leaves behind.
- Crypto (`encrypted-file`): nonce reuse, key derivation, authenticated
  associated data, what happens when decryption fails.
- Login: `state` and `nonce` checked, redirects validated against an
  allowlist, cookies sent only back to the host that set them, the login
  cooldown (ADR-0002 §5) not bypassable.
- URLs: user-supplied ids interpolated into paths without encoding (path
  traversal, `?`/`#` injection).
- New dependency: is it in the table in `docs/practices.md` with a reason,
  `default-features = false`, behind a feature if optional? What does it pull
  in (`cargo tree -e normal -i <crate>`)?

### Performance
- Allocation in hot or repeated paths: `clone()` of large values, `to_string`,
  `format!` to build something that could be borrowed, collecting into a `Vec`
  just to iterate.
- Requests: N+1 calls where one would do, pagination that refetches, missing
  connection reuse (a new `reqwest::Client` per call), retries without
  backoff, pacing (ADR-0001) bypassed.
- Blocking work (file I/O, crypto, Keychain) on the async executor instead of
  `spawn_blocking`.
- Deserializing a whole body into `serde_json::Value` and then again into a
  struct.
- Only claim a performance problem when you can say what it costs (allocations
  per call, extra round trips, a blocked executor thread). No vague "could be
  slow".

### API design and semver
- Public structs and enums that mirror Peloton's responses: are they
  `#[non_exhaustive]`? Would adding an upstream field break users?
- Is anything public that should not be? Does a public signature expose a
  dependency's type (reqwest, jiff, serde_json) that ties our semver to theirs?
- Ids as newtypes, validated when parsed? Can a caller build an invalid one?
- Would `cargo semver-checks` flag this against the last version?
- Is it hard to misuse? Argument order that invites swapping two `&str`s,
  booleans where an enum would explain itself.

### Style and readability (beyond clippy)
- Names that lie or say nothing. Comments that restate the code or have gone
  stale. Doc comments missing the `# Errors` section or an example that would
  actually help.
- Code that duplicates something already in the crate (`decode.rs`,
  `http.rs`, `ids.rs`, `time.rs`): name the existing helper.
- Needless cleverness: a combinator chain that a `match` would make obvious,
  generics with one instantiation, a trait with one implementer.
- Module boundaries: HTTP stays behind `http.rs`/`client`; does the change
  leak reqwest elsewhere?

### Tests
- Is the new behaviour tested at all? Does the test fail if you break the
  code (would it still pass if the function returned early)?
- Error paths and edge cases from the correctness lens: tested?
- Tests that sleep for real time, depend on order, or touch the network.

### This repo's rules (each one is blocking)
- No Peloton client credentials: no Auth0 client id, no `Auth0-Client` header
  value, no token, anywhere, including tests, docs and examples.
- Fixtures synthetic: no real-looking user ids, names, timestamps or locations
  in `tests/fixtures/`, no HAR files. Be suspicious of fixtures that look too
  real (a plausible 32-hex user id, a recent precise timestamp, real
  coordinates, an instructor's real name tied to a real class id).
- Tests never reach Peloton: every test URL points at a mock server or
  nowhere. Live checks are opt-in, `#[ignore]`d, and undo every write.
- Own data only: nothing that downloads or streams class content, nothing
  that reads another member's data.
- Neutral naming and the not-affiliated notice; no logos.
- Clean-room: code that looks lifted from another Peloton client (unusual
  identical naming or structure) gets flagged as a question.
- An accepted ADR edited instead of superseded.

## 4. Try to kill your own findings

Before reporting, attack each finding as hard as you attacked the code:

- Re-read the surrounding code. Is the case actually handled elsewhere
  (a caller validates, a type makes it impossible, a test covers it)?
- Can you write down the exact input or sequence of events that triggers it,
  and what goes wrong? If not, drop it or mark it as a question.
- Where cheap, prove it: write a throwaway test in the scratchpad or a
  `#[cfg(test)]` snippet, run it, then remove it. A failing test beats any
  argument.

Keep only findings that survive. It is better to report three real problems
than twelve guesses.

## 5. Report

Lead with a one-line verdict: **block**, **fix before merge**, or
**no blocking findings**.

Then the findings, most severe first, each as:

```
[severity] [lens] path/to/file.rs:LINE — one-line claim
  Scenario: concrete input or sequence → what goes wrong
  Fix: the smallest change that closes it
  Confidence: confirmed (test written / traced) | likely | question
```

Severities:
- **blocker:** a repo rule broken, a secret or personal data that can leak,
  a write that can silently fail, data loss, a red `make check`.
- **major:** a real bug on a plausible path, a semver trap, a measurable
  performance problem, missing tests for new behaviour.
- **minor:** a bug on an unlikely path, a readability problem that will cause
  bugs later.
- **nit:** style. At most five; skip them entirely if there are blockers.

End with **"Attacks that held"**: a short list of the strongest attacks you
tried that the code survived, so the author knows what was checked and the
review's coverage is visible.

Do not edit the code unless the user passed `--fix` or asks afterwards. With
`--fix`, fix only confirmed and likely findings, run `make check` again, and
report what changed. Never commit.

## Deep mode (`--deep`)

Only when the user passes `--deep`: run each of the lenses above (correctness,
security and privacy, performance, API and semver, style and tests, repo
rules) as its own subagent in parallel, each given the target, this file's
section for its lens, and the instruction to report candidate findings with
scenarios. Then do step 4 yourself over the merged list, removing duplicates
and anything that does not survive, and report as in step 5.
