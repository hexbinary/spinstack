# A Linux box for building, testing and trying the CLI: `make linux-check`,
# `make linux-shell` (docs/linux.md).
#
# Toolchain only. The image is built with no context (`- < this file`),
# so no source, token, password, key or encrypted store can reach a layer;
# the repo is mounted at run time.
FROM docker.io/library/rust:1-bookworm

# The toolchain rust-toolchain.toml asks for, so runs need no download
# (and can use --network none).
RUN rustup toolchain install stable --profile minimal -c rustfmt,clippy \
    && rustup default stable

# The cargo subcommands `make check` uses, pinned like CI pins its actions.
RUN cargo install --locked cargo-nextest@0.9.152 cargo-deny@0.22.3 \
    && rm -rf /usr/local/cargo/registry /usr/local/cargo/git

# An ordinary user: owner-only permissions mean nothing to root.
RUN useradd --create-home --uid 1000 dev \
    && mkdir -p /target \
    && chown -R dev /usr/local/cargo /usr/local/rustup /target
USER dev
WORKDIR /src
ENV CARGO_TARGET_DIR=/target
