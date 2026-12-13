# `make check` is what CI runs, minus the MSRV and per-feature jobs.
# Nothing merges red.

.PHONY: check fmt fmt-check lint test doc deny tools keychain-test

check: fmt-check lint test doc deny

fmt:
	cargo fmt --all

fmt-check:
	cargo fmt --all --check

lint:
	cargo clippy --workspace --all-targets --all-features -- -D warnings

test:
	cargo nextest run --workspace --all-features --no-tests=pass
	cargo test --workspace --all-features --doc

doc:
	RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features

deny:
	cargo deny check

# macOS only: the Keychain tests, which create and delete uniquely named
# items in the login Keychain. Needs a login session (not ssh).
keychain-test:
	cargo test --features keychain-macos --lib store::keychain -- --include-ignored

# One-time install of the cargo subcommands `check` uses.
tools:
	cargo install --locked cargo-nextest cargo-deny cargo-hack
