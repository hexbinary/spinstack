# spinstack

Unofficial Rust client for the Peloton API: workouts and their metrics, the
on-demand class library, the Stack and the schedule.

> **Not affiliated with Peloton.** spinstack is an independent project. It is
> not endorsed by or supported by Peloton Interactive, Inc. "Peloton" is a
> trademark of its owner and appears here only to say what this crate talks
> to. Peloton has no public API for individuals; the endpoints used here are
> undocumented and can change or disappear at any time.

**Status:** pre-release. Nothing is published to crates.io yet.

## Scope

- Your own account's data: profile, workouts, performance metrics.
- The class library: search, filters, class details.
- Planning: the Stack and the schedule, with every write verified by
  reading it back (the gateway can report success for a write it ignored).

Out of scope, permanently: downloading or streaming class video or music, and
anything that touches another member's data.

## Credentials

spinstack ships **no** Peloton client credentials. The caller supplies the
OAuth client id that Peloton's web app uses (it is visible in the browser's
network inspector on the Peloton login page). Tokens are yours to store.

## Dependency footprint

spinstack keeps its dependencies few (see
[docs/practices.md](docs/practices.md)), but HTTPS through reqwest and
rustls is most of the tree. An application that never handles non-ASCII
domain names can drop about 20 more crates: run this in the application,
not in a library:

```sh
cargo update -p idna_adapter --precise 1.0.0
```

This turns off Unicode domain-name support for the whole application (see
[`idna_adapter`](https://docs.rs/crate/idna_adapter/latest)). Peloton's
hosts are plain ASCII, so spinstack works either way.

## Development

```sh
make tools   # once: cargo-nextest, cargo-deny, cargo-hack
make check   # fmt, clippy, tests, docs, cargo-deny: what CI runs
```

How the project is set up and why: [docs/practices.md](docs/practices.md).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in this crate by you, as defined in the Apache-2.0 license, shall
be dual licensed as above, without any additional terms or conditions.
