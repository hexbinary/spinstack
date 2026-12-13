# `make check` is what CI runs, minus the MSRV and per-feature jobs.
# Nothing merges red.

.PHONY: check fmt fmt-check lint test doc deny tools keychain-test \
	linux-image linux-check linux-shell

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

# Linux in a container (docs/linux.md): podman, or docker (OrbStack, Docker
# Desktop). The image is the toolchain alone, built with no context; the
# repo is mounted read-only, and the build and the downloaded crates live
# in named volumes, apart from the host's target/.
CONTAINER ?= $(shell command -v podman >/dev/null 2>&1 && echo podman || echo docker)
LINUX_IMAGE := spinstack-linux
LINUX_RUN = $(CONTAINER) run --rm $(1) -v "$(CURDIR)":/src:ro \
	-v spinstack-linux-target:/target -v spinstack-linux-cargo:/usr/local/cargo/registry \
	$(LINUX_IMAGE)

linux-image:
	$(CONTAINER) build -t $(LINUX_IMAGE) - < contrib/linux.Containerfile
	$(CONTAINER) run --rm --user root -v spinstack-linux-target:/target \
		-v spinstack-linux-cargo:/usr/local/cargo/registry $(LINUX_IMAGE) \
		chown dev /target /usr/local/cargo/registry

# `make check` on Linux, as CI runs it. With the network: cargo-deny
# fetches the advisory database (the tests use mock servers only).
linux-check:
	$(call LINUX_RUN) make check

# A shell for trying the CLI by hand: `cargo build -p spinstack-cli`, then
# /target/debug/spinstack. Has the network, for a live check: no `make`
# target ever passes credentials in, and the container keeps nothing.
linux-shell:
	$(call LINUX_RUN,-it) bash
